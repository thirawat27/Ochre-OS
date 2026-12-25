//! The interpreter's state and what the embedding program uses of it:
//! running scripts, calling functions, timers, queued jobs, errors, limits.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::code::{Proto, Source};
use crate::heap::*;
use crate::module::Module;
use crate::names;
use crate::parser::{Goal, stack_mark};
use crate::value::*;
use crate::vm::Frame;

/// Deepest nesting of JavaScript calls.
pub const MAX_FRAMES: usize = 10_000;
/// Most values on the stack.
pub const MAX_STACK: usize = 1_000_000;
/// Native stack used before nesting is refused (by library code that calls
/// scripts, conversions, and the parser each).
pub const NATIVE_STACK: usize = 1_250_000;
/// Most live objects (an out-of-memory error past it).
pub const MAX_OBJECTS: usize = 2_000_000;
/// Longest string a script can build (UTF-16 units).
pub const MAX_STRING: usize = 16 << 20;
/// Most elements an array may hold.
pub const MAX_ARRAY: usize = 8_000_000;
/// Most memory behind live values, and between two collections.
pub const MAX_BYTES: usize = 512 << 20;
pub const MAX_DEBT: usize = 64 << 20;

/// How code ended other than normally.
#[derive(Debug)]
pub enum Ctl {
    Throw(Value),
    /// Stopped for good (budget, memory): not catchable by the script.
    Halt(&'static str),
}

pub type Res = Result<Value, Ctl>;

pub type NativeFn = fn(&mut Interp, Value, Vec<Value>, &NativeCall) -> Res;

/// Extra information for a native function.
pub struct NativeCall {
    /// Data attached when the function was made.
    pub data: Value,
    pub is_new: bool,
    /// The constructor `new` was used on.
    pub new_target: Option<Value>,
    /// The function object itself.
    pub callee: ObjId,
}

/// What the embedding program adds to the collector.
pub trait Host: core::any::Any {
    /// Mark what the object of handle `h` keeps alive; `u64::MAX` stands for
    /// what is always reachable.
    fn trace(&mut self, h: u64, m: &mut Marker);
    /// The object `id` of handle `h` was collected.
    fn dropped(&mut self, h: u64, id: ObjId);
}

/// Take the next argument out of its list.
pub fn arg(a: &mut [Value], i: usize) -> Value {
    a.get_mut(i).map_or(Value::Undefined, core::mem::take)
}

macro_rules! protos {
    ($($n:ident),*) => {
        /// The prototypes of the built-in kinds of object.
        #[derive(Clone, Copy)]
        pub struct Protos { $(pub $n: ObjId,)* pub typed: [ObjId; 11] }
        impl Default for Protos {
            fn default() -> Self { Protos { $($n: NONE,)* typed: [NONE; 11] } }
        }
        impl Protos {
            pub fn each(&self, mut f: impl FnMut(ObjId)) {
                $(f(self.$n);)*
                self.typed.iter().for_each(|o| f(*o));
            }
        }
    };
}
protos!(
    object,
    function,
    array,
    string,
    number,
    boolean,
    symbol,
    bigint,
    error,
    type_error,
    range_error,
    reference_error,
    syntax_error,
    uri_error,
    eval_error,
    aggregate_error,
    date,
    regexp,
    map,
    set,
    weak_map,
    weak_set,
    weak_ref,
    promise,
    iter,
    array_iter,
    string_iter,
    map_iter,
    set_iter,
    generator,
    async_generator,
    generator_function,
    async_function,
    async_generator_function,
    buffer,
    data_view,
    typed_array
);

/// Functions of the library that the machine compares with or calls.
pub const LIB_VALUES: usize = 0;
pub const LIB_ITER_NEXT: usize = 1;
pub const LIB_ASYNC_FROM_SYNC: usize = 2;
pub const LIB_GEN_NEXT: usize = 3;
pub const LIB_ARRAY: usize = 4;
pub const LIB_HAS_INSTANCE: usize = 5;
pub const LIB_PROMISE: usize = 6;
/// `Intl`, once a script asked for it.
pub const LIB_INTL: usize = 7;

/// A `let`, `const` or `class` at the top of a script.
pub struct Lexical {
    pub v: Value,
    konst: bool,
}

pub struct Timer {
    pub id: u32,
    pub due: f64,
    pub every: Option<f64>,
    pub f: Value,
    pub args: Vec<Value>,
}

/// Something to run once the current code is done.
pub enum Job {
    React(Reaction, Value, bool),
    /// Resolve a promise with a thenable by calling its `then`.
    Thenable(ObjId, Value, Value),
    Call(Value),
}

impl Job {
    pub fn trace(&self, m: &mut Marker) {
        match self {
            Job::React(r, v, _) => {
                m.reaction(r);
                m.value(v);
            }
            Job::Thenable(p, t, f) => {
                m.obj(*p);
                m.value(t);
                m.value(f);
            }
            Job::Call(f) => m.value(f),
        }
    }
}

/// Finds the full address of a module from the address that names it and the name.
pub type ResolveUrl = Rc<dyn Fn(&str, &str) -> String>;

pub struct Interp {
    pub heap: Heap,
    pub atoms: Atoms,
    pub global: ObjId,
    pub protos: Protos,
    pub steps: u64,
    pub step_limit: u64,
    /// Data of the embedding program (the DOM).
    pub host: Option<Box<dyn Host>>,
    /// Gives the elements of a list that is [`Kind::Stale`].
    pub renew: Option<fn(&mut Interp, u64) -> Result<Vec<Value>, Ctl>>,
    /// Objects the embedding program keeps.
    pub roots: Vec<Value>,
    /// Lines written by `console.*`.
    pub console: Vec<String>,
    /// Errors that nobody caught are written with the calls that led to them.
    pub show_stacks: bool,
    pub microtasks: VecDeque<Job>,
    /// Milliseconds since 1970 (set by the embedding program).
    pub now_ms: f64,
    /// Asked for the time while a script runs. Without it time stands still until the next task.
    pub clock: Option<fn() -> f64>,
    /// Local time minus UTC, in minutes (set by the embedding program).
    pub tz_minutes: i32,
    /// `setTimeout` / `setInterval`, run by the embedding program with [`Interp::run_timers`].
    pub timers: Vec<Timer>,
    /// Random number state (Math.random).
    pub rng: u64,
    /// Modules by address, and `import()`s that wait for one to be loaded.
    pub modules: Vec<Module>,
    pub(crate) module_at: BTreeMap<String, usize>,
    pub wanted: Vec<(String, ObjId)>,
    /// Joins a module's name to the address of the module that asks for it.
    pub resolve_url: ResolveUrl,
    pub(crate) next_timer: u32,
    pub(crate) stack: Vec<Value>,
    pub(crate) frames: Vec<Frame>,
    /// Native code that holds values is calling a script: no collection.
    pub(crate) pinned: u32,
    pub(crate) lib: Vec<Value>,
    pub(crate) lexicals: Vec<Lexical>,
    lexical_of: Vec<u32>,
    pub(crate) rejected: Vec<ObjId>,
    pub(crate) templates: Vec<(Rc<Proto>, u32, ObjId)>,
    pub(crate) type_names: [Value; 8],
    pub(crate) regexes: BTreeMap<(JsStr, JsStr), Rc<crate::regex::Regex>>,
    /// `RegExp.prototype.exec` as it was made. A script may put another there.
    pub(crate) regexp_exec: Option<ObjId>,
    pub(crate) raised: Option<Value>,
    /// Arrays being joined, to end cycles.
    pub(crate) joining: Vec<ObjId>,
    pub(crate) live_bytes: usize,
    pub(crate) allocated: usize,
    pub(crate) debt: usize,
    pub(crate) gc_at: usize,
    pub(crate) collections: u32,
    /// Bytes of strings that `debt` includes already (see [`crate::jsstr::made`]).
    strings_made: usize,
    native_base: usize,
}

impl Default for Interp {
    fn default() -> Self {
        Self::new()
    }
}

impl Interp {
    pub fn new() -> Interp {
        let mut atoms = Atoms::default();
        names::ALL.iter().for_each(|n| {
            atoms.pin(n);
        });
        for s in names::SYMBOLS {
            atoms.symbol(&JsStr::from_string(format!("Symbol.{s}")), AtomKind::Symbol, true);
        }
        let mut it = Interp {
            heap: Heap::default(),
            atoms,
            global: 0,
            protos: Protos::default(),
            steps: 0,
            step_limit: 50_000_000,
            host: None,
            renew: None,
            roots: Vec::new(),
            console: Vec::new(),
            show_stacks: false,
            microtasks: VecDeque::new(),
            now_ms: 0.0,
            clock: None,
            tz_minutes: 0,
            timers: Vec::new(),
            rng: 0x9e37_79b9_7f4a_7c15,
            modules: Vec::new(),
            module_at: BTreeMap::new(),
            wanted: Vec::new(),
            resolve_url: Rc::new(|_, s| String::from(s)),
            next_timer: 1,
            stack: Vec::new(),
            frames: Vec::new(),
            pinned: 0,
            lib: Vec::new(),
            lexicals: Vec::new(),
            lexical_of: Vec::new(),
            rejected: Vec::new(),
            templates: Vec::new(),
            type_names: ["object", "boolean", "number", "string", "symbol", "bigint", "function", "undefined"].map(Value::str),
            regexes: BTreeMap::new(),
            regexp_exec: None,
            raised: None,
            joining: Vec::new(),
            live_bytes: 0,
            allocated: 0,
            debt: 0,
            gc_at: 100_000,
            collections: 0,
            strings_made: crate::jsstr::made(),
            native_base: stack_mark(),
        };
        let first = it.heap.alloc(Kind::Ordinary, None);
        debug_assert_eq!(first, NOT_THERE);
        it.roots.push(Value::Obj(NOT_THERE));
        crate::builtins::install(&mut it);
        it.steps = 0;
        it
    }

