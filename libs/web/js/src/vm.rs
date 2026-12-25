//! The stack machine. JavaScript calls use frames of its own, not the native
//! stack; a generator is a frame put aside.
//!
//! A call finds the function, `this` and the arguments on the value stack and
//! leaves its result in their place. The arguments become the first locals.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use crate::ast::{BinOp, Ctor};
use crate::code::{Op, Proto, Up};
use crate::heap::*;
use crate::interp::*;
use crate::names::{self, sym};
use crate::object::Desc;
use crate::value::*;

type R<T = ()> = Result<T, Ctl>;

/// Operations the library written in JavaScript uses as `%name(...)`.
pub const INTRINSICS: &[&str] = &["resume", "typeError", "rangeError", "isObject", "isCallable", "toObject", "toLength", "toInt", "put", "species", "isCtor"];

/// A running function.
pub struct Frame {
    pub proto: Rc<Proto>,
    pub cells: Rc<[CellRef]>,
    pub pc: usize,
    /// Its first local; `this` and the function are right below.
    pub base: usize,
    /// Active handlers: where to go on, and the stack height above `base`.
    pub tries: Vec<(u32, u32)>,
    /// All arguments, if the function asks for them.
    pub args: Vec<Value>,
    pub new_target: Value,
    /// The generator or async function this is part of.
    pub coro: ObjId,
    /// Called with `new`.
    pub ctor: bool,
    /// Continued after a wait: nobody takes the result.
    pub resumed: bool,
}

impl Interp {
    fn pop(&mut self) -> Value {
        self.stack.pop().unwrap_or(Value::Undefined)
    }
    fn top(&self) -> &Value {
        self.stack.last().unwrap_or(&Value::Undefined)
    }
    fn peek(&self, n: usize) -> &Value {
        &self.stack[self.stack.len() - 1 - n]
    }
    fn frame(&mut self) -> &mut Frame {
        let n = self.frames.len() - 1;
        &mut self.frames[n]
    }

    // ---- calls --------------------------------------------------------------------

    pub fn is_callable(&self, v: &Value) -> bool {
        let Value::Obj(o) = v else { return false };
        match &self.heap.get(*o).kind {
            Kind::Func(_) | Kind::Native(..) | Kind::Bound(_) => true,
            Kind::Proxy(t, _) => self.heap.get(*o).ctor || *t != NONE && self.is_callable(&Value::Obj(*t)),
            _ => false,
        }
    }
    pub fn is_ctor(&self, v: &Value) -> bool {
        let mut v = v;
        // Not by recursion: a function may be bound over and over.
        while let Value::Obj(o) = v
            && let Kind::Bound(b) = &self.heap.get(*o).kind
        {
            v = &b.0;
        }
        let Value::Obj(o) = v else { return false };
        let o = self.heap.get(*o);
        match &o.kind {
            Kind::Func(c) => c.proto.class || !(c.proto.arrow || c.proto.method || c.proto.is_async || c.proto.gener),
            Kind::Native(..) => o.ctor,
            Kind::Proxy(..) => o.ctor,
            _ => false,
        }
    }

    /// Start the call of the function below `n` arguments. Afterwards either
    /// a frame was added or the result is on the stack.
    pub fn enter(&mut self, n: usize, new_target: Option<Value>) -> R {
        let at = self.stack.len() - n - 2;
        let Value::Obj(id) = self.stack[at] else { return Err(self.not_callable(new_target.is_some())) };
        self.steps += 10;
        match &self.heap.get(id).kind {
            Kind::Func(c) => {
                let (proto, cells) = (c.proto.clone(), c.cells.clone());
                if self.frames.len() >= MAX_FRAMES || self.stack.len() + proto.locals as usize > MAX_STACK {
                    return Err(self.too_deep());
                }
                match &new_target {
                    None => {
                        if proto.class {
                            let name = proto.name.map_or(JsStr::from(""), |n| self.atoms.list[n as usize].text.clone());
                            return Err(self.type_error(&format!("class constructor {name} cannot be invoked without 'new'")));
                        }
                        if !proto.strict && !proto.arrow {
                            match &self.stack[at + 1] {
                                Value::Obj(_) => {}
                                v if v.is_nullish() => self.stack[at + 1] = Value::Obj(self.global),
                                v => {
                                    let v = v.clone();
                                    self.stack[at + 1] = Value::Obj(self.to_object(&v)?);
                                }
                            }
                        }
                    }
                    Some(nt) => {
                        if !self.is_ctor(&Value::Obj(id)) {
                            return Err(self.not_callable(true));
                        }
                        self.stack[at + 1] = if proto.ctor == Some(Ctor::Derived) {
                            Value::Empty
                        } else {
                            let p = self.proto_from(nt, self.protos.object)?;
                            Value::Obj(self.alloc(Kind::Ordinary, Some(p))?)
                        };
                    }
                }
                let mut coro = NONE;
                if proto.is_async && !proto.gener {
                    let promise = Value::Obj(self.new_promise()?);
                    coro = self.alloc(Kind::Coro(Box::new(new_coro(CoroKind::Async, CoroState::Running, promise))), None)?;
                }
                let base = at + 2;
                let args = if proto.keep_args { self.stack[base..].to_vec() } else { Vec::new() };
                self.stack.truncate(base + proto.params as usize);
                self.stack.resize(base + proto.locals as usize, Value::Undefined);
                let ctor = new_target.is_some();
                let new_target = new_target.unwrap_or(Value::Undefined);
                self.frames.push(Frame { proto, cells, pc: 0, base, tries: Vec::new(), args, new_target, coro, ctor, resumed: false });
                Ok(())
            }
            Kind::Native(f, data) => {
                let (f, data) = (*f, data.clone());
                if new_target.is_some() && !self.heap.get(id).ctor {
                    return Err(self.not_callable(true));
                }
                let args = self.stack.split_off(at + 2);
                let this = self.pop();
                // The function stays on the stack while it runs.
                let nc = NativeCall { data, is_new: new_target.is_some(), new_target, callee: id };
                let v = f(self, this, args, &nc)?;
                self.stack.truncate(at);
                self.stack.push(v);
                Ok(())
            }
            Kind::Bound(b) => {
                let (f, this, args) = (b.0.clone(), b.1.clone(), b.2.clone());
                let nt = new_target.map(|t| if matches!(t, Value::Obj(o) if o == id) { f.clone() } else { t });
                self.stack[at] = f;
                self.stack[at + 1] = this;
                let k = args.len();
                self.stack.splice(at + 2..at + 2, args);
                self.deep()?;
                self.enter(n + k, nt)
            }
            Kind::Proxy(t, _) if self.heap.get(id).ctor || self.is_callable(&Value::Obj(id)) => {
                let t = *t;
                if new_target.is_some() && !self.heap.get(id).ctor {
                    return Err(self.not_callable(true));
                }
                let trap = self.trap(id, if new_target.is_some() { names::CONSTRUCT } else { names::APPLY })?;
                let Some((h, f)) = trap else {
                    self.stack[at] = Value::Obj(t);
                    let nt = new_target.map(|x| if matches!(x, Value::Obj(o) if o == id) { Value::Obj(t) } else { x });
                    return self.enter(n, nt);
                };
                let args = self.stack.split_off(at + 2);
                let list = self.new_array(args)?;
                let this = self.stack[at + 1].clone();
                let v = match new_target {
                    Some(nt) => {
                        let v = self.call(&f, h, alloc::vec![Value::Obj(t), list, nt])?;
                        if !matches!(v, Value::Obj(_)) {
                            return Err(self.type_error("the construct trap must return an object"));
                        }
                        v
                    }
                    None => self.call(&f, h, alloc::vec![Value::Obj(t), this, list])?,
                };
                self.stack.truncate(at);
                self.stack.push(v);
                Ok(())
            }
            _ => Err(self.not_callable(new_target.is_some())),
        }
    }
    fn not_callable(&mut self, ctor: bool) -> Ctl {
        if ctor {
            return self.type_error("not a constructor");
        }
        let what = self.source_here(true).unwrap_or(JsStr::from("value"));
        self.type_error(&format!("{what} is not a function"))
    }
    pub fn too_deep(&mut self) -> Ctl {
        self.range_error("maximum call stack size exceeded")
    }

    /// The `prototype` of a constructor called with `new`.
    pub fn proto_from(&mut self, nt: &Value, default: ObjId) -> R<ObjId> {
        Ok(self.get_atom(nt, names::PROTOTYPE)?.as_obj().unwrap_or(default))
    }

    fn call_raw(&mut self, f: &Value, this: Value, args: Vec<Value>, nt: Option<Value>, pin: bool) -> Res {
        self.deep()?;
        let (h, d) = (self.stack.len(), self.frames.len());
        let n = args.len();
        self.stack.push(f.clone());
        self.stack.push(this);
        self.stack.extend(args);
        self.pinned += pin as u32;
        let mut r = self.enter(n, nt);
        if r.is_ok() && self.frames.len() > d {
            r = self.run_frames(d);
        }
        self.pinned -= pin as u32;
        let r = r.map(|_| self.pop());
        self.stack.truncate(h);
        self.frames.truncate(d);
        r
    }
    /// Call a function from native code; nothing is collected meanwhile.
    pub fn call(&mut self, f: &Value, this: Value, args: Vec<Value>) -> Res {
        self.call_raw(f, this, args, None, true)
    }
    pub fn construct(&mut self, f: &Value, args: Vec<Value>, new_target: Option<&Value>) -> Res {
        if !self.is_ctor(f) {
            return Err(self.type_error("not a constructor"));
        }
        self.call_raw(f, Value::Undefined, args, Some(new_target.unwrap_or(f).clone()), true)
    }
    /// Call a function when no other code holds values: garbage may be
    /// collected while it runs.
    pub fn call_task(&mut self, f: &Value, this: Value, args: Vec<Value>) -> Res {
        self.call_raw(f, this, args, None, false)
    }

    /// Run until only `depth` frames are left; the result is on the stack.
    pub fn run_frames(&mut self, depth: usize) -> R {
        loop {
            let v = match self.exec(depth) {
                Ok(()) => return Ok(()),
                Err(Ctl::Throw(v)) => v,
                Err(e) => {
                    self.frames.truncate(depth);
                    return Err(e);
                }
            };
            loop {
                if self.frames.len() <= depth {
                    return Err(Ctl::Throw(v));
                }
                let f = self.frame();
                let base = f.base;
                if let Some((pc, sp)) = f.tries.pop() {
                    f.pc = pc as usize;
                    self.stack.truncate(base + sp as usize);
                    self.stack.push(v);
                    break;
                }
                self.stack.truncate(base - 2);
                if let Some(f) = self.frames.pop()
                    && f.coro != NONE
                    && self.coro_failed(&f, &v)?
                {
                    if self.frames.len() == depth {
                        return Ok(());
                    }
                    break;
                }
            }
        }
    }

    // ---- generators and async functions ---------------------------------------------