    // ---- objects ------------------------------------------------------------------

    pub fn alloc(&mut self, kind: Kind, proto: Option<ObjId>) -> Result<ObjId, Ctl> {
        if self.heap.live >= MAX_OBJECTS {
            return Err(Ctl::Halt("out of memory: too many objects"));
        }
        self.allocated += 1;
        Ok(self.heap.alloc(kind, proto))
    }
    /// Account for memory behind an object, and for the strings made meanwhile.
    pub fn charge(&mut self, bytes: usize) -> Result<(), Ctl> {
        let made = crate::jsstr::made();
        self.debt = self.debt.saturating_add(bytes).saturating_add(made.wrapping_sub(self.strings_made));
        self.strings_made = made;
        if self.live_bytes.saturating_add(self.debt) > MAX_BYTES * 2 {
            return Err(Ctl::Halt("out of memory"));
        }
        Ok(())
    }
    pub(crate) fn collect_running(&mut self) -> Result<(), Ctl> {
        if self.pinned > 0 {
            return Ok(());
        }
        self.collect();
        self.debt = 0;
        if self.live_bytes > MAX_BYTES {
            return Err(Ctl::Halt("out of memory"));
        }
        Ok(())
    }
    pub fn obj(&self, id: ObjId) -> &Obj {
        self.heap.get(id)
    }
    pub fn obj_mut(&mut self, id: ObjId) -> &mut Obj {
        self.heap.get_mut(id)
    }
    pub fn live_objects(&self) -> usize {
        self.heap.live
    }
    pub fn new_object(&mut self) -> Result<ObjId, Ctl> {
        self.alloc(Kind::Ordinary, Some(self.protos.object))
    }
    pub fn new_array(&mut self, v: Vec<Value>) -> Res {
        if v.len() > 256 {
            self.charge(v.len() * 16)?;
        }
        Ok(Value::Obj(self.alloc(Kind::Array(v), Some(self.protos.array))?))
    }
    pub fn native(&mut self, name: &str, len: usize, f: NativeFn, data: Value) -> Result<ObjId, Ctl> {
        let id = self.alloc(Kind::Native(f, data), Some(self.protos.function))?;
        let p = &mut self.heap.get_mut(id).props;
        p.push(PropKey::atom(names::LENGTH), Value::Num(len as f64), CONF);
        p.push(PropKey::atom(names::NAME), Value::str(name), CONF);
        Ok(id)
    }
    fn define_flags(&mut self, on: ObjId, k: PropKey, v: Value, flags: u8) {
        self.heap.get_mut(on).props.set(k, v, flags);
    }
    pub fn define_key(&mut self, on: ObjId, k: PropKey, v: Value) {
        self.define_flags(on, k, v, HIDDEN);
    }
    /// Define a non-enumerable method.
    pub fn method(&mut self, on: ObjId, name: &str, len: usize, f: NativeFn) {
        if let Ok(id) = self.native(name, len, f, Value::Undefined) {
            self.define(on, name, Value::Obj(id));
        }
    }
    /// Define a getter (and optional setter) implemented natively.
    pub fn accessor(&mut self, on: ObjId, name: &str, get: NativeFn, set: Option<NativeFn>) {
        let k = self.key_of(name);
        let g = self.native(&format!("get {name}"), 0, get, Value::Undefined).unwrap_or(NONE);
        let s = set.and_then(|f| self.native(&format!("set {name}"), 1, f, Value::Undefined).ok()).unwrap_or(NONE);
        self.define_flags(on, k, Value::Accessor(g, s), CONF);
    }
    pub fn define(&mut self, on: ObjId, name: &str, v: Value) {
        let k = self.key_of(name);
        self.define_flags(on, k, v, HIDDEN);
    }
    pub fn put(&mut self, on: ObjId, name: &str, v: Value) {
        let k = self.key_of(name);
        self.define_flags(on, k, v, PLAIN);
    }