    pub fn iter_result(&mut self, v: Value, done: bool) -> Res {
        let o = self.new_object()?;
        let p = &mut self.heap.get_mut(o).props;
        p.push(PropKey::atom(names::VALUE), v, PLAIN);
        p.push(PropKey::atom(names::DONE), Value::Bool(done), PLAIN);
        Ok(Value::Obj(o))
    }
    pub fn coro(&mut self, id: ObjId) -> Option<&mut Coro> {
        match &mut self.heap.get_mut(id).kind {
            Kind::Coro(c) => Some(c),
            _ => None,
        }
    }

    /// Put the running frame aside.
    fn suspend(&mut self, state: CoroState) -> Option<(ObjId, bool)> {
        let f = self.frames.pop()?;
        let stack = self.stack.split_off(f.base - 2);
        let (id, resumed) = (f.coro, f.resumed);
        let c = self.coro(id)?;
        c.state = state;
        c.stack = stack;
        c.frame = Some(Box::new(f));
        Some((id, resumed))
    }

    /// Put a suspended function back on the stack and hand it a value.
    fn resume(&mut self, id: ObjId, how: Resume, v: Value) -> R {
        if self.frames.len() >= MAX_FRAMES {
            return Err(self.too_deep());
        }
        let base = self.stack.len() + 2;
        let Some(c) = self.coro(id) else { return Ok(()) };
        let first = c.state == CoroState::Start;
        c.state = CoroState::Running;
        let stack = core::mem::take(&mut c.stack);
        let Some(mut f) = c.frame.take() else { return Ok(()) };
        self.stack.extend(stack);
        f.base = base;
        f.resumed = true;
        let code = &f.proto.code;
        let mut throw = false;
        if first {
            // The value of the first `next` goes nowhere.
        } else if matches!(code.get(f.pc), Some(Op::YieldStar(_))) {
            self.stack.push(v.clone());
            self.stack.push(Value::Num(how as u8 as f64));
        } else {
            match (how, code.get(f.pc.wrapping_sub(1))) {
                (Resume::Throw, _) => throw = true,
                (Resume::Next, Some(Op::Yield(t))) => {
                    f.pc = *t as usize;
                    self.stack.push(v.clone());
                }
                _ => self.stack.push(v.clone()),
            }
        }
        self.frames.push(*f);
        if throw { Err(Ctl::Throw(v)) } else { Ok(()) }
    }

    /// `next`, `throw` or `return` of a generator: goes on with it, or leaves the result.
    fn gen_resume(&mut self, g: &Value, how: Resume, v: Value) -> R {
        let state = match g {
            Value::Obj(o) => self.coro(*o).filter(|c| c.kind == CoroKind::Generator).map(|c| (*o, c.state)),
            _ => None,
        };
        let Some((id, state)) = state else { return Err(self.type_error("not a generator")) };
        match (state, how) {
            (CoroState::Running, _) => Err(self.type_error("generator is already running")),
            (CoroState::Suspended, _) | (CoroState::Start, Resume::Next) => self.resume(id, how, v),
            _ => {
                if let Some(c) = self.coro(id) {
                    c.state = CoroState::Done;
                    c.frame = None;
                    c.stack = Vec::new();
                }
                let v = match how {
                    Resume::Throw => return Err(Ctl::Throw(v)),
                    Resume::Next => Value::Undefined,
                    Resume::Return => v,
                };
                let r = self.iter_result(v, true)?;
                self.stack.push(r);
                Ok(())
            }
        }
    }

    /// Continue an async function from a queued job.
    pub fn resume_task(&mut self, id: ObjId, how: Resume, v: Value) -> R {
        let (h, d) = (self.stack.len(), self.frames.len());
        let mut r = self.resume(id, how, v);
        if let Err(Ctl::Throw(v)) = r {
            // Raised at the `await` itself.
            r = self.raise(v, d);
        } else if r.is_ok() && self.frames.len() > d {
            r = self.run_frames(d);
        }
        self.stack.truncate(h);
        self.frames.truncate(d);
        r?;
        if self.coro(id).is_some_and(|c| c.kind == CoroKind::AsyncGenerator) {
            self.agen_drain(id)?;
        }
        Ok(())
    }
    /// Throw in the topmost frame and go on from its handler.
    fn raise(&mut self, v: Value, d: usize) -> R {
        self.raised = Some(v);
        self.run_frames(d)
    }

    /// Serve the waiting requests of an async generator.
    pub fn agen_drain(&mut self, id: ObjId) -> R {
        loop {
            let Some(c) = self.coro(id) else { return Ok(()) };
            let Some((how, v, p)) = c.queue.front().cloned() else { return Ok(()) };
            let promise = p.as_obj().unwrap_or(NONE);
            match (c.state, how) {
                (CoroState::Running, _) => return Ok(()),
                (CoroState::Start, Resume::Throw | Resume::Return) => {
                    c.state = CoroState::Done;
                    c.frame = None;
                    c.stack = Vec::new();
                }
                (CoroState::Done, _) => {
                    c.queue.pop_front();
                    match how {
                        Resume::Next => {
                            let r = self.iter_result(Value::Undefined, true)?;
                            self.resolve_promise(promise, r)?;
                        }
                        Resume::Throw => self.settle(promise, v, false),
                        Resume::Return => {
                            let f = self.native("", 1, |it, _, mut a, _| it.iter_result(arg(&mut a, 0), true), Value::Undefined)?;
                            let inner = self.promise_resolve(&v)?;
                            self.react(
                                inner,
                                Reaction::Then { ok: Value::Obj(f), err: Value::Undefined, resolve: Value::Undefined, reject: Value::Undefined, promise: p },
                            );
                        }
                    }
                }
                _ => return self.resume_task(id, how, v),
            }
        }
    }

    /// The result of a request to an async generator.
    fn agen_answer(&mut self, id: ObjId, r: Result<(Value, bool), Value>) -> R {
        let Some((_, _, Value::Obj(p))) = self.coro(id).and_then(|c| c.queue.pop_front()) else { return Ok(()) };
        match r {
            Ok((v, done)) => {
                let r = self.iter_result(v, done)?;
                self.resolve_promise(p, r)
            }
            Err(e) => {
                self.settle(p, e, false);
                Ok(())
            }
        }
    }

    /// An exception left the frame of a coroutine; true if it ends there.
    fn coro_failed(&mut self, f: &Frame, v: &Value) -> R<bool> {
        let Some(c) = self.coro(f.coro) else { return Ok(false) };
        c.state = CoroState::Done;
        let (kind, promise) = (c.kind, c.promise.clone());
        match kind {
            CoroKind::Generator => return Ok(false),
            CoroKind::Async => {
                self.settle(promise.as_obj().unwrap_or(NONE), v.clone(), false);
                self.stack.push(if f.resumed { Value::Undefined } else { promise });
            }
            CoroKind::AsyncGenerator => {
                self.agen_answer(f.coro, Err(v.clone()))?;
                self.stack.push(Value::Undefined);
            }
        }
        Ok(true)
    }

    /// Leave the running function with a value.
    fn finish(&mut self, mut v: Value) -> R {
        let Some(f) = self.frames.pop() else { return Ok(()) };
        if f.ctor && !matches!(v, Value::Obj(_)) {
            v = self.stack[f.base - 1].clone();
        }
        self.stack.truncate(f.base - 2);
        if f.coro != NONE
            && let Some(c) = self.coro(f.coro)
        {
            c.state = CoroState::Done;
            let (kind, promise) = (c.kind, c.promise.clone());
            v = match kind {
                CoroKind::Generator => self.iter_result(v, true)?,
                CoroKind::Async => {
                    self.resolve_promise(promise.as_obj().unwrap_or(NONE), v)?;
                    if f.resumed { Value::Undefined } else { promise }
                }
                CoroKind::AsyncGenerator => {
                    self.agen_answer(f.coro, Ok((v, true)))?;
                    Value::Undefined
                }
            };
        }
        self.stack.push(v);
        Ok(())
    }

    // ---- iteration ----------------------------------------------------------------

    /// Whether the built-in array iteration is as this library made it.
    fn plain_iteration(&mut self) -> bool {
        let (p, k) = (self.protos.iter, PropKey::atom(names::NEXT));
        matches!((self.heap.get(p).props.get(k), &self.lib[LIB_ITER_NEXT]), (Some(Prop { v: Value::Obj(a), .. }), Value::Obj(b)) if a == b)
    }
    /// An iterator and its state: a position in an array, null for a built-in
    /// iterator, the `next` method of any other, undefined when it is done.
    fn get_iter(&mut self, v: &Value, fast: bool) -> R<(Value, Value)> {
        let k = PropKey::sym(sym::ITERATOR);
        let f = self.get_key(v, k)?;
        if fast
            && let (Value::Obj(f), Value::Obj(o)) = (&f, v)
            && matches!(&self.lib[LIB_VALUES], Value::Obj(x) if x == f)
            && matches!(self.heap.get(*o).kind, Kind::Array(_))
            && self.plain_iteration()
        {
            return Ok((v.clone(), Value::Num(0.0)));
        }
        if !self.is_callable(&f) {
            let what = self.display_short(v);
            return Err(self.type_error(&format!("{what} is not iterable")));
        }
        let it = self.call(&f, v.clone(), Vec::new())?;
        let Value::Obj(o) = it else { return Err(self.type_error("iterator is not an object")) };
        if fast && matches!(self.heap.get(o).kind, Kind::Iter(_)) && self.plain_iteration() {
            return Ok((it, Value::Null));
        }
        let next = self.get_atom(&it, names::NEXT)?;
        Ok((it, next))
    }

    /// The next element of a built-in iterator.
    pub fn iter_next(&mut self, id: ObjId) -> R<Option<Value>> {
        let Kind::Iter(s) = &self.heap.get(id).kind else { return Err(self.type_error("not an iterator")) };
        if s.done {
            return Ok(None);
        }
        let (over, pos, what) = (s.over.clone(), s.pos.clone(), s.what);
        let i = pos.get();
        let mut pair = None;
        match &over {
            Value::Str(s) => {
                if let Some(c) = s.unit(i) {
                    let two = (0xd800..0xdc00).contains(&c) && s.unit(i + 1).is_some_and(|d| (0xdc00..0xe000).contains(&d));
                    let n = 1 + two as usize;
                    pos.set(i + n);
                    return Ok(Some(Value::Str(s.slice(i, i + n))));
                }
            }
            Value::Obj(o) => {
                if let Kind::Map(m) | Kind::Set(m) = &self.heap.get(*o).kind {
                    let mut i = i;
                    while let Some(e) = m.entries.get(i) {
                        i += 1;
                        if !matches!(e.0, Value::Empty) {
                            pair = Some(e.clone());
                            break;
                        }
                    }
                    pos.set(i);
                } else if i < self.length_of(&over)? {
                    pos.set(i + 1);
                    let v = if what == IterWhat::Keys { Value::Undefined } else { self.get_key(&over, PropKey::index(i).unwrap_or(PropKey::atom(0)))? };
                    pair = Some((Value::Num(i as f64), v));
                }
            }
            _ => {}
        }
        match (pair, what) {
            (None, _) => {
                if let Kind::Iter(s) = &mut self.heap.get_mut(id).kind {
                    s.done = true;
                    s.over = Value::Undefined;
                }
                Ok(None)
            }
            (Some((k, _)), IterWhat::Keys) => Ok(Some(k)),
            (Some((_, v)), IterWhat::Values) => Ok(Some(v)),
            (Some((k, v)), IterWhat::Entries) => self.new_array(alloc::vec![k, v]).map(Some),
        }
    }
    pub fn new_iter(&mut self, over: Value, what: IterWhat) -> Res {
        let pos = match &over {
            Value::Obj(o) => match &mut self.heap.get_mut(*o).kind {
                Kind::Map(m) | Kind::Set(m) => m.position(),
                _ => Rc::new(Cell::new(0)),
            },
            _ => Rc::new(Cell::new(0)),
        };
        let p = match &over {
            Value::Str(_) => self.protos.string_iter,
            Value::Obj(o) => match self.heap.get(*o).kind {
                Kind::Map(_) => self.protos.map_iter,
                Kind::Set(_) => self.protos.set_iter,
                _ => self.protos.array_iter,
            },
            _ => self.protos.iter,
        };
        Ok(Value::Obj(self.alloc(Kind::Iter(Box::new(IterState { over, pos, what, done: false })), Some(p))?))
    }