    // ---- global variables -----------------------------------------------------------

    fn lexical(&mut self, n: u32) -> Option<&mut Lexical> {
        let i = *self.lexical_of.get(n as usize)?;
        self.lexicals.get_mut(i as usize)
    }
    pub(crate) fn get_global(&mut self, n: u32) -> Result<Option<Value>, Ctl> {
        if let Some(l) = self.lexical(n) {
            if matches!(l.v, Value::Empty) {
                let t = self.atoms.list[n as usize].text.clone();
                return Err(self.reference_error(&format!("cannot access '{t}' before initialization")));
            }
            return Ok(Some(l.v.clone()));
        }
        let g = self.global;
        match self.find(g, PropKey::atom(n)) {
            Ok(None) => Ok(None),
            Ok(Some(v)) if !matches!(v, Value::Accessor(..)) => Ok(Some(v)),
            _ => self.get_obj(g, PropKey::atom(n), &Value::Obj(g)).map(Some),
        }
    }
    pub(crate) fn set_global(&mut self, n: u32, v: Value, strict: bool) -> Result<(), Ctl> {
        if let Some(l) = self.lexical(n) {
            if !l.konst && !matches!(l.v, Value::Empty) {
                l.v = v;
                return Ok(());
            }
            let konst = !matches!(l.v, Value::Empty);
            let t = self.atoms.list[n as usize].text.clone();
            return Err(if konst {
                self.type_error(&format!("assignment to constant variable '{t}'"))
            } else {
                self.reference_error(&format!("cannot access '{t}' before initialization"))
            });
        }
        let (g, k) = (self.global, PropKey::atom(n));
        if strict && !self.has(g, k)? {
            let t = self.atoms.list[n as usize].text.clone();
            return Err(self.reference_error(&format!("{t} is not defined")));
        }
        self.set_key(&Value::Obj(g), k, v, strict)
    }
    pub(crate) fn declare_global(&mut self, n: u32, konst: bool) {
        if let Some(l) = self.lexical(n) {
            *l = Lexical { v: Value::Empty, konst };
            return;
        }
        let i = n as usize;
        if self.lexical_of.len() <= i {
            self.lexical_of.resize(i + 1, NONE);
        }
        self.lexical_of[i] = self.lexicals.len() as u32;
        self.lexicals.push(Lexical { v: Value::Empty, konst });
    }
    pub(crate) fn init_global(&mut self, n: u32, v: Value) {
        if let Some(l) = self.lexical(n) {
            l.v = v;
        }
    }

    // ---- errors -------------------------------------------------------------------

    pub fn make_error(&mut self, proto: ObjId, msg: &str) -> Value {
        match self.alloc(Kind::Error, Some(proto)) {
            Ok(id) => {
                self.add_stack(id, msg);
                self.define(id, "message", Value::str(msg));
                Value::Obj(id)
            }
            Err(_) => Value::str(msg),
        }
    }
    pub fn type_error(&mut self, msg: &str) -> Ctl {
        Ctl::Throw(self.make_error(self.protos.type_error, msg))
    }
    pub fn range_error(&mut self, msg: &str) -> Ctl {
        Ctl::Throw(self.make_error(self.protos.range_error, msg))
    }
    pub fn reference_error(&mut self, msg: &str) -> Ctl {
        Ctl::Throw(self.make_error(self.protos.reference_error, msg))
    }
    pub fn syntax_error(&mut self, msg: &str) -> Ctl {
        Ctl::Throw(self.make_error(self.protos.syntax_error, msg))
    }

    /// The source range noted for the instruction being run.
    fn position(f: &Frame) -> Option<(u32, u32)> {
        let at = f.pc.saturating_sub(1) as u32;
        let i = f.proto.pos.partition_point(|p| p.0 <= at);
        f.proto.pos.get(i.checked_sub(1)?).map(|p| (p.1, p.2))
    }
    /// The source text of the running instruction (a callee, a name).
    pub(crate) fn source_here(&self, callee: bool) -> Option<JsStr> {
        let f = self.frames.last()?;
        let src = f.proto.source.as_ref()?;
        let at = f.pc.checked_sub(1)? as u32;
        let i = f.proto.pos.binary_search_by_key(&at, |p| p.0).ok()?;
        let (_, a, b) = f.proto.pos[i];
        let t = src.text.as_str().get(a as usize..b as usize)?;
        if t.is_empty() || src.library {
            return None;
        }
        Some(if callee && t.len() > 60 { JsStr::from("expression") } else { JsStr::from(t) })
    }
    /// The `stack` text of a new error.
    pub fn add_stack(&mut self, id: ObjId, msg: &str) {
        let proto = Value::Obj(self.heap.get(id).proto.unwrap_or(self.protos.error));
        let name = match proto.as_obj().map(|p| self.find(p, PropKey::atom(names::NAME))) {
            Some(Ok(Some(Value::Str(s)))) => s,
            _ => JsStr::from("Error"),
        };
        let s = if msg.is_empty() { name.to_string() } else { format!("{name}: {msg}") } + &self.calls();
        self.define_flags(id, PropKey::atom(names::STACK), Value::Str(JsStr::from_string(s)), HIDDEN);
    }

    /// The calls that run now, the innermost first, a line for each.
    pub(crate) fn calls(&self) -> String {
        let mut s = String::new();
        for f in self.frames.iter().rev().filter(|f| f.proto.source.as_ref().is_some_and(|s| !s.library)).take(10) {
            let Some(src) = &f.proto.source else { continue };
            let at = Self::position(f).map_or(f.proto.src.0, |p| p.0) as usize;
            let before = src.text.as_str().get(..at).unwrap_or("");
            let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
            let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
            let name = f.proto.name.map_or(JsStr::from("<anonymous>"), |n| self.atoms.list[n as usize].text.clone());
            s.push_str(&format!("\n    at {name} ({}:{line}:{col})", src.url));
        }
        s
    }