    /// One step of `(iterator, state)` from [`Interp::get_iter`].
    fn iter_step(&mut self, it: &Value, st: &mut Value) -> R<Option<Value>> {
        let Value::Obj(o) = *it else { return Ok(None) };
        if matches!(st, Value::Num(_)) {
            self.renew(o);
        }
        let r = match &mut *st {
            Value::Undefined => return Ok(None),
            Value::Num(i) => match &self.heap.get(o).kind {
                Kind::Array(a) if (*i as usize) < a.len() => {
                    let v = a[*i as usize].clone();
                    let k = PropKey::index(*i as usize);
                    *i += 1.0;
                    match (v, k) {
                        (Value::Empty, Some(k)) => Some(self.get_key(it, k)?),
                        (v, _) => Some(v),
                    }
                }
                _ => None,
            },
            Value::Null => self.iter_next(o)?,
            _ => {
                // While `next` runs, an error from it must not close the iterator.
                let f = core::mem::take(st);
                if !self.is_callable(&f) {
                    return Err(self.type_error("iterator.next is not a function"));
                }
                let r = self.call(&f, it.clone(), Vec::new())?;
                if !matches!(r, Value::Obj(_)) {
                    return Err(self.type_error("iterator result is not an object"));
                }
                if self.get_atom(&r, names::DONE)?.truthy() {
                    None
                } else {
                    let v = self.get_atom(&r, names::VALUE)?;
                    *st = f;
                    Some(v)
                }
            }
        };
        if r.is_none() {
            *st = Value::Undefined;
        }
        Ok(r)
    }
    fn iter_close(&mut self, it: &Value, st: &Value) -> R {
        if matches!(st, Value::Obj(_))
            && let Some(f) = self.get_method(it, PropKey::atom(names::RETURN))?
        {
            let r = self.call(&f, it.clone(), Vec::new())?;
            if !matches!(r, Value::Obj(_)) {
                return Err(self.type_error("iterator result is not an object"));
            }
        }
        Ok(())
    }
    /// All elements of an iterable, handed to `f`.
    pub fn iterate(&mut self, v: &Value, f: &mut dyn FnMut(&mut Interp, Value) -> R) -> R {
        let (it, mut st) = self.get_iter(v, true)?;
        // The iterator is kept from being collected by whoever holds `v`:
        // native code never runs with collection on.
        while let Some(x) = self.iter_step(&it, &mut st)? {
            self.steps += 1;
            self.check_steps()?;
            if let Err(e) = f(self, x) {
                let _ = self.iter_close(&it, &st);
                return Err(e);
            }
        }
        Ok(())
    }
    pub fn list_from(&mut self, v: &Value) -> R<Vec<Value>> {
        let mut out = Vec::new();
        self.iterate(v, &mut |it, x| {
            if out.len() >= MAX_ARRAY {
                return Err(it.range_error("invalid array length"));
            }
            if out.len() & 0xfff == 0xfff {
                it.charge(0x10000)?;
            }
            out.push(x);
            Ok(())
        })?;
        Ok(out)
    }

    // ---- the machine --------------------------------------------------------------

    pub fn check_steps(&mut self) -> R {
        if self.steps > self.step_limit {
            if self.show_stacks {
                let calls = self.calls();
                self.console.push(format!("stopped{calls}"));
            }
            return Err(Ctl::Halt("script took too long"));
        }
        self.charge(0)
    }
    /// A place where nothing but the stack holds values.
    #[inline]
    fn safepoint(&mut self) -> R {
        self.check_steps()?;
        if self.allocated >= self.gc_at || self.debt > MAX_DEBT {
            self.collect_running()?;
        }
        Ok(())
    }

    fn cell(&self, i: usize) -> Option<&CellRef> {
        match &self.stack[i] {
            Value::Cell(c) => Some(c),
            _ => None,
        }
    }
    fn unset(&mut self) -> Ctl {
        let n = self.source_here(false).unwrap_or(JsStr::from("this"));
        if n.as_str() == "" || self.frames.last().is_some_and(|f| f.proto.ctor == Some(Ctor::Derived)) && n.as_str() == "this" {
            return self.reference_error("must call super constructor before accessing 'this'");
        }
        self.reference_error(&format!("cannot access '{n}' before initialization"))
    }