    /// Refuse to nest native code any deeper.
    #[inline]
    pub fn deep(&mut self) -> Result<(), Ctl> {
        if self.native_base.abs_diff(stack_mark()) > NATIVE_STACK { Err(self.too_deep()) } else { Ok(()) }
    }

    // ---- running ------------------------------------------------------------------

    /// Native nesting is measured from where the embedding program calls.
    fn note_stack(&mut self) {
        if self.frames.is_empty() && self.pinned == 0 {
            self.native_base = stack_mark();
        }
    }

    /// Compile a script to a function of no arguments.
    pub(crate) fn compile_script(&mut self, src: &str, url: &str, goal: Goal) -> Result<Value, Ctl> {
        let mut limit = NATIVE_STACK;
        if self.native_base.abs_diff(stack_mark()) > NATIVE_STACK / 2 {
            limit /= 2;
        }
        let prog = crate::parser::parse(src, goal, &mut self.atoms, limit).map_err(|e| self.syntax_error(&e))?;
        let source = Rc::new(Source { url: JsStr::from(url), text: JsStr::from(src), library: goal == Goal::Library });
        let unit = crate::compile::compile(&prog, source, None, &mut self.atoms, limit).map_err(|e| self.syntax_error(&e))?;
        Ok(Value::Obj(self.root_closure(&unit.proto, Rc::from([]))?))
    }

    fn outcome(&mut self, r: Res) -> Result<Value, Value> {
        match r {
            Ok(v) => Ok(v),
            Err(Ctl::Throw(v)) => Err(v),
            Err(Ctl::Halt(m)) => Err(Value::str(m)),
        }
    }

    pub fn run(&mut self, src: &str) -> Result<Value, Value> {
        self.run_named(src, "script")
    }
    /// Run a script; `url` appears in the `stack` of errors.
    pub fn run_named(&mut self, src: &str, url: &str) -> Result<Value, Value> {
        self.note_stack();
        let r = self.compile_script(src, url, Goal::Script).and_then(|f| self.call_task(&f, Value::Obj(self.global), Vec::new()));
        let r = self.outcome(r);
        self.after_task(r)
    }

    /// Call a function from the embedding program (event handler, timer).
    /// Garbage may be collected meanwhile: other values the caller still
    /// needs belong in [`Interp::roots`].
    pub fn call_from_host(&mut self, f: &Value, this: Value, args: Vec<Value>) -> Result<Value, Value> {
        self.note_stack();
        let r = self.call_task(f, this, args);
        let r = self.outcome(r);
        self.after_task(r)
    }
    /// Run the queued jobs unless a script is still running; keep `r` meanwhile.
    fn after_task(&mut self, r: Result<Value, Value>) -> Result<Value, Value> {
        if self.frames.is_empty() {
            self.stack.push(match &r {
                Ok(v) | Err(v) => v.clone(),
            });
            self.run_microtasks();
            self.stack.pop();
        }
        r
    }

    /// Add a timer; its id.
    pub fn add_timer(&mut self, f: Value, delay: f64, every: bool, args: Vec<Value>) -> Result<u32, Ctl> {
        if self.timers.len() >= 10_000 {
            return Err(self.range_error("too many timers"));
        }
        let id = self.next_timer;
        self.next_timer = self.next_timer.wrapping_add(1).max(1);
        let d = if delay.is_finite() { delay.clamp(0.0, 2_147_483_647.0) } else { 0.0 };
        let d = if every { d.max(4.0) } else { d };
        let due = self.now() + d;
        self.timers.push(Timer { id, due, every: every.then_some(d), f, args });
        Ok(id)
    }

    /// When the next timer is due (ms since 1970).
    pub fn next_timer_due(&self) -> Option<f64> {
        self.timers.iter().map(|t| t.due).fold(None, |a: Option<f64>, d| Some(a.map_or(d, |a| a.min(d))))
    }

    /// The time in milliseconds since 1970. It never goes back.
    pub fn now(&mut self) -> f64 {
        if let Some(f) = self.clock {
            self.now_ms = self.now_ms.max(f());
        }
        self.now_ms
    }
    /// Run the timers due at `now_ms` (at most `max` callbacks); errors go to the console.
    pub fn run_timers(&mut self, now_ms: f64, max: usize) -> usize {
        self.now_ms = now_ms;
        let mut ran = 0;
        while ran < max {
            let Some(i) = self.timers.iter().enumerate().filter(|(_, t)| t.due <= now_ms).min_by(|a, b| a.1.due.total_cmp(&b.1.due)).map(|(i, _)| i) else {
                break;
            };
            let (f, args, id) = {
                let t = &mut self.timers[i];
                (t.f.clone(), t.args.clone(), t.id)
            };
            match self.timers[i].every {
                Some(d) => self.timers[i].due = now_ms + d,
                None => {
                    self.timers.remove(i);
                }
            }
            self.steps = 0;
            if let Err(e) = self.call_from_host(&f, Value::Undefined, args) {
                self.report(&e);
                // An interval that fails (or takes too long) is not run again.
                if let Some(t) = self.timers.iter().position(|t| t.id == id) {
                    self.timers.remove(t);
                }
            }
            ran += 1;
        }
        ran
    }
    fn trace(&mut self, e: &Value) -> String {
        if self.show_stacks
            && let Value::Obj(id) = e
            && let Ok(Some(Value::Str(s))) = self.find(*id, PropKey::atom(names::STACK))
        {
            return s.to_string();
        }
        self.describe_error(e)
    }
    /// Write an exception nobody caught to the console.
    pub fn report(&mut self, e: &Value) {
        let m = self.trace(e);
        self.console.push(format!("error: {m}"));
    }

    pub fn run_microtasks(&mut self) {
        self.note_stack();
        let mut n = 0;
        while let Some(job) = self.microtasks.pop_front() {
            n += 1;
            if n > 100_000 {
                self.microtasks.clear();
                self.console.push(String::from("error: too many promise reactions"));
                break;
            }
            match self.run_job(job) {
                Err(Ctl::Halt(m)) => {
                    self.console.push(format!("error: {m}"));
                    self.microtasks.clear();
                }
                Err(Ctl::Throw(e)) => self.report(&e),
                Ok(()) => {}
            }
        }
        for p in core::mem::take(&mut self.rejected) {
            if let Kind::Promise(d) = &self.heap.get(p).kind
                && !d.handled
                && let PromiseState::Rejected(e) = &d.state
            {
                let e = e.clone();
                let m = self.trace(&e);
                self.console.push(format!("error: uncaught (in promise) {m}"));
            }
        }
    }

    // ---- promises -----------------------------------------------------------------

    pub fn new_promise(&mut self) -> Result<ObjId, Ctl> {
        let d = PromiseData { state: PromiseState::Pending, reactions: Vec::new(), handled: false };
        self.alloc(Kind::Promise(Box::new(d)), Some(self.protos.promise))
    }
    /// Fulfil or reject a pending promise.
    pub fn settle(&mut self, p: ObjId, v: Value, ok: bool) {
        if p == NONE {
            return;
        }
        let Kind::Promise(d) = &mut self.heap.get_mut(p).kind else { return };
        if !matches!(d.state, PromiseState::Pending) {
            return;
        }
        d.state = if ok { PromiseState::Fulfilled(v.clone()) } else { PromiseState::Rejected(v.clone()) };
        let handled = d.handled;
        for r in core::mem::take(&mut d.reactions) {
            self.microtasks.push_back(Job::React(r, v.clone(), ok));
        }
        if !ok && !handled {
            self.rejected.push(p);
        }
    }
    /// The resolve function of a promise.
    pub fn resolve_promise(&mut self, p: ObjId, v: Value) -> Result<(), Ctl> {
        let Value::Obj(o) = v else {
            self.settle(p, v, true);
            return Ok(());
        };
        if o == p {
            let Ctl::Throw(e) = self.type_error("chaining cycle detected for promise") else { return Ok(()) };
            self.settle(p, e, false);
            return Ok(());
        }
        match self.get_atom(&v, names::THEN) {
            Ok(f) if self.is_callable(&f) => self.microtasks.push_back(Job::Thenable(p, v, f)),
            Ok(_) => self.settle(p, v, true),
            Err(Ctl::Throw(e)) => self.settle(p, e, false),
            Err(e) => return Err(e),
        }
        Ok(())
    }
    /// `Promise.resolve`: the promise itself, or a new one for the value.
    pub fn promise_resolve(&mut self, v: &Value) -> Result<ObjId, Ctl> {
        if let Value::Obj(o) = v
            && matches!(self.heap.get(*o).kind, Kind::Promise(_))
        {
            let c = self.get_atom(v, names::CONSTRUCTOR)?;
            if matches!((&c, &self.lib[LIB_PROMISE]), (Value::Obj(a), Value::Obj(b)) if a == b) {
                return Ok(*o);
            }
        }
        let p = self.new_promise()?;
        self.resolve_promise(p, v.clone())?;
        Ok(p)
    }
    /// Run `r` when the promise settles.
    pub fn react(&mut self, p: ObjId, r: Reaction) {
        let Kind::Promise(d) = &mut self.heap.get_mut(p).kind else { return };
        d.handled = true;
        let (v, ok) = match &d.state {
            PromiseState::Pending => {
                d.reactions.push(r);
                return;
            }
            PromiseState::Fulfilled(v) => (v.clone(), true),
            PromiseState::Rejected(v) => (v.clone(), false),
        };
        self.microtasks.push_back(Job::React(r, v, ok));
    }
    /// The pair of functions that settle `p`; only the first call counts.
    pub fn resolvers(&mut self, p: ObjId) -> Result<(Value, Value), Ctl> {
        let once = self.new_array(alloc::vec![Value::Obj(p)])?;
        fn take(it: &mut Interp, d: &Value) -> Option<ObjId> {
            let Kind::Array(a) = &mut it.heap.get_mut(d.as_obj()?).kind else { return None };
            a.pop()?.as_obj()
        }
        let ok = self.native(
            "",
            1,
            |it, _, mut a, nc| {
                if let Some(p) = take(it, &nc.data) {
                    it.resolve_promise(p, arg(&mut a, 0))?;
                }
                Ok(Value::Undefined)
            },
            once.clone(),
        )?;
        let err = self.native(
            "",
            1,
            |it, _, mut a, nc| {
                if let Some(p) = take(it, &nc.data) {
                    it.settle(p, arg(&mut a, 0), false);
                }
                Ok(Value::Undefined)
            },
            once,
        )?;
        Ok((Value::Obj(ok), Value::Obj(err)))
    }