    #[allow(clippy::cognitive_complexity)]
    fn exec(&mut self, depth: usize) -> R {
        if let Some(v) = self.raised.take() {
            return Err(Ctl::Throw(v));
        }
        'frame: loop {
            if self.frames.len() <= depth {
                return Ok(());
            }
            let f = self.frame();
            let (proto, cells, base) = (f.proto.clone(), f.cells.clone(), f.base);
            let mut pc = f.pc;
            let code = &proto.code[..];
            // Save the position before anything that can fail or call.
            macro_rules! save {
                () => {
                    self.frame().pc = pc
                };
            }
            // Go on in whatever frame is on top now, or here.
            macro_rules! entered {
                ($r:expr) => {{
                    let n = self.frames.len();
                    $r?;
                    if self.frames.len() != n {
                        continue 'frame;
                    }
                }};
            }
            loop {
                let op = code[pc];
                pc += 1;
                match op {
                    // The compiler turns the last two into others.
                    Op::Nop | Op::InitLex(_) | Op::Fresh(_) => {}
                    Op::Const(i) => self.stack.push(proto.consts[i as usize].clone()),
                    Op::Int(i) => self.stack.push(Value::Num(i as f64)),
                    Op::Undef => self.stack.push(Value::Undefined),
                    Op::Null => self.stack.push(Value::Null),
                    Op::Bool(b) => self.stack.push(Value::Bool(b)),
                    Op::Empty => self.stack.push(Value::Empty),
                    Op::Pop => {
                        self.stack.pop();
                    }
                    Op::Dup => {
                        let v = self.top().clone();
                        self.stack.push(v);
                    }
                    Op::Dup2 => {
                        let (a, b) = (self.peek(1).clone(), self.top().clone());
                        self.stack.push(a);
                        self.stack.push(b);
                    }
                    Op::Swap => {
                        let n = self.stack.len();
                        self.stack.swap(n - 1, n - 2);
                    }
                    Op::RotUp => {
                        let n = self.stack.len();
                        self.stack[n - 3..].rotate_left(1);
                    }
                    Op::RotDown => {
                        let n = self.stack.len();
                        self.stack[n - 3..].rotate_right(1);
                    }
                    Op::RotDown4 => {
                        let n = self.stack.len();
                        self.stack[n - 4..].rotate_right(1);
                    }
                    Op::GetLoc(i) => {
                        let v = self.stack[base + i as usize].clone();
                        self.stack.push(v);
                    }
                    Op::GetLoc2(a, b) => {
                        let (a, b) = (self.stack[base + a as usize].clone(), self.stack[base + b as usize].clone());
                        self.stack.push(a);
                        self.stack.push(b);
                    }
                    Op::GetLocChk(i) => {
                        let v = self.stack[base + i as usize].clone();
                        if matches!(v, Value::Empty) {
                            save!();
                            return Err(self.unset());
                        }
                        self.stack.push(v);
                    }
                    Op::SetLoc(i) => {
                        let v = self.pop();
                        self.stack[base + i as usize] = v;
                    }
                    Op::SetLocChk(i) => {
                        let v = self.pop();
                        if matches!(self.stack[base + i as usize], Value::Empty) {
                            save!();
                            return Err(self.unset());
                        }
                        self.stack[base + i as usize] = v;
                    }
                    Op::SetEmpty(i) => self.stack[base + i as usize] = Value::Empty,
                    Op::NewCell(i) => self.stack[base + i as usize] = Value::Cell(Rc::new(RefCell::new(Value::Empty))),
                    Op::BoxLoc(i) => {
                        let v = core::mem::replace(&mut self.stack[base + i as usize], Value::Undefined);
                        self.stack[base + i as usize] = Value::Cell(Rc::new(RefCell::new(v)));
                    }
                    Op::FreshCell(i) => {
                        let v = self.cell(base + i as usize).map_or(Value::Undefined, |c| c.borrow().clone());
                        self.stack[base + i as usize] = Value::Cell(Rc::new(RefCell::new(v)));
                    }
                    Op::GetCell(i) | Op::GetCellChk(i) => {
                        let v = self.cell(base + i as usize).map_or(Value::Undefined, |c| c.borrow().clone());
                        if matches!(v, Value::Empty) {
                            save!();
                            return Err(self.unset());
                        }
                        self.stack.push(v);
                    }
                    Op::SetCell(i) | Op::SetCellChk(i) => {
                        let v = self.pop();
                        if let Some(c) = self.cell(base + i as usize) {
                            let old = c.replace(v);
                            if matches!((op, old), (Op::SetCellChk(_), Value::Empty)) {
                                self.stack[base + i as usize] = Value::Cell(Rc::new(RefCell::new(Value::Empty)));
                                save!();
                                return Err(self.unset());
                            }
                        }
                    }
                    Op::GetUp(i) | Op::GetUpChk(i) => {
                        let v = cells[i as usize].borrow().clone();
                        if matches!(v, Value::Empty) {
                            save!();
                            return Err(self.unset());
                        }
                        self.stack.push(v);
                    }
                    Op::SetUp(i) => {
                        let v = self.pop();
                        cells[i as usize].replace(v);
                    }
                    Op::SetUpChk(i) => {
                        let v = self.pop();
                        if matches!(&*cells[i as usize].borrow(), Value::Empty) {
                            save!();
                            return Err(self.unset());
                        }
                        cells[i as usize].replace(v);
                    }
                    Op::ThrowConst(n) => {
                        save!();
                        let n = self.atoms.list[n as usize].text.clone();
                        return Err(self.type_error(&format!("assignment to constant variable '{n}'")));
                    }
                    Op::GetGlobal(n) => {
                        save!();
                        let v = self.get_global(n)?;
                        let Some(v) = v else {
                            let n = self.atoms.list[n as usize].text.clone();
                            return Err(self.reference_error(&format!("{n} is not defined")));
                        };
                        self.stack.push(v);
                    }
                    Op::TypeofGlobal(n) => {
                        save!();
                        let v = self.get_global(n)?.unwrap_or(Value::Undefined);
                        let t = self.type_of(&v);
                        self.stack.push(t);
                    }
                    Op::SetGlobal(n, strict) => {
                        save!();
                        let v = self.pop();
                        self.set_global(n, v, strict)?;
                    }
                    Op::DeclVar(n) => {
                        let k = PropKey::atom(n);
                        if self.own(self.global, k).is_none() {
                            let g = self.global;
                            self.heap.get_mut(g).props.push(k, Value::Undefined, ENUM | WRITE);
                        }
                    }
                    Op::DeclFn(n) => {
                        let v = self.pop();
                        let g = self.global;
                        self.heap.get_mut(g).props.set(PropKey::atom(n), v, ENUM | WRITE);
                    }
                    Op::DeclLex(n, konst) => self.declare_global(n, konst),
                    Op::InitGlobal(n) => {
                        let v = self.pop();
                        self.init_global(n, v);
                    }
                    Op::WithGet(k) | Op::WithHas(k) => {
                        save!();
                        let k = PropKey::from_raw(k);
                        let o = self.top().as_obj().unwrap_or(self.global);
                        let mut has = self.has(o, k)?;
                        if has {
                            let list = self.get_sym(&Value::Obj(o), sym::ITERATOR + 7)?;
                            if matches!(list, Value::Obj(_)) && self.get_key(&list, k)?.truthy() {
                                has = false;
                            }
                        }
                        if matches!(op, Op::WithGet(_)) {
                            self.stack.pop();
                            if has {
                                let v = self.get_key(&Value::Obj(o), k)?;
                                self.stack.push(v);
                            }
                        }
                        self.stack.push(Value::Bool(has));
                    }
                    Op::This => {
                        let v = self.stack[base - 1].clone();
                        self.stack.push(v);
                    }
                    Op::Callee => {
                        let v = self.stack[base - 2].clone();
                        self.stack.push(v);
                    }
                    Op::Home => {
                        let h = match &self.stack[base - 2] {
                            Value::Obj(f) => match &self.heap.get(*f).kind {
                                Kind::Func(c) if c.home != NONE => Value::Obj(c.home),
                                _ => Value::Undefined,
                            },
                            _ => Value::Undefined,
                        };
                        self.stack.push(h);
                    }
                    Op::NewTarget => {
                        let v = self.frame().new_target.clone();
                        self.stack.push(v);
                    }
                    Op::Arguments => {
                        let args = self.frame().args.clone();
                        let v = self.make_arguments(args, base, proto.strict)?;
                        self.stack.push(v);
                    }
                    Op::Rest(n) => {
                        let v = self.frame().args.get(n as usize..).map_or(Vec::new(), |a| a.to_vec());
                        let v = self.new_array(v)?;
                        self.stack.push(v);
                    }
                    Op::Closure(i) => {
                        let v = self.closure(&proto.protos[i as usize], &cells, base)?;
                        self.stack.push(Value::Obj(v));
                    }
                    Op::Object => {
                        let o = self.new_object()?;
                        self.stack.push(Value::Obj(o));
                    }
                    Op::Array(n) => {
                        let at = self.stack.len() - n as usize;
                        let v = self.stack.split_off(at);
                        let v = self.new_array(v)?;
                        self.stack.push(v);
                    }
                    Op::ArrayPush | Op::ArrayHole => {
                        let v = if op == Op::ArrayHole { Value::Empty } else { self.pop() };
                        self.append(alloc::vec![v])?;
                    }
                    Op::ArraySpread => {
                        save!();
                        let v = self.pop();
                        let list = self.list_from(&v)?;
                        self.append(list)?;
                    }
                    Op::DefField(k) => {
                        let v = self.pop();
                        if let Value::Obj(o) = *self.top() {
                            self.heap.get_mut(o).props.set(PropKey::from_raw(k), v, PLAIN);
                        }
                    }
                    Op::DefElem => {
                        save!();
                        let v = self.pop();
                        let k = self.pop();
                        let k = self.to_key(&k)?;
                        if let Value::Obj(o) = *self.top() {
                            self.put_key(o, k, v)?;
                        }
                    }
                    Op::NameElem => {
                        save!();
                        let k = self.peek(1).clone();
                        let k = self.to_key(&k)?;
                        if let Value::Obj(f) = *self.top() {
                            self.unlazy(f);
                            let name = PropKey::atom(names::NAME);
                            // A class may have a static member with that name.
                            if self.obj(f).props.get(name).is_none_or(|p| matches!(&p.v, Value::Str(s) if s.is_empty())) {
                                let t = self.key_name(k);
                                self.heap.get_mut(f).props.set(name, Value::Str(t), CONF);
                            }
                        }
                    }
                    Op::DefMethod(flags) => {
                        save!();
                        let f = self.pop();
                        let k = self.pop();
                        let k = self.to_key(&k)?;
                        if let (Value::Obj(o), Value::Obj(f)) = (self.top().clone(), f) {
                            self.def_method(o, k, f, flags)?;
                        }
                    }
                    Op::SetProto => {
                        let v = self.pop();
                        if let Value::Obj(o) = *self.top() {
                            match v {
                                Value::Obj(p) => self.heap.get_mut(o).proto = Some(p),
                                Value::Null => self.heap.get_mut(o).proto = None,
                                _ => {}
                            }
                        }
                    }
                    Op::CopyProps => {
                        save!();
                        let v = self.pop();
                        if let Value::Obj(o) = *self.top() {
                            self.copy_props(&v, o, &[])?;
                        }
                    }
                    Op::ObjRest(n) => {
                        save!();
                        let at = self.stack.len() - n as usize;
                        let mut skip = Vec::new();
                        for v in self.stack.split_off(at) {
                            skip.push(self.to_key(&v)?);
                        }
                        let from = self.pop();
                        let o = self.new_object()?;
                        self.copy_props(&from, o, &skip)?;
                        self.stack.push(Value::Obj(o));
                    }
                    Op::Regex(_) => {
                        save!();
                        let flags = self.pop();
                        let src = self.pop();
                        let (Value::Str(s), Value::Str(f)) = (src, flags) else { continue };
                        let v = self.new_regexp(&s, &f, self.protos.regexp)?;
                        self.stack.push(v);
                    }
                    Op::TemplateObj(i) => {
                        let v = self.template(&proto, i)?;
                        self.stack.push(v);
                    }
                    Op::NewPrivate(n) => {
                        let t = self.atoms.list[n as usize].text.clone();
                        let s = self.atoms.symbol(&t, AtomKind::Private, false);
                        self.stack.push(Value::Sym(s));
                    }
                    Op::Class(i) => {
                        save!();
                        let parent = self.pop();
                        self.make_class(parent, &proto.protos[i as usize], &cells, base)?;
                    }
                    Op::SetHome(k) => {
                        if let (Value::Obj(f), Value::Obj(h)) = (self.top().clone(), self.peek(k as usize).clone())
                            && let Kind::Func(c) = &mut self.heap.get_mut(f).kind
                        {
                            c.home = h;
                        }
                    }
                    Op::SetFields => {
                        let f = self.pop();
                        if let (Value::Obj(f), Value::Obj(p), Value::Obj(c)) = (f, self.top().clone(), self.peek(1).clone()) {
                            if let Kind::Func(x) = &mut self.heap.get_mut(f).kind {
                                x.home = p;
                            }
                            if let Kind::Func(x) = &mut self.heap.get_mut(c).kind {
                                x.fields = f;
                            }
                        }
                    }
                    Op::StaticInit => {
                        save!();
                        let f = self.pop();
                        let c = self.top().clone();
                        if let (Value::Obj(o), Value::Obj(h)) = (&f, &c)
                            && let Kind::Func(x) = &mut self.heap.get_mut(*o).kind
                        {
                            x.home = *h;
                        }
                        self.call(&f, c, Vec::new())?;
                    }
                    Op::InitFields => {
                        let f = self.pop();
                        let this = self.pop();
                        if let Value::Obj(f) = f
                            && let Kind::Func(c) = &self.heap.get(f).kind
                            && c.fields != NONE
                        {
                            let f = Value::Obj(c.fields);
                            save!();
                            self.call(&f, this, Vec::new())?;
                        }
                    }
                    Op::GetLocProp(i, k) => {
                        let k = PropKey::from_raw(k);
                        save!();
                        if let Value::Obj(o) = self.stack[base + i as usize]
                            && let Ok(found) = self.find(o, k)
                            && !matches!(found, Some(Value::Accessor(..)))
                        {
                            self.stack.push(found.unwrap_or(Value::Undefined));
                            continue;
                        }
                        let v = self.stack[base + i as usize].clone();
                        entered!(self.read(v, k));
                    }
                    Op::GetProp(k) => {
                        save!();
                        let v = self.pop();
                        entered!(self.read(v, PropKey::from_raw(k)));
                    }
                    Op::GetPropKeep(k) => {
                        save!();
                        let v = self.top().clone();
                        entered!(self.read(v, PropKey::from_raw(k)));
                    }
                    Op::SetProp(k) | Op::PutProp(k) => {
                        save!();
                        let v = self.pop();
                        let o = self.pop();
                        if matches!(op, Op::SetProp(_)) {
                            self.stack.push(v.clone());
                        }
                        self.set_key(&o, PropKey::from_raw(k), v, proto.strict)?;
                    }
                    Op::GetElem | Op::GetElemKeep => {
                        let n = self.stack.len();
                        // The usual case: an element that is there.
                        if let (Value::Obj(o), Value::Num(i)) = (&self.stack[n - 2], &self.stack[n - 1])
                            && let Kind::Array(a) = &self.heap.get(*o).kind
                            && *i as usize as f64 == *i
                            && let Some(v) = a.get(*i as usize)
                            && !matches!(v, Value::Empty)
                        {
                            let v = v.clone();
                            if op == Op::GetElem {
                                self.stack.truncate(n - 2);
                            }
                            self.stack.push(v);
                            continue;
                        }
                        save!();
                        let (o, k) = (self.stack[n - 2].clone(), self.stack[n - 1].clone());
                        if op == Op::GetElem {
                            self.stack.truncate(n - 2);
                        }
                        if o.is_nullish() {
                            let k = self.display_short(&k);
                            let w = if matches!(o, Value::Null) { "null" } else { "undefined" };
                            return Err(self.type_error(&format!("cannot read properties of {w} (reading '{k}')")));
                        }
                        let k = self.to_key(&k)?;
                        entered!(self.read(o, k));
                    }
                    Op::SetElem | Op::PutElem => {
                        save!();
                        let v = self.pop();
                        let k = self.pop();
                        let o = self.pop();
                        if op == Op::SetElem {
                            self.stack.push(v.clone());
                        }
                        if let (Value::Obj(id), Value::Num(i)) = (&o, &k)
                            && *i as usize as f64 == *i
                        {
                            let x = self.heap.get_mut(*id);
                            if let Kind::Array(a) = &mut x.kind
                                && x.locked == 0
                                && let Some(slot) = a.get_mut(*i as usize)
                                && !matches!(slot, Value::Empty)
                            {
                                *slot = v;
                                continue;
                            }
                        }
                        if o.is_nullish() {
                            let k = self.display_short(&k);
                            let w = if matches!(o, Value::Null) { "null" } else { "undefined" };
                            return Err(self.type_error(&format!("cannot set properties of {w} (setting '{k}')")));
                        }
                        let k = self.to_key(&k)?;
                        self.set_key(&o, k, v, proto.strict)?;
                    }
                    Op::DelProp(_, strict) | Op::DelElem(strict) => {
                        save!();
                        let k = match op {
                            Op::DelProp(k, _) => PropKey::from_raw(k),
                            _ => {
                                let k = self.pop();
                                self.to_key(&k)?
                            }
                        };
                        let o = self.pop();
                        let o = self.to_object(&o)?;
                        let ok = self.delete_key(o, k)?;
                        if !ok && strict {
                            let k = self.key_text(k);
                            return Err(self.type_error(&format!("cannot delete property '{k}'")));
                        }
                        self.stack.push(Value::Bool(ok));
                    }
                    Op::GetMethod(k) => {
                        save!();
                        let o = self.pop();
                        let f = self.get_key(&o, PropKey::from_raw(k))?;
                        self.stack.push(f);
                        self.stack.push(o);
                    }
                    Op::GetMethodElem => {
                        save!();
                        let k = self.pop();
                        let o = self.pop();
                        let k = self.to_key(&k)?;
                        let f = self.get_key(&o, k)?;
                        self.stack.push(f);
                        self.stack.push(o);
                    }
                    Op::GetSuper | Op::SetSuper => {
                        save!();
                        let v = if op == Op::SetSuper { Some(self.pop()) } else { None };
                        let k = self.pop();
                        let home = self.pop();
                        let this = self.pop();
                        let k = self.to_key(&k)?;
                        let up = match home {
                            Value::Obj(h) => self.get_proto(h)?,
                            _ => None,
                        };
                        let r = match (v, up) {
                            (Some(v), Some(p)) => {
                                self.set_obj(p, k, v.clone(), &this)?;
                                v
                            }
                            (None, Some(p)) => self.get_obj(p, k, &this)?,
                            (v, None) => v.unwrap_or(Value::Undefined),
                        };
                        self.stack.push(r);
                    }
                    Op::GetPriv => {
                        save!();
                        let s = self.pop();
                        let o = self.pop();
                        let p = self.private_slot(&o, &s, "read")?;
                        let v = match p.v {
                            Value::Accessor(NONE, _) => return Err(self.type_error("private accessor has no getter")),
                            Value::Accessor(g, _) => self.call(&Value::Obj(g), o, Vec::new())?,
                            v => v,
                        };
                        self.stack.push(v);
                    }
                    Op::SetPriv => {
                        save!();
                        let v = self.pop();
                        let s = self.pop();
                        let o = self.pop();
                        let p = self.private_slot(&o, &s, "write")?;
                        match p.v {
                            Value::Accessor(_, NONE) => return Err(self.type_error("private accessor has no setter")),
                            Value::Accessor(_, f) => {
                                self.call(&Value::Obj(f), o, alloc::vec![v.clone()])?;
                            }
                            _ if p.flags & WRITE == 0 => return Err(self.type_error("private method is not writable")),
                            _ => {
                                if let Value::Obj(o) = o {
                                    self.heap.get_mut(o).props.set(p.key, v.clone(), WRITE);
                                }
                            }
                        }
                        self.stack.push(v);
                    }
                    Op::DefPriv(flags) => {
                        save!();
                        let v = self.pop();
                        let s = self.pop();
                        if let (Value::Sym(s), Value::Obj(o)) = (s, self.top().clone()) {
                            let k = PropKey::sym(s);
                            let old = self.heap.get(o).props.get(k).cloned();
                            let v = match (flags & 3, &old, v.as_obj().unwrap_or(NONE)) {
                                (0, None, _) => v,
                                (1, None, f) => Value::Accessor(f, NONE),
                                (2, None, f) => Value::Accessor(NONE, f),
                                (1, Some(Prop { v: Value::Accessor(NONE, s), .. }), f) => Value::Accessor(f, *s),
                                (2, Some(Prop { v: Value::Accessor(g, NONE), .. }), f) => Value::Accessor(*g, f),
                                _ => return Err(self.type_error("cannot initialize a private member twice on the same object")),
                            };
                            self.heap.get_mut(o).props.set(k, v, if flags & 8 != 0 { 0 } else { WRITE });
                        }
                    }
                    Op::HasPriv => {
                        save!();
                        let s = self.pop();
                        let o = self.pop();
                        let (Value::Obj(o), Value::Sym(s)) = (o, s) else { return Err(self.type_error("right-hand side of 'in' is not an object")) };
                        let has = self.heap.get(o).props.get(PropKey::sym(s)).is_some();
                        self.stack.push(Value::Bool(has));
                    }
                    Op::ToKey => {
                        if !matches!(self.top(), Value::Str(_) | Value::Num(_) | Value::Sym(_)) {
                            save!();
                            let v = self.pop();
                            let k = self.to_key(&v)?;
                            let v = self.key_value(k);
                            self.stack.push(v);
                        }
                    }
                    Op::CheckObj => {
                        if self.top().is_nullish() {
                            save!();
                            let v = self.display_short(&self.top().clone());
                            return Err(self.type_error(&format!("cannot destructure '{v}' as it is {v}")));
                        }
                    }
                    Op::Bin(op) => {
                        let n = self.stack.len();
                        if let (Value::Num(a), Value::Num(b)) = (&self.stack[n - 2], &self.stack[n - 1]) {
                            let v = num_op(op, *a, *b);
                            if let Some(v) = v {
                                self.stack.truncate(n - 1);
                                self.stack[n - 2] = v;
                                continue;
                            }
                        }
                        save!();
                        let b = self.pop();
                        let a = self.pop();
                        let v = self.binary(op, a, b)?;
                        self.stack.push(v);
                    }
                    Op::CmpJump(op, t) => {
                        let b = self.pop();
                        let a = self.pop();
                        let yes = match (&a, &b) {
                            (Value::Num(a), Value::Num(b)) => match op {
                                BinOp::Lt => a < b,
                                BinOp::Le => a <= b,
                                BinOp::Gt => a > b,
                                BinOp::Ge => a >= b,
                                BinOp::SEq => a == b,
                                _ => a != b,
                            },
                            _ => {
                                save!();
                                self.binary(op, a, b)?.truthy()
                            }
                        };
                        if !yes {
                            pc = t as usize;
                        }
                    }
                    Op::AddInt(k) => {
                        let n = self.stack.len();
                        if let Value::Num(a) = &mut self.stack[n - 1] {
                            *a += k as f64;
                            continue;
                        }
                        save!();
                        // The joined form also stands for a subtraction.
                        let a = self.pop();
                        let v = if matches!(a, Value::BigInt(_)) || k >= 0 {
                            self.binary(BinOp::Add, a, Value::Num(k as f64))?
                        } else {
                            self.binary(BinOp::Sub, a, Value::Num(-(k as f64)))?
                        };
                        self.stack.push(v);
                    }
                    Op::Neg | Op::Plus | Op::BitNot | Op::ToNumeric | Op::Inc | Op::Dec => {
                        let n = self.stack.len();
                        if let Value::Num(a) = &mut self.stack[n - 1] {
                            match op {
                                Op::Neg => *a = -*a,
                                Op::BitNot => *a = !to_int32(*a) as f64,
                                Op::Inc => *a += 1.0,
                                Op::Dec => *a -= 1.0,
                                _ => {}
                            }
                            continue;
                        }
                        save!();
                        let v = self.pop();
                        let v = if op == Op::Plus { Value::Num(self.to_number(&v)?) } else { self.to_numeric(&v)? };
                        let v = match (op, v) {
                            (Op::Neg, Value::Num(a)) => Value::Num(-a),
                            (Op::BitNot, Value::Num(a)) => Value::Num(!to_int32(a) as f64),
                            (Op::Inc, Value::Num(a)) => Value::Num(a + 1.0),
                            (Op::Dec, Value::Num(a)) => Value::Num(a - 1.0),
                            (Op::Neg, Value::BigInt(a)) => Value::BigInt(Rc::new(a.negate())),
                            (Op::BitNot, v @ Value::BigInt(_)) => {
                                let one = Value::BigInt(Rc::new(crate::bigint::BigInt::from_i64(-1)));
                                self.binary(BinOp::BitXor, v, one)?
                            }
                            (Op::Inc | Op::Dec, v @ Value::BigInt(_)) => {
                                let one = Value::BigInt(Rc::new(crate::bigint::BigInt::from_i64(1)));
                                self.binary(if op == Op::Inc { BinOp::Add } else { BinOp::Sub }, v, one)?
                            }
                            (_, v) => v,
                        };
                        self.stack.push(v);
                    }
                    Op::Not => {
                        let b = self.pop().truthy();
                        self.stack.push(Value::Bool(!b));
                    }
                    Op::Typeof => {
                        let v = self.pop();
                        let t = self.type_of(&v);
                        self.stack.push(t);
                    }
                    Op::Concat(n) => {
                        save!();
                        let at = self.stack.len() - n as usize;
                        let mut out = StrBuf::default();
                        for i in 0..n as usize {
                            let v = self.stack[at + i].clone();
                            let s = self.to_string(&v)?;
                            out.push(&s);
                            if out.len() > MAX_STRING {
                                return Err(self.range_error("invalid string length"));
                            }
                        }
                        self.stack.truncate(at);
                        self.stack.push(Value::Str(out.finish()));
                    }
                    Op::Jump(t) => pc = t as usize,
                    Op::Loop(t) => {
                        self.steps += (pc - t as usize) as u64;
                        pc = t as usize;
                        save!();
                        self.safepoint()?;
                    }
                    Op::IfFalse(t) => {
                        if !self.pop().truthy() {
                            pc = t as usize;
                        }
                    }
                    Op::IfTrue(t) => {
                        if self.pop().truthy() {
                            pc = t as usize;
                        }
                    }
                    Op::IfFalseKeep(_) | Op::IfTrueKeep(_) | Op::IfNotNullKeep(_) | Op::IfDefinedKeep(_) => {
                        let v = self.top();
                        let (stay, t) = match op {
                            Op::IfFalseKeep(t) => (!v.truthy(), t),
                            Op::IfTrueKeep(t) => (v.truthy(), t),
                            Op::IfNotNullKeep(t) => (!v.is_nullish(), t),
                            Op::IfDefinedKeep(t) => (!matches!(v, Value::Undefined), t),
                            _ => (false, 0),
                        };
                        if stay {
                            pc = t as usize;
                        } else {
                            self.stack.pop();
                        }
                    }
                    Op::IfNullish(t) => {
                        if self.top().is_nullish() {
                            self.stack.pop();
                            pc = t as usize;
                        }
                    }
                    Op::IfNullishCall(t) => {
                        if self.peek(1).is_nullish() {
                            self.stack.pop();
                            self.stack.pop();
                            pc = t as usize;
                        }
                    }
                    Op::Call(n) => {
                        save!();
                        self.safepoint()?;
                        entered!(self.enter(n as usize, None));
                    }
                    Op::CallSpread => {
                        save!();
                        self.safepoint()?;
                        let n = self.unpack_args();
                        entered!(self.enter(n, None));
                    }
                    Op::New(_) | Op::NewSpread => {
                        save!();
                        self.safepoint()?;
                        let n = if let Op::New(n) = op {
                            let at = self.stack.len() - n as usize;
                            self.stack.insert(at, Value::Undefined);
                            n as usize
                        } else {
                            let list = self.pop();
                            self.stack.push(Value::Undefined);
                            self.stack.push(list);
                            self.unpack_args()
                        };
                        let f = self.peek(n + 1).clone();
                        if !self.is_ctor(&f) {
                            return Err(self.type_error("not a constructor"));
                        }
                        entered!(self.enter(n, Some(f)));
                    }
                    Op::SuperCtor => {
                        let f = self.pop();
                        let p = match f {
                            Value::Obj(f) => self.get_proto(f)?.map_or(Value::Null, Value::Obj),
                            _ => Value::Null,
                        };
                        self.stack.push(p);
                    }
                    Op::SuperCall(_) | Op::SuperSpread => {
                        save!();
                        self.safepoint()?;
                        let n = if let Op::SuperCall(n) = op { n as usize } else { self.unpack_args() };
                        let nt = self.peek(n).clone();
                        let f = self.peek(n + 1).clone();
                        if !self.is_ctor(&f) {
                            return Err(self.type_error("super constructor is not a constructor"));
                        }
                        entered!(self.enter(n, Some(nt)));
                    }
                    Op::Return => {
                        let v = self.pop();
                        save!();
                        self.finish(v)?;
                        continue 'frame;
                    }
                    Op::ReturnUndef => {
                        save!();
                        self.finish(Value::Undefined)?;
                        continue 'frame;
                    }
                    Op::ReturnDerived => {
                        save!();
                        let this = match self.pop() {
                            Value::Cell(c) => c.borrow().clone(),
                            v => v,
                        };
                        let v = match self.pop() {
                            v @ Value::Obj(_) => v,
                            Value::Undefined => this,
                            _ => return Err(self.type_error("derived constructors may only return object or undefined")),
                        };
                        if matches!(v, Value::Empty) {
                            return Err(self.reference_error("must call super constructor before returning from derived constructor"));
                        }
                        self.finish(v)?;
                        continue 'frame;
                    }
                    Op::PushTry(t) => {
                        let sp = (self.stack.len() - base) as u32;
                        self.frame().tries.push((t, sp));
                    }
                    Op::PopTry => {
                        self.frame().tries.pop();
                    }
                    Op::Throw => {
                        save!();
                        return Err(Ctl::Throw(self.pop()));
                    }
                    Op::GetIter | Op::GetIterSlow => {
                        save!();
                        let v = self.pop();
                        let (it, st) = self.get_iter(&v, op == Op::GetIter)?;
                        self.stack.push(it);
                        self.stack.push(st);
                    }
                    Op::GetAsyncIter => {
                        save!();
                        let v = self.pop();
                        let f = self.get_method(&v, PropKey::sym(sym::ASYNC_ITERATOR))?;
                        let it = match f {
                            Some(f) => self.call(&f, v, Vec::new())?,
                            None => {
                                let (it, _) = self.get_iter(&v, false)?;
                                let f = self.lib[LIB_ASYNC_FROM_SYNC].clone();
                                self.call(&f, Value::Undefined, alloc::vec![it])?
                            }
                        };
                        if !matches!(it, Value::Obj(_)) {
                            return Err(self.type_error("iterator is not an object"));
                        }
                        let next = self.get_atom(&it, names::NEXT)?;
                        self.stack.push(it);
                        self.stack.push(next);
                    }
                    Op::ForOf(t) => {
                        save!();
                        if let Value::Obj(next) = *self.top() {
                            let it = self.peek(1).clone();
                            if matches!(&self.lib[LIB_GEN_NEXT], Value::Obj(g) if *g == next) {
                                entered!(self.gen_resume(&it, Resume::Next, Value::Undefined));
                            } else {
                                self.stack.push(Value::Obj(next));
                                self.stack.push(it);
                                entered!(self.enter(0, None));
                            }
                            continue;
                        }
                        let it = self.peek(1).clone();
                        let mut st = self.pop();
                        let v = self.iter_step(&it, &mut st)?;
                        self.stack.push(st);
                        match v {
                            Some(v) => {
                                self.stack.push(v);
                                // The element is unpacked already.
                                pc += 1;
                            }
                            None => pc = t as usize,
                        }
                    }
                    Op::IterCallNext => {
                        save!();
                        let (it, next) = (self.peek(1).clone(), self.top().clone());
                        self.stack.push(next);
                        self.stack.push(it);
                        entered!(self.enter(0, None));
                    }
                    Op::IterUnpack(t) => {
                        save!();
                        let r = self.pop();
                        if !matches!(r, Value::Obj(_)) {
                            return Err(self.type_error("iterator result is not an object"));
                        }
                        if self.get_atom(&r, names::DONE)?.truthy() {
                            pc = t as usize;
                        } else {
                            let v = self.get_atom(&r, names::VALUE)?;
                            self.stack.push(v);
                        }
                    }
                    Op::IterClose => {
                        save!();
                        let st = self.pop();
                        let it = self.pop();
                        self.iter_close(&it, &st)?;
                    }
                    Op::AsyncClose => {
                        save!();
                        self.stack.pop();
                        let it = self.pop();
                        let v = match self.get_method(&it, PropKey::atom(names::RETURN))? {
                            Some(f) => self.call(&f, it, Vec::new())?,
                            None => Value::Undefined,
                        };
                        self.stack.push(v);
                    }
                    Op::IterStep => {
                        save!();
                        let it = self.peek(1).clone();
                        let mut st = self.pop();
                        let v = self.iter_step(&it, &mut st)?;
                        self.stack.push(st);
                        self.stack.push(v.unwrap_or(Value::Undefined));
                    }
                    Op::IterRest => {
                        save!();
                        let it = self.peek(1).clone();
                        let mut st = self.pop();
                        let mut out = Vec::new();
                        while let Some(v) = self.iter_step(&it, &mut st)? {
                            self.steps += 1;
                            self.check_steps()?;
                            out.push(v);
                            if out.len() > MAX_ARRAY {
                                return Err(self.range_error("invalid array length"));
                            }
                        }
                        self.stack.push(st);
                        let v = self.new_array(out)?;
                        self.stack.push(v);
                    }
                    Op::ForInStart => {
                        save!();
                        let v = self.pop();
                        let keys = self.for_in_keys(&v)?;
                        let keys = self.new_array(keys)?;
                        self.stack.push(keys);
                        self.stack.push(Value::Num(1.0));
                    }
                    Op::ForIn(t) => {
                        save!();
                        let mut i = if let Value::Num(i) = self.pop() { i as usize } else { 0 };
                        let Value::Obj(keys) = *self.top() else { continue };
                        let mut found = None;
                        while let Kind::Array(a) = &self.heap.get(keys).kind
                            && let (Some(Value::Obj(o)), Some(k)) = (a.first(), a.get(i))
                        {
                            let (o, k) = (*o, k.clone());
                            i += 1;
                            let key = self.to_key(&k)?;
                            // Deleted meanwhile: not visited.
                            if self.has(o, key)? {
                                found = Some(k);
                                break;
                            }
                        }
                        self.stack.push(Value::Num(i as f64));
                        match found {
                            Some(k) => self.stack.push(k),
                            None => pc = t as usize,
                        }
                    }
                    Op::InitialYield => {
                        save!();
                        let f = self.stack[base - 2].clone();
                        let (kind, default) =
                            if proto.is_async { (CoroKind::AsyncGenerator, self.protos.async_generator) } else { (CoroKind::Generator, self.protos.generator) };
                        let p = self.proto_from(&f, default)?;
                        let id = self.alloc(Kind::Coro(Box::new(new_coro(kind, CoroState::Start, Value::Undefined))), Some(p))?;
                        self.frame().coro = id;
                        self.suspend(CoroState::Start);
                        self.stack.push(Value::Obj(id));
                        continue 'frame;
                    }
                    Op::Yield(_) => {
                        save!();
                        let v = self.pop();
                        let Some((id, _)) = self.suspend(CoroState::Suspended) else { return Ok(()) };
                        let v = if proto.is_async {
                            self.agen_answer(id, Ok((v, false)))?;
                            Value::Undefined
                        } else {
                            self.iter_result(v, false)?
                        };
                        self.stack.push(v);
                        continue 'frame;
                    }
                    Op::YieldStar(t) => {
                        save!();
                        let how = self.pop();
                        let v = self.pop();
                        let (it, next) = (self.peek(1).clone(), self.top().clone());
                        let mut returning = false;
                        let r = match how {
                            Value::Num(2.0) => {
                                returning = true;
                                match self.get_method(&it, PropKey::atom(names::RETURN))? {
                                    Some(f) => self.call(&f, it, alloc::vec![v])?,
                                    None => {
                                        self.stack.pop();
                                        self.stack.pop();
                                        self.stack.push(v);
                                        continue;
                                    }
                                }
                            }
                            Value::Num(1.0) => match self.get_method(&it, PropKey::atom(names::THROW))? {
                                Some(f) => self.call(&f, it, alloc::vec![v])?,
                                None => {
                                    self.iter_close(&it, &next)?;
                                    return Err(self.type_error("the iterator does not provide a throw method"));
                                }
                            },
                            _ => self.call(&next, it, alloc::vec![v])?,
                        };
                        if !matches!(r, Value::Obj(_)) {
                            return Err(self.type_error("iterator result is not an object"));
                        }
                        if self.get_atom(&r, names::DONE)?.truthy() {
                            let v = self.get_atom(&r, names::VALUE)?;
                            self.stack.pop();
                            self.stack.pop();
                            self.stack.push(v);
                            if !returning {
                                pc = t as usize;
                            }
                            continue;
                        }
                        pc -= 1;
                        save!();
                        self.suspend(CoroState::Suspended);
                        self.stack.push(r);
                        continue 'frame;
                    }
                    Op::Await => {
                        save!();
                        let v = self.pop();
                        let p = self.promise_resolve(&v)?;
                        let Some((id, resumed)) = self.suspend(CoroState::Running) else { return Ok(()) };
                        self.react(p, Reaction::Await(id));
                        let promise = self.coro(id).map_or(Value::Undefined, |c| c.promise.clone());
                        self.stack.push(if resumed { Value::Undefined } else { promise });
                        continue 'frame;
                    }
                    Op::ImportCall => {
                        save!();
                        let v = self.pop();
                        let base = proto.source.as_ref().map_or(JsStr::from(""), |s| s.url.clone());
                        let v = self.import_call(&v, &base)?;
                        self.stack.push(v);
                    }
                    Op::ImportMeta => {
                        let url = proto.source.as_ref().map_or(JsStr::from(""), |s| s.url.clone());
                        let o = self.new_object()?;
                        self.put_key(o, PropKey::atom(names::URL), Value::Str(url))?;
                        self.stack.push(Value::Obj(o));
                    }
                    Op::Intrinsic(i, n) => {
                        save!();
                        let at = self.stack.len() - n as usize;
                        let mut a = self.stack.split_off(at);
                        if i == 0 {
                            let v = arg(&mut a, 2);
                            let how = match a.get(1) {
                                Some(Value::Num(1.0)) => Resume::Throw,
                                Some(Value::Num(2.0)) => Resume::Return,
                                _ => Resume::Next,
                            };
                            entered!(self.gen_resume(&a[0], how, v));
                            continue;
                        }
                        let v = self.intrinsic(i, a)?;
                        self.stack.push(v);
                    }
                }
            }
        }
    }

    /// Read a property; a getter written in JavaScript is entered as a call.
    fn read(&mut self, base: Value, k: PropKey) -> R {
        if let Value::Obj(o) = base
            && let Ok(v) = self.find(o, k)
        {
            match v {
                Some(Value::Accessor(g, _)) if g != NONE => {
                    self.stack.push(Value::Obj(g));
                    self.stack.push(base);
                    return self.enter(0, None);
                }
                Some(Value::Accessor(..)) | None => self.stack.push(Value::Undefined),
                Some(v) => self.stack.push(v),
            }
            return Ok(());
        }
        let v = self.get_key(&base, k)?;
        self.stack.push(v);
        Ok(())
    }

    /// Replace the array on the stack by its elements.
    fn unpack_args(&mut self) -> usize {
        let n = self.stack.len();
        if let Value::Obj(o) = self.pop()
            && let Kind::Array(a) = &self.heap.get(o).kind
        {
            self.stack.extend(a.iter().map(|v| v.clone().unhole()));
        }
        self.stack.len() + 1 - n
    }
    fn append(&mut self, list: Vec<Value>) -> R {
        if let Value::Obj(o) = *self.top() {
            let n = list.len();
            if let Kind::Array(a) = &mut self.heap.get_mut(o).kind {
                a.extend(list);
                if a.len() > MAX_ARRAY {
                    return Err(self.range_error("invalid array length"));
                }
            }
            if n > 256 {
                self.charge(n * 16)?;
            }
        }
        Ok(())
    }

    fn closure(&mut self, p: &Rc<Proto>, cells: &Rc<[CellRef]>, base: usize) -> R<ObjId> {
        let cells: Rc<[CellRef]> = p
            .ups
            .iter()
            .map(|u| match u {
                Up::Outer(i) => cells[*i as usize].clone(),
                Up::Local(i) => self.cell(base + *i as usize).cloned().unwrap_or_default_cell(),
            })
            .collect();
        let parent = match (p.is_async, p.gener) {
            (true, false) => self.protos.async_function,
            (false, true) => self.protos.generator_function,
            (true, true) => self.protos.async_generator_function,
            _ => self.protos.function,
        };
        let id = self.alloc(Kind::Func(Box::new(Closure { proto: p.clone(), cells, home: NONE, fields: NONE })), Some(parent))?;
        self.heap.get_mut(id).lazy = true;
        Ok(id)
    }
    /// A closure over the given cells (for scripts and modules).
    pub fn root_closure(&mut self, p: &Rc<Proto>, cells: Rc<[CellRef]>) -> R<ObjId> {
        let f = self.protos.function;
        self.alloc(Kind::Func(Box::new(Closure { proto: p.clone(), cells, home: NONE, fields: NONE })), Some(f))
    }

    fn make_class(&mut self, parent: Value, p: &Rc<Proto>, cells: &Rc<[CellRef]>, base: usize) -> R {
        let (up, fup) = match &parent {
            Value::Empty => (Some(self.protos.object), self.protos.function),
            Value::Null => (None, self.protos.function),
            v if self.is_ctor(v) => match self.get_atom(v, names::PROTOTYPE)? {
                Value::Obj(o) => (Some(o), v.as_obj().unwrap_or(NONE)),
                Value::Null => (None, v.as_obj().unwrap_or(NONE)),
                _ => return Err(self.type_error("class extends value does not have a valid prototype property")),
            },
            v => {
                let v = self.display_short(v);
                return Err(self.type_error(&format!("class extends value {v} is not a constructor or null")));
            }
        };
        let c = self.closure(p, cells, base)?;
        let proto = self.alloc(Kind::Ordinary, up)?;
        self.unlazy(c);
        let o = self.heap.get_mut(c);
        o.proto = Some(fup);
        o.props.set(PropKey::atom(names::PROTOTYPE), Value::Obj(proto), 0);
        if let Kind::Func(f) = &mut o.kind {
            f.home = proto;
        }
        self.heap.get_mut(proto).props.push(PropKey::atom(names::CONSTRUCTOR), Value::Obj(c), HIDDEN);
        self.stack.push(Value::Obj(c));
        self.stack.push(Value::Obj(proto));
        Ok(())
    }

    /// The name that a key gives to a function.
    fn key_name(&mut self, k: PropKey) -> JsStr {
        match self.key_value(k) {
            Value::Str(s) => s,
            _ => JsStr::from_string(format!("[{}]", self.atoms.list[k.atom_id() as usize].text)),
        }
    }

    fn def_method(&mut self, o: ObjId, k: PropKey, f: ObjId, flags: u8) -> R {
        // The name of a computed key is only known now.
        let mut name = None;
        if let Kind::Func(c) = &mut self.heap.get_mut(f).kind {
            c.home = o;
            name = Some(c.proto.name);
        }
        if name == Some(None) || flags & 3 != 0 {
            let t = self.key_name(k);
            let t = match flags & 3 {
                1 => JsStr::from_string(format!("get {t}")),
                2 => JsStr::from_string(format!("set {t}")),
                _ => t,
            };
            self.unlazy(f);
            self.heap.get_mut(f).props.set(PropKey::atom(names::NAME), Value::Str(t), CONF);
        }
        let v = Some(Value::Obj(f));
        let e = Some(flags & 4 != 0);
        let d = match flags & 3 {
            1 => Desc { get: v, enumerable: e, configurable: Some(true), ..Desc::default() },
            2 => Desc { set: v, enumerable: e, configurable: Some(true), ..Desc::default() },
            _ => Desc { value: v, writable: Some(true), enumerable: e, configurable: Some(true), ..Desc::default() },
        };
        if !self.define_own(o, k, d)? {
            return Err(self.type_error("cannot redefine property"));
        }
        Ok(())
    }

    fn private_slot(&mut self, o: &Value, s: &Value, verb: &str) -> R<Prop> {
        if let (Value::Obj(o), Value::Sym(s)) = (o, s)
            && let Some(p) = self.heap.get(*o).props.get(PropKey::sym(*s))
        {
            return Ok(p.clone());
        }
        let n = match s {
            Value::Sym(s) => self.atoms.list[*s as usize].text.clone(),
            _ => JsStr::from("#"),
        };
        Err(self.type_error(&format!("cannot {verb} private member {n} of an object whose class did not declare it")))
    }

    /// Copy enumerable own properties (spread, rest, `Object.assign` order).
    pub fn copy_props(&mut self, from: &Value, to: ObjId, skip: &[PropKey]) -> R {
        if from.is_nullish() {
            return Ok(());
        }
        let src = self.to_object(from)?;
        for k in self.keys(src)? {
            if skip.contains(&k) {
                continue;
            }
            if let Some(p) = self.get_own(src, k)?
                && p.flags & ENUM != 0
            {
                let v = if matches!(p.v, Value::Accessor(..)) || matches!(self.heap.get(src).kind, Kind::Proxy(..)) {
                    self.get_key(&Value::Obj(src), k)?
                } else {
                    p.v
                };
                self.put_key(to, k, v)?;
            }
        }
        Ok(())
    }

    /// The object, then the names a `for ... in` visits.
    fn for_in_keys(&mut self, v: &Value) -> R<Vec<Value>> {
        if v.is_nullish() {
            return Ok(Vec::new());
        }
        let o = self.to_object(v)?;
        let mut out = alloc::vec![Value::Obj(o)];
        let mut seen: alloc::collections::BTreeSet<PropKey> = Default::default();
        let mut at = Some(o);
        while let Some(o) = at {
            for k in self.keys(o)? {
                if k.is_sym() || !seen.insert(k) {
                    continue;
                }
                if self.get_own(o, k)?.is_some_and(|p| p.flags & ENUM != 0) {
                    let k = self.key_value(k);
                    out.push(k);
                }
            }
            at = self.get_proto(o)?;
        }
        Ok(out)
    }

    fn make_arguments(&mut self, args: Vec<Value>, base: usize, strict: bool) -> Res {
        let o = self.alloc(Kind::Arguments, Some(self.protos.object))?;
        let callee = self.stack[base - 2].clone();
        let values = self.lib[LIB_VALUES].clone();
        let p = &mut self.heap.get_mut(o).props;
        let n = args.len();
        for (i, v) in args.into_iter().enumerate() {
            if let Some(k) = PropKey::index(i) {
                p.push(k, v, PLAIN);
            }
        }
        p.push(PropKey::atom(names::LENGTH), Value::Num(n as f64), HIDDEN);
        p.push(PropKey::sym(sym::ITERATOR), values, HIDDEN);
        if !strict {
            p.push(PropKey::atom(names::CALLEE), callee, HIDDEN);
        }
        Ok(Value::Obj(o))
    }

    fn template(&mut self, p: &Rc<Proto>, i: u32) -> Res {
        if let Some(t) = self.templates.iter().find(|t| Rc::ptr_eq(&t.0, p) && t.1 == i) {
            return Ok(Value::Obj(t.2));
        }
        let (cooked, raw) = &p.templates[i as usize];
        let raw = self.new_array(raw.iter().map(|s| Value::Str(s.clone())).collect())?;
        let v = self.new_array(cooked.iter().map(|s| s.clone().map_or(Value::Undefined, Value::Str)).collect())?;
        if let (Value::Obj(v), Value::Obj(r)) = (&v, &raw) {
            self.lock(*r, true)?;
            self.heap.get_mut(*v).props.push(PropKey::atom(names::RAW), raw, 0);
            self.lock(*v, true)?;
            self.templates.push((p.clone(), i, *v));
        }
        Ok(v)
    }

    fn intrinsic(&mut self, i: u8, mut a: Vec<Value>) -> Res {
        let x = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(match INTRINSICS[i as usize] {
            "typeError" => {
                let m = self.to_string(&x)?;
                return Err(self.type_error(&m));
            }
            "rangeError" => {
                let m = self.to_string(&x)?;
                return Err(self.range_error(&m));
            }
            "isObject" => Value::Bool(matches!(x, Value::Obj(_))),
            "isCallable" => Value::Bool(self.is_callable(&x)),
            "isCtor" => Value::Bool(self.is_ctor(&x)),
            "toObject" => Value::Obj(self.to_object(&x)?),
            "toLength" => Value::Num(self.to_length(&x)? as f64),
            "toInt" => Value::Num(self.to_int(&x)?),
            "put" => {
                let k = self.to_key(&arg(&mut a, 1))?;
                let v = arg(&mut a, 2);
                if let Value::Obj(o) = x {
                    self.put_key(o, k, v)?;
                }
                x
            }
            "species" => {
                let n = arg(&mut a, 1);
                if self.is_array(&x)? {
                    let mut c = self.get_atom(&x, names::CONSTRUCTOR)?;
                    if matches!(c, Value::Obj(_)) {
                        c = self.get_sym(&c, sym::SPECIES)?;
                    }
                    if !c.is_nullish() && !matches!((&c, &self.lib[LIB_ARRAY]), (Value::Obj(a), Value::Obj(b)) if a == b) {
                        return self.construct(&c, alloc::vec![n], None);
                    }
                }
                self.new_array(Vec::new())?
            }
            _ => Value::Undefined,
        })
    }

    // ---- operators ----------------------------------------------------------------

    pub fn type_of(&self, v: &Value) -> Value {
        let i = match v {
            Value::Null => 0,
            Value::Bool(_) => 1,
            Value::Num(_) => 2,
            Value::Str(_) => 3,
            Value::Sym(_) => 4,
            Value::BigInt(_) => 5,
            Value::Obj(NOT_THERE) => 7,
            Value::Obj(_) if self.is_callable(v) => 6,
            Value::Obj(_) => 0,
            _ => 7,
        };
        self.type_names[i].clone()
    }

    pub fn loose_eq(&mut self, a: &Value, b: &Value) -> R<bool> {
        Ok(match (a, b) {
            _ if a.is_nullish() || b.is_nullish() => {
                let none = |v: &Value| v.is_nullish() || matches!(v, Value::Obj(NOT_THERE));
                none(a) && none(b)
            }
            (Value::Num(_), Value::Num(_)) | (Value::Str(_), Value::Str(_)) | (Value::Obj(_), Value::Obj(_)) => a.strict_eq(b),
            (Value::Bool(_), Value::Bool(_)) | (Value::Sym(_), Value::Sym(_)) | (Value::BigInt(_), Value::BigInt(_)) => a.strict_eq(b),
            (Value::Bool(x), _) => self.loose_eq(&Value::Num(*x as u8 as f64), b)?,
            (_, Value::Bool(y)) => self.loose_eq(a, &Value::Num(*y as u8 as f64))?,
            (Value::Obj(_), _) => {
                let p = self.to_primitive(a, "default")?;
                self.loose_eq(&p, b)?
            }
            (_, Value::Obj(_)) => {
                let p = self.to_primitive(b, "default")?;
                self.loose_eq(a, &p)?
            }
            (Value::Num(x), Value::Str(s)) | (Value::Str(s), Value::Num(x)) => *x == str_to_num(s),
            (Value::BigInt(x), Value::Num(y)) | (Value::Num(y), Value::BigInt(x)) => crate::bigint::BigInt::from_f64(*y).is_some_and(|y| y == **x),
            (Value::BigInt(x), Value::Str(s)) | (Value::Str(s), Value::BigInt(x)) => crate::bigint::BigInt::from_text(s.trim()).is_some_and(|y| y == **x),
            _ => false,
        })
    }

    /// `a < b`; none if a side is not a number.
    fn less(&mut self, a: &Value, b: &Value) -> R<Option<core::cmp::Ordering>> {
        if let (Value::Str(a), Value::Str(b)) = (a, b) {
            return Ok(Some(a.cmp(b)));
        }
        let big = |v: &Value| match v {
            Value::Str(s) => crate::bigint::BigInt::from_text(s.trim()).map(Rc::new),
            Value::BigInt(b) => Some(b.clone()),
            _ => None,
        };
        if let (Value::BigInt(_), Value::Str(_) | Value::BigInt(_)) | (Value::Str(_), Value::BigInt(_)) = (a, b) {
            return Ok(match (big(a), big(b)) {
                (Some(a), Some(b)) => Some(a.cmp(&b)),
                _ => None,
            });
        }
        let (a, b) = (self.to_numeric(a)?, self.to_numeric(b)?);
        Ok(match (&a, &b) {
            (Value::BigInt(a), Value::Num(b)) => a.to_f64().partial_cmp(b),
            (Value::Num(a), Value::BigInt(b)) => a.partial_cmp(&b.to_f64()),
            (Value::BigInt(a), Value::BigInt(b)) => Some(a.cmp(b)),
            (Value::Num(a), Value::Num(b)) => a.partial_cmp(b),
            _ => None,
        })
    }

    pub fn concat(&mut self, a: &JsStr, b: &JsStr) -> Res {
        if a.units() + b.units() > MAX_STRING {
            return Err(self.range_error("invalid string length"));
        }
        Ok(Value::Str(JsStr::concat(a, b)))
    }

    pub fn binary(&mut self, op: BinOp, a: Value, b: Value) -> Res {
        use core::cmp::Ordering::*;
        Ok(match op {
            BinOp::SEq => Value::Bool(a.strict_eq(&b)),
            BinOp::SNe => Value::Bool(!a.strict_eq(&b)),
            BinOp::Eq => Value::Bool(self.loose_eq(&a, &b)?),
            BinOp::Ne => Value::Bool(!self.loose_eq(&a, &b)?),
            BinOp::Add => {
                if let (Value::Str(a), Value::Str(b)) = (&a, &b) {
                    return self.concat(a, b);
                }
                let a = self.to_primitive(&a, "default")?;
                let b = self.to_primitive(&b, "default")?;
                if matches!(a, Value::Str(_)) || matches!(b, Value::Str(_)) {
                    let (a, b) = (self.to_string(&a)?, self.to_string(&b)?);
                    return self.concat(&a, &b);
                }
                self.arith(op, a, b)?
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let a = self.to_primitive(&a, "number")?;
                let b = self.to_primitive(&b, "number")?;
                let o = self.less(&a, &b)?;
                Value::Bool(match op {
                    BinOp::Lt => o == Some(Less),
                    BinOp::Le => matches!(o, Some(Less | Equal)),
                    BinOp::Gt => o == Some(Greater),
                    _ => matches!(o, Some(Greater | Equal)),
                })
            }
            BinOp::InstanceOf => {
                if !matches!(b, Value::Obj(_)) {
                    return Err(self.type_error("right-hand side of 'instanceof' is not callable"));
                }
                let f = self.get_method(&b, PropKey::sym(sym::HAS_INSTANCE))?;
                match f {
                    Some(f) if !matches!((&f, &self.lib[LIB_HAS_INSTANCE]), (Value::Obj(a), Value::Obj(b)) if a == b) => {
                        Value::Bool(self.call(&f, b, alloc::vec![a])?.truthy())
                    }
                    _ if !self.is_callable(&b) => return Err(self.type_error("right-hand side of 'instanceof' is not callable")),
                    _ => Value::Bool(self.has_instance(&b, &a)?),
                }
            }
            BinOp::In => {
                let Value::Obj(o) = b else { return Err(self.type_error("right-hand side of 'in' is not an object")) };
                let k = self.to_key(&a)?;
                Value::Bool(self.has(o, k)?)
            }
            _ => self.arith(op, a, b)?,
        })
    }

    /// OrdinaryHasInstance.
    pub fn has_instance(&mut self, f: &Value, v: &Value) -> R<bool> {
        let Value::Obj(id) = f else { return Ok(false) };
        if let Kind::Bound(b) = &self.heap.get(*id).kind {
            let t = b.0.clone();
            self.deep()?;
            return Ok(self.binary(BinOp::InstanceOf, v.clone(), t)?.truthy());
        }
        let Value::Obj(mut o) = *v else { return Ok(false) };
        let Value::Obj(p) = self.get_atom(f, names::PROTOTYPE)? else { return Err(self.type_error("function has non-object prototype in instanceof check")) };
        while let Some(x) = self.get_proto(o)? {
            if x == p {
                return Ok(true);
            }
            o = x;
        }
        Ok(false)
    }

    fn arith(&mut self, op: BinOp, a: Value, b: Value) -> Res {
        let a = self.to_numeric(&a)?;
        let b = self.to_numeric(&b)?;
        let (a, b) = match (a, b) {
            (Value::Num(a), Value::Num(b)) => return Ok(num_op(op, a, b).unwrap_or(Value::Undefined)),
            (Value::BigInt(a), Value::BigInt(b)) => (a, b),
            _ => return Err(self.type_error("cannot mix BigInt and other types, use explicit conversions")),
        };
        let shift = b.to_f64().clamp(-1e12, 1e12) as i64;
        let r = match op {
            BinOp::Add => a.add(&b),
            BinOp::Sub => a.sub(&b),
            BinOp::Mul => a.mul(&b),
            BinOp::Div | BinOp::Mod => match a.div_rem(&b) {
                Some((q, r)) => Ok(if op == BinOp::Div { q } else { r }),
                None => return Err(self.range_error("division by zero")),
            },
            BinOp::Exp if b.is_neg() => return Err(self.range_error("exponent must be non-negative")),
            BinOp::Exp => a.pow(shift as u64),
            BinOp::Shl => a.shl(shift),
            BinOp::Shr => a.shr(shift),
            BinOp::BitAnd => a.bitop(&b, |x, y| x & y),
            BinOp::BitOr => a.bitop(&b, |x, y| x | y),
            BinOp::BitXor => a.bitop(&b, |x, y| x ^ y),
            _ => return Err(self.type_error("BigInts have no unsigned right shift, use >> instead")),
        };
        self.steps += 10;
        match r {
            Ok(v) => Ok(Value::BigInt(Rc::new(v))),
            Err(_) => Err(self.range_error("maximum BigInt size exceeded")),
        }
    }
}

trait OrCell {
    fn unwrap_or_default_cell(self) -> CellRef;
}
impl OrCell for Option<CellRef> {
    fn unwrap_or_default_cell(self) -> CellRef {
        self.unwrap_or_else(|| Rc::new(RefCell::new(Value::Undefined)))
    }
}

fn new_coro(kind: CoroKind, state: CoroState, promise: Value) -> Coro {
    Coro { kind, state, frame: None, stack: Vec::new(), promise, queue: Default::default() }
}

/// An operator on two numbers.
#[inline]
fn num_op(op: BinOp, a: f64, b: f64) -> Option<Value> {
    Some(match op {
        BinOp::Add => Value::Num(a + b),
        BinOp::Sub => Value::Num(a - b),
        BinOp::Mul => Value::Num(a * b),
        BinOp::Div => Value::Num(a / b),
        BinOp::Mod => {
            let (x, y) = (a as i32, b as i32);
            Value::Num(if x as f64 == a && y as f64 == b && x > 0 && y > 0 { (x % y) as f64 } else { cmath::fmod(a, b) })
        }
        BinOp::Exp => Value::Num(crate::builtins::pow(a, b)),
        BinOp::BitAnd => Value::Num((to_int32(a) & to_int32(b)) as f64),
        BinOp::BitOr => Value::Num((to_int32(a) | to_int32(b)) as f64),
        BinOp::BitXor => Value::Num((to_int32(a) ^ to_int32(b)) as f64),
        BinOp::Shl => Value::Num(to_int32(a).wrapping_shl(to_uint32(b) & 31) as f64),
        BinOp::Shr => Value::Num((to_int32(a) >> (to_uint32(b) & 31)) as f64),
        BinOp::Ushr => Value::Num((to_uint32(a) >> (to_uint32(b) & 31)) as f64),
        BinOp::Lt => Value::Bool(a < b),
        BinOp::Le => Value::Bool(a <= b),
        BinOp::Gt => Value::Bool(a > b),
        BinOp::Ge => Value::Bool(a >= b),
        BinOp::Eq | BinOp::SEq => Value::Bool(a == b),
        BinOp::Ne | BinOp::SNe => Value::Bool(a != b),
        BinOp::InstanceOf | BinOp::In => return None,
    })
}