    fn run_job(&mut self, job: Job) -> Result<(), Ctl> {
        let h = self.stack.len();
        let r = self.run_job_inner(job);
        self.stack.truncate(h);
        r
    }
    fn run_job_inner(&mut self, job: Job) -> Result<(), Ctl> {
        match job {
            Job::Call(f) => self.call_task(&f, Value::Undefined, Vec::new()).map(|_| ()),
            Job::Thenable(p, v, f) => {
                let (ok, err) = self.resolvers(p)?;
                self.stack.push(err.clone());
                match self.call_task(&f, v, alloc::vec![ok, err.clone()]) {
                    Err(Ctl::Throw(e)) => self.call(&err, Value::Undefined, alloc::vec![e]).map(|_| ()),
                    r => r.map(|_| ()),
                }
            }
            Job::React(Reaction::Await(c), v, ok) => self.resume_task(c, if ok { Resume::Next } else { Resume::Throw }, v),
            Job::React(Reaction::Then { ok: f, err: g, resolve, reject, promise }, v, ok) => {
                let f = if ok { f } else { g };
                // What is needed after the call stays reachable on the stack.
                self.stack.extend([resolve.clone(), reject.clone(), promise.clone()]);
                let r = if self.is_callable(&f) {
                    self.call_task(&f, Value::Undefined, alloc::vec![v])
                } else if ok {
                    Ok(v)
                } else {
                    Err(Ctl::Throw(v))
                };
                let (v, ok) = match r {
                    Ok(v) => (v, true),
                    Err(Ctl::Throw(v)) => (v, false),
                    Err(e) => return Err(e),
                };
                if let Value::Obj(p) = promise
                    && matches!(resolve, Value::Undefined)
                {
                    if ok {
                        return self.resolve_promise(p, v);
                    }
                    self.settle(p, v, false);
                } else if !matches!(resolve, Value::Undefined) {
                    self.call(if ok { &resolve } else { &reject }, Value::Undefined, alloc::vec![v])?;
                }
                Ok(())
            }
        }
    }

    // ---- text forms ---------------------------------------------------------------

    /// A readable form of an exception (for the console).
    pub fn describe_error(&mut self, v: &Value) -> String {
        if let Value::Obj(id) = v
            && matches!(self.obj(*id).kind, Kind::Error)
        {
            let mut field = |n: u32, d: &str| match self.get_atom(v, n).and_then(|x| self.to_string(&x)) {
                Ok(s) => s,
                Err(_) => JsStr::from(d),
            };
            let (name, msg) = (field(names::NAME, "Error"), field(names::MESSAGE, ""));
            return if msg.is_empty() { name.to_string() } else { format!("{name}: {msg}") };
        }
        self.display(v)
    }

    /// `String(v)`, or a readable form if that fails.
    pub fn to_display_string(&mut self, v: &Value) -> String {
        match v {
            Value::Sym(_) => self.display(v),
            _ => self.to_string(v).map(|s| s.to_string()).unwrap_or_default(),
        }
    }

    /// `console.log` form of a value.
    pub fn display(&mut self, v: &Value) -> String {
        let mut seen = Vec::new();
        let mut out = String::new();
        self.display_inner(v, 0, &mut seen, &mut out);
        out
    }
    /// A short form for messages.
    pub(crate) fn display_short(&mut self, v: &Value) -> String {
        match v {
            Value::Obj(_) if self.is_callable(v) => String::from("function"),
            Value::Obj(o) if matches!(self.heap.get(*o).kind, Kind::Array(_) | Kind::Stale(_)) => String::from("array"),
            Value::Obj(_) => String::from("object"),
            Value::Str(s) if s.units() > 40 => format!("{}...", s.slice(0, 40)),
            v => self.display(v),
        }
    }

    fn display_list(
        &mut self,
        items: &[(Option<Value>, Value)],
        (open, close, sep): (&str, &str, &str),
        depth: usize,
        seen: &mut Vec<ObjId>,
        out: &mut String,
    ) {
        out.push_str(open);
        for (i, (k, v)) in items.iter().take(100).enumerate() {
            out.push_str(if i == 0 { " " } else { ", " });
            if let Some(k) = k {
                match k {
                    Value::Str(s) if sep == ": " => out.push_str(s),
                    k => self.display_inner(k, depth + 1, seen, out),
                }
                out.push_str(sep);
            }
            self.display_inner(v, depth + 1, seen, out);
        }
        if items.len() > 100 {
            out.push_str(&format!(", ... {} more", items.len() - 100));
        }
        out.push_str(if items.is_empty() { close.trim_start() } else { close });
    }

    fn display_inner(&mut self, v: &Value, depth: usize, seen: &mut Vec<ObjId>, out: &mut String) {
        let id = match v {
            Value::Str(s) if depth > 0 => {
                let mut b = StrBuf::default();
                quote(s, &mut b);
                return out.push_str(&b.finish());
            }
            Value::Sym(a) => return out.push_str(&format!("Symbol({})", self.atoms.list[*a as usize].text)),
            Value::BigInt(b) => return out.push_str(&format!("{}n", b.to_text(10))),
            Value::Num(n) if *n == 0.0 && n.is_sign_negative() => return out.push_str("-0"),
            Value::Obj(id) => *id,
            v => return out.push_str(&self.to_string(v).map(|s| s.to_string()).unwrap_or_default()),
        };
        if seen.contains(&id) {
            return out.push_str("[Circular]");
        }
        if depth > 3 || out.len() > 100_000 {
            return out.push_str("[Object]");
        }
        // Accessors are not run and proxies not asked: this only looks.
        let name = |it: &mut Interp, id: ObjId, k: u32| match it.find(id, PropKey::atom(k)) {
            Ok(Some(Value::Str(s))) => Some(s),
            _ => None,
        };
        if self.is_callable(v) {
            let n = name(self, id, names::NAME).filter(|n| !n.is_empty()).unwrap_or(JsStr::from("anonymous"));
            let class = matches!(&self.heap.get(id).kind, Kind::Func(c) if c.proto.class);
            return out.push_str(&if class { format!("[class {n}]") } else { format!("[Function: {n}]") });
        }
        seen.push(id);
        let keys: Vec<(Option<Value>, Value)> = match &self.heap.get(id).kind {
            Kind::Proxy(..) => Vec::new(),
            _ => {
                let ks = self.enum_keys(id).unwrap_or_default();
                ks.into_iter()
                    .take(200)
                    .filter_map(|k| {
                        let v = match self.own(id, k)?.v {
                            Value::Accessor(..) => Value::Sym(names::sym::ITERATOR),
                            v => v,
                        };
                        Some((Some(self.key_value(k)), v))
                    })
                    .collect()
            }
        };
        match &self.heap.get(id).kind {
            Kind::Array(a) => {
                let items: Vec<_> = a.iter().take(101).map(|x| (None, x.clone().unhole())).collect();
                self.display_list(&items, ("[", " ]", ""), depth, seen, out);
            }
            Kind::Error => {
                let s = self.describe_error(v);
                out.push_str(&s);
            }
            Kind::Map(m) => {
                let items: Vec<_> = m.entries.iter().filter(|e| !matches!(e.0, Value::Empty)).take(101).map(|e| (Some(e.0.clone()), e.1.clone())).collect();
                let open = format!("Map({}) {{", m.live);
                self.display_list(&items, (&open, " }", " => "), depth, seen, out);
            }
            Kind::Set(m) => {
                let items: Vec<_> = m.entries.iter().filter(|e| !matches!(e.0, Value::Empty)).take(101).map(|e| (None, e.0.clone())).collect();
                let open = format!("Set({}) {{", m.live);
                self.display_list(&items, (&open, " }", ""), depth, seen, out);
            }
            Kind::Promise(p) => {
                let (s, v) = match &p.state {
                    PromiseState::Pending => ("<pending>", None),
                    PromiseState::Fulfilled(v) => ("", Some(v.clone())),
                    PromiseState::Rejected(v) => ("<rejected> ", Some(v.clone())),
                };
                out.push_str(&format!("Promise {{ {s}"));
                if let Some(v) = v {
                    self.display_inner(&v, depth + 1, seen, out);
                }
                out.push_str(" }");
            }
            Kind::Date(_) | Kind::RegExp(_) => {
                let s = self.to_string(v).unwrap_or(JsStr::from("[object]"));
                out.push_str(&s);
            }
            Kind::Prim(p) => {
                let p = p.clone();
                let t = match &p {
                    Value::Str(_) => "String",
                    Value::Num(_) => "Number",
                    Value::Bool(_) => "Boolean",
                    _ => "Object",
                };
                out.push_str(&format!("[{t}: "));
                self.display_inner(&p, depth + 1, seen, out);
                out.push(']');
            }
            _ => {
                let class = match self.find(id, PropKey::atom(names::CONSTRUCTOR)) {
                    Ok(Some(Value::Obj(c))) => name(self, c, names::NAME).filter(|n| !n.is_empty() && n.as_str() != "Object"),
                    _ => None,
                };
                let open = class.map_or(String::from("{"), |n| format!("{n} {{"));
                self.display_list(&keys, (&open, " }", ": "), depth, seen, out);
            }
        }
        seen.pop();
    }
}
