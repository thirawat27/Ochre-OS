//! Objects: interned property keys, property lists, the kinds of object and
//! the mark-and-sweep collector.

use alloc::boxed::Box;
use alloc::rc::{Rc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use crate::code::Proto;
use crate::interp::{Interp, NativeFn};
use crate::value::*;

// ---- property keys ----------------------------------------------------------------

const INDEX: u32 = 1 << 31;
const SYMBOL: u32 = 1 << 30;
const DEAD: PropKey = PropKey(u32::MAX);

/// A property key: an array index, or an atom (interned string or symbol).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub struct PropKey(u32);

impl PropKey {
    pub fn atom(id: u32) -> PropKey {
        PropKey(id)
    }
    pub fn sym(id: u32) -> PropKey {
        PropKey(id | SYMBOL)
    }
    /// An index key; `None` for numbers too large to be stored this way.
    pub fn index(i: usize) -> Option<PropKey> {
        (i < (INDEX - 1) as usize).then_some(PropKey(i as u32 | INDEX))
    }
    pub fn as_index(self) -> Option<usize> {
        (self.0 & INDEX != 0).then_some((self.0 & !INDEX) as usize)
    }
    pub fn is_sym(self) -> bool {
        self.0 & (INDEX | SYMBOL) == SYMBOL
    }
    pub fn atom_id(self) -> u32 {
        self.0 & !SYMBOL
    }
    /// The form instructions carry, and back.
    pub fn raw(self) -> u32 {
        self.0
    }
    pub fn from_raw(k: u32) -> PropKey {
        PropKey(k)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AtomKind {
    Str,
    Symbol,
    /// `#name` of a class: invisible to reflection.
    Private,
}

pub struct Atom {
    pub text: JsStr,
    pub kind: AtomKind,
    /// Kept for good: names in source code and in this library.
    pinned: bool,
    mark: bool,
    live: bool,
}

/// The interned strings and symbols.
pub struct Atoms {
    pub list: Vec<Atom>,
    free: Vec<u32>,
    table: Table,
    generation: u32,
}

impl Default for Atoms {
    fn default() -> Self {
        Atoms { list: Vec::new(), free: Vec::new(), table: Table::default(), generation: 1 }
    }
}

impl Atoms {
    fn add(&mut self, a: Atom) -> u32 {
        match self.free.pop() {
            Some(i) => {
                self.list[i as usize] = a;
                i
            }
            None => {
                self.list.push(a);
                (self.list.len() - 1) as u32
            }
        }
    }
    pub fn intern(&mut self, s: &JsStr) -> u32 {
        let (id, g) = s.atom_cell().get();
        if g == self.generation {
            return id;
        }
        let h = s.hash();
        let list = &self.list;
        let id = match self.table.find(h, |i| list[i as usize].live && list[i as usize].text == *s) {
            Some(i) => i,
            None => {
                let id = self.add(Atom { text: s.clone(), kind: AtomKind::Str, pinned: false, mark: false, live: true });
                let list = &self.list;
                self.table.insert(h, id, |i| list[i as usize].text.hash());
                id
            }
        };
        s.atom_cell().set((id, self.generation));
        id
    }
    /// Intern a name that is never collected.
    pub fn pin(&mut self, s: &str) -> u32 {
        let id = self.intern(&JsStr::from(s));
        self.list[id as usize].pinned = true;
        id
    }
    pub fn pin_str(&mut self, s: &JsStr) -> u32 {
        let id = self.intern(s);
        self.list[id as usize].pinned = true;
        id
    }
    pub fn symbol(&mut self, desc: &JsStr, kind: AtomKind, pinned: bool) -> u32 {
        self.add(Atom { text: desc.clone(), kind, pinned, mark: false, live: true })
    }
    /// Drop unused names; the bytes of the others.
    fn sweep(&mut self, now: u32) -> usize {
        let mut bytes = 0;
        let mut freed = false;
        for (i, a) in self.list.iter_mut().enumerate() {
            if a.live && !a.mark && !a.pinned {
                a.live = false;
                a.text = JsStr::from("");
                self.free.push(i as u32);
                freed = true;
            }
            bytes += a.text.count_bytes(now);
            a.mark = false;
        }
        if freed {
            self.generation += 1;
            self.table = Table::default();
            for i in 0..self.list.len() {
                if self.list[i].live && self.list[i].kind == AtomKind::Str {
                    let list = &self.list;
                    self.table.insert(list[i].text.hash(), i as u32, |j| list[j as usize].text.hash());
                }
            }
        }
        bytes
    }
}

/// Open-addressing index from hashes to positions in a list.
#[derive(Default)]
pub struct Table {
    slots: Vec<u32>,
    used: usize,
}

const VACANT: u32 = u32::MAX;

impl Table {
    pub fn find(&self, hash: u32, eq: impl Fn(u32) -> bool) -> Option<u32> {
        let mask = self.slots.len().wrapping_sub(1);
        if self.slots.is_empty() {
            return None;
        }
        let mut i = hash as usize & mask;
        loop {
            match self.slots[i] {
                VACANT => return None,
                x if eq(x) => return Some(x),
                _ => i = (i + 1) & mask,
            }
        }
    }
    /// Add `x`, known not to be there; `hash_of` rehashes others on growth.
    pub fn insert(&mut self, hash: u32, x: u32, hash_of: impl Fn(u32) -> u32) {
        if (self.used + 1) * 4 > self.slots.len() * 3 {
            let old = core::mem::replace(&mut self.slots, vec![VACANT; (self.used * 2 + 2).next_power_of_two().max(16)]);
            for y in old.into_iter().filter(|&y| y != VACANT) {
                self.place(hash_of(y), y);
            }
        }
        self.place(hash, x);
        self.used += 1;
    }
    fn place(&mut self, hash: u32, x: u32) {
        let mask = self.slots.len() - 1;
        let mut i = hash as usize & mask;
        while self.slots[i] != VACANT {
            i = (i + 1) & mask;
        }
        self.slots[i] = x;
    }
}

// ---- properties -------------------------------------------------------------------

pub const ENUM: u8 = 1;
pub const WRITE: u8 = 2;
pub const CONF: u8 = 4;
/// What assignment creates.
pub const PLAIN: u8 = ENUM | WRITE | CONF;
/// What library methods have.
pub const HIDDEN: u8 = WRITE | CONF;

#[derive(Clone)]
pub struct Prop {
    pub key: PropKey,
    pub flags: u8,
    pub v: Value,
}

/// An object's own properties in the order they were made.
#[derive(Default)]
pub struct Props {
    list: Vec<Prop>,
    index: Option<Box<Table>>,
    dead: u32,
}

fn key_hash(k: PropKey) -> u32 {
    let h = k.0.wrapping_mul(0x9e37_79b9);
    h ^ (h >> 15)
}

impl Props {
    pub fn find(&self, k: PropKey) -> Option<usize> {
        match &self.index {
            None => self.list.iter().position(|p| p.key == k),
            Some(t) => t.find(key_hash(k), |i| self.list[i as usize].key == k).map(|i| i as usize),
        }
    }
    pub fn get(&self, k: PropKey) -> Option<&Prop> {
        self.find(k).map(|i| &self.list[i])
    }
    pub fn get_mut(&mut self, k: PropKey) -> Option<&mut Prop> {
        self.find(k).map(|i| &mut self.list[i])
    }
    pub fn set(&mut self, key: PropKey, v: Value, flags: u8) {
        match self.find(key) {
            Some(i) => self.list[i] = Prop { key, flags, v },
            None => self.push(key, v, flags),
        }
    }
    /// Add a property known to be missing.
    pub fn push(&mut self, key: PropKey, v: Value, flags: u8) {
        self.list.push(Prop { key, flags, v });
        let n = (self.list.len() - 1) as u32;
        if let Some(t) = &mut self.index {
            let list = &self.list;
            t.insert(key_hash(key), n, |i| key_hash(list[i as usize].key));
        } else if self.list.len() > 8 {
            self.reindex();
        }
    }
    fn reindex(&mut self) {
        let mut t = Table::default();
        for (i, p) in self.list.iter().enumerate() {
            t.insert(key_hash(p.key), i as u32, |j| key_hash(self.list[j as usize].key));
        }
        self.index = Some(Box::new(t));
    }
    pub fn remove(&mut self, k: PropKey) -> bool {
        let Some(i) = self.find(k) else { return false };
        if self.index.is_none() {
            self.list.remove(i);
            return true;
        }
        // Large lists keep a gap, closed when half of the list is gaps.
        self.list[i] = Prop { key: DEAD, flags: 0, v: Value::Undefined };
        self.dead += 1;
        if self.dead as usize * 2 > self.list.len() {
            self.list.retain(|p| p.key != DEAD);
            self.dead = 0;
            self.reindex();
        }
        true
    }
    pub fn iter(&self) -> impl Iterator<Item = &Prop> {
        self.list.iter().filter(|p| p.key != DEAD)
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Prop> {
        self.list.iter_mut().filter(|p| p.key != DEAD)
    }
    pub fn len(&self) -> usize {
        self.list.len() - self.dead as usize
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// ---- kinds of object --------------------------------------------------------------

pub type CellRef = Rc<RefCell<Value>>;

pub struct Closure {
    pub proto: Rc<Proto>,
    pub cells: Rc<[CellRef]>,
    /// The object whose prototype `super.x` looks in.
    pub home: ObjId,
    /// A class: runs its field initialisers on a new instance.
    pub fields: ObjId,
}

/// Entries of a Map or Set in insertion order. Deleted ones leave gaps; live
/// iterators hold shared positions that move when gaps are closed.
#[derive(Default)]
pub struct MapData {
    pub entries: Vec<(Value, Value)>,
    table: Table,
    pub live: usize,
    positions: Vec<Weak<Cell<usize>>>,
}

fn value_hash(v: &Value) -> u32 {
    match v {
        Value::Str(s) => s.hash(),
        Value::Num(n) => {
            let b = if *n == 0.0 { 0 } else { n.to_bits() };
            ((b ^ (b >> 32)) as u32).wrapping_mul(0x9e37_79b9).rotate_left(13)
        }
        Value::Obj(o) => o.wrapping_mul(0x9e37_79b9).rotate_left(7) ^ 1,
        Value::Sym(o) => o.wrapping_mul(0x9e37_79b9) ^ 2,
        Value::BigInt(b) => b.hash(),
        Value::Bool(b) => 3 + *b as u32,
        Value::Null => 5,
        _ => 6,
    }
}

impl MapData {
    pub fn find(&self, k: &Value) -> Option<usize> {
        self.table.find(value_hash(k), |i| self.entries[i as usize].0.same_value_zero(k)).map(|i| i as usize)
    }
    pub fn get(&self, k: &Value) -> Option<&Value> {
        self.find(k).map(|i| &self.entries[i].1)
    }
    pub fn set(&mut self, k: Value, v: Value) {
        if let Some(i) = self.find(&k) {
            self.entries[i].1 = v;
            return;
        }
        let k = if matches!(k, Value::Num(n) if n == 0.0) { Value::Num(0.0) } else { k };
        let h = value_hash(&k);
        self.entries.push((k, v));
        let e = &self.entries;
        self.table.insert(h, (e.len() - 1) as u32, |i| value_hash(&e[i as usize].0));
        self.live += 1;
    }
    pub fn remove(&mut self, k: &Value) -> bool {
        let Some(i) = self.find(k) else { return false };
        self.entries[i] = (Value::Empty, Value::Undefined);
        self.live -= 1;
        if self.entries.len() > 16 && self.live * 2 < self.entries.len() {
            self.compact();
        }
        true
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.live = 0;
        self.table = Table::default();
        for p in self.positions.drain(..).filter_map(|p| p.upgrade()) {
            p.set(0);
        }
    }
    fn compact(&mut self) {
        self.positions.retain(|p| p.strong_count() > 0);
        for p in self.positions.iter().filter_map(|p| p.upgrade()) {
            p.set(self.entries[..p.get().min(self.entries.len())].iter().filter(|e| !matches!(e.0, Value::Empty)).count());
        }
        self.entries.retain(|e| !matches!(e.0, Value::Empty));
        self.table = Table::default();
        for (i, e) in self.entries.iter().enumerate() {
            self.table.insert(value_hash(&e.0), i as u32, |j| value_hash(&self.entries[j as usize].0));
        }
    }
    /// A position for an iterator, kept right while entries move.
    pub fn position(&mut self) -> Rc<Cell<usize>> {
        let c = Rc::new(Cell::new(0));
        if self.positions.len() > 32 {
            self.positions.retain(|p| p.strong_count() > 0);
        }
        self.positions.push(Rc::downgrade(&c));
        c
    }
}

/// What an iterator gives for each element.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IterWhat {
    Keys,
    Values,
    Entries,
}

/// A built-in iterator over an array-like, a string, a Map or a Set.
pub struct IterState {
    pub over: Value,
    pub pos: Rc<Cell<usize>>,
    pub what: IterWhat,
    pub done: bool,
}

pub enum PromiseState {
    Pending,
    Fulfilled(Value),
    Rejected(Value),
}

/// What happens when a promise settles.
#[derive(Clone)]
pub enum Reaction {
    /// `then(f, g)` with the functions that settle the derived promise.
    Then { ok: Value, err: Value, resolve: Value, reject: Value, promise: Value },
    /// An `await` in this coroutine.
    Await(ObjId),
}

pub struct PromiseData {
    pub state: PromiseState,
    pub reactions: Vec<Reaction>,
    pub handled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CoroKind {
    Generator,
    Async,
    AsyncGenerator,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CoroState {
    Start,
    Suspended,
    Running,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Resume {
    Next,
    Throw,
    Return,
}

/// A suspended function: its frame and its part of the value stack.
pub struct Coro {
    pub kind: CoroKind,
    pub state: CoroState,
    pub frame: Option<Box<crate::vm::Frame>>,
    pub stack: Vec<Value>,
    /// Async functions: the promise of the result.
    pub promise: Value,
    /// Async generators: requests waiting (how, value, promise).
    pub queue: alloc::collections::VecDeque<(Resume, Value, Value)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Elem {
    I8,
    U8,
    U8C,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
    I64,
    U64,
}

#[derive(Clone, Copy)]
pub struct Typed {
    pub buf: ObjId,
    pub elem: Elem,
    pub off: usize,
    /// Elements (bytes for a DataView).
    pub len: usize,
    pub view: bool,
}

pub enum Kind {
    Free,
    Ordinary,
    Array(Vec<Value>),
    /// A list of the embedding program that has to be made anew: the first look at it makes it an
    /// array again (see `Interp::renew`).
    Stale(u64),
    Func(Box<Closure>),
    Native(NativeFn, Value),
    Bound(Box<(Value, Value, Vec<Value>)>),
    Prim(Value),
    Error,
    Arguments,
    Date(f64),
    RegExp(Rc<crate::regex::Regex>),
    Map(Box<MapData>),
    Set(Box<MapData>),
    WeakMap(Box<MapData>),
    WeakSet(Box<MapData>),
    WeakRef(ObjId),
    Iter(Box<IterState>),
    Promise(Box<PromiseData>),
    Coro(Box<Coro>),
    Proxy(ObjId, ObjId),
    Buffer(Vec<u8>),
    Typed(Box<Typed>),
    /// An object of the embedding program (a DOM node, ...).
    Host(u64),
}

pub struct Obj {
    pub kind: Kind,
    pub proto: Option<ObjId>,
    pub props: Props,
    pub extensible: bool,
    /// May be called with `new` (native functions, and proxies of constructors).
    pub ctor: bool,
    /// A function whose `name`, `length` and `prototype` were not made yet.
    pub lazy: bool,
    /// Array elements: 1 sealed, 2 frozen.
    pub locked: u8,
    mark: bool,
}

// ---- heap -------------------------------------------------------------------------

const CHUNK: usize = 1024;

#[derive(Default)]
pub struct Heap {
    chunks: Vec<Vec<Obj>>,
    free: Vec<ObjId>,
    pub live: usize,
}

impl Heap {
    pub fn alloc(&mut self, kind: Kind, proto: Option<ObjId>) -> ObjId {
        self.live += 1;
        let o = Obj { kind, proto, props: Props::default(), extensible: true, ctor: false, lazy: false, locked: 0, mark: false };
        if let Some(id) = self.free.pop() {
            *self.get_mut(id) = o;
            return id;
        }
        if self.chunks.last().is_none_or(|c| c.len() == CHUNK) {
            self.chunks.push(Vec::with_capacity(CHUNK));
        }
        let n = self.chunks.len() - 1;
        self.chunks[n].push(o);
        (n * CHUNK + self.chunks[n].len() - 1) as ObjId
    }
    #[inline]
    pub fn get(&self, id: ObjId) -> &Obj {
        &self.chunks[id as usize / CHUNK][id as usize % CHUNK]
    }
    #[inline]
    pub fn get_mut(&mut self, id: ObjId) -> &mut Obj {
        &mut self.chunks[id as usize / CHUNK][id as usize % CHUNK]
    }
}

/// Marks what is reachable; the embedding program adds to it ([`crate::Host::trace`]).
pub struct Marker<'a> {
    heap: &'a mut Heap,
    atoms: &'a mut Atoms,
    todo: Vec<ObjId>,
    weak: Vec<ObjId>,
    /// Bytes behind the values seen so far.
    bytes: usize,
    /// The number of this collection.
    now: u32,
}

impl Marker<'_> {
    pub fn obj(&mut self, id: ObjId) {
        if id != NONE {
            let o = self.heap.get_mut(id);
            if !o.mark {
                o.mark = true;
                self.todo.push(id);
            }
        }
    }
    pub fn value(&mut self, v: &Value) {
        match v {
            Value::Obj(o) => self.obj(*o),
            Value::Str(s) => self.bytes += s.count_bytes(self.now),
            Value::Sym(a) => self.atoms.list[*a as usize].mark = true,
            Value::Accessor(g, s) => {
                self.obj(*g);
                self.obj(*s);
            }
            Value::Cell(c) => {
                self.bytes += 40 / Rc::strong_count(c);
                // Cells only hold plain values, so this does not nest.
                self.value(&c.borrow());
            }
            _ => {}
        }
    }
    pub fn is_marked(&self, id: ObjId) -> bool {
        self.heap.get(id).mark
    }

    fn scan(&mut self, host: &mut Option<Box<dyn crate::interp::Host>>) {
        while let Some(id) = self.todo.pop() {
            // The kind and properties are taken out while their values are marked.
            let o = self.heap.get_mut(id);
            let kind = core::mem::replace(&mut o.kind, Kind::Free);
            let props = core::mem::take(&mut o.props);
            let proto = o.proto;
            self.bytes += 88 + props.list.capacity() * 24;
            if let Some(p) = proto {
                self.obj(p);
            }
            for p in props.iter() {
                if p.key.as_index().is_none() {
                    self.atoms.list[p.key.atom_id() as usize].mark = true;
                }
                self.value(&p.v);
            }
            match &kind {
                Kind::Array(v) => {
                    self.bytes += v.capacity() * 16;
                    v.iter().for_each(|x| self.value(x));
                }
                Kind::Func(c) => {
                    c.cells.iter().for_each(|x| self.value(&x.borrow()));
                    self.obj(c.home);
                    self.obj(c.fields);
                }
                Kind::Native(_, d) | Kind::Prim(d) => self.value(d),
                Kind::Bound(b) => {
                    self.value(&b.0);
                    self.value(&b.1);
                    b.2.iter().for_each(|x| self.value(x));
                }
                Kind::Map(m) | Kind::Set(m) => {
                    self.bytes += m.entries.capacity() * 40;
                    for (k, v) in &m.entries {
                        self.value(k);
                        self.value(v);
                    }
                }
                Kind::WeakMap(_) | Kind::WeakSet(_) | Kind::WeakRef(_) => self.weak.push(id),
                Kind::Iter(i) => self.value(&i.over),
                Kind::Promise(p) => {
                    if let PromiseState::Fulfilled(v) | PromiseState::Rejected(v) = &p.state {
                        self.value(v);
                    }
                    p.reactions.iter().for_each(|r| self.reaction(r));
                }
                Kind::Coro(c) => {
                    c.stack.iter().for_each(|x| self.value(x));
                    if let Some(f) = &c.frame {
                        self.frame(f);
                    }
                    self.value(&c.promise);
                    for (_, v, p) in &c.queue {
                        self.value(v);
                        self.value(p);
                    }
                }
                Kind::Proxy(t, h) => {
                    self.obj(*t);
                    self.obj(*h);
                }
                Kind::Buffer(b) => self.bytes += b.capacity(),
                Kind::Typed(t) => self.obj(t.buf),
                Kind::Host(n) => {
                    if let Some(h) = host {
                        h.trace(*n, self);
                    }
                }
                _ => {}
            }
            let o = self.heap.get_mut(id);
            o.kind = kind;
            o.props = props;
        }
    }
    pub fn reaction(&mut self, r: &Reaction) {
        match r {
            Reaction::Then { ok, err, resolve, reject, promise } => [ok, err, resolve, reject, promise].into_iter().for_each(|v| self.value(v)),
            Reaction::Await(c) => self.obj(*c),
        }
    }
    pub fn frame(&mut self, f: &crate::vm::Frame) {
        f.cells.iter().for_each(|x| self.value(&x.borrow()));
        self.obj(f.coro);
        self.value(&f.new_target);
        f.args.iter().for_each(|x| self.value(x));
    }
}

impl Interp {
    /// Free every object not reachable from the globals, the running code,
    /// the embedding program or queued tasks. Does nothing while library code
    /// that holds values is in the middle of a call into scripts.
    pub fn collect(&mut self) {
        if self.pinned > 0 {
            return;
        }
        let mut host = self.host.take();
        // Strings start out as counted by collection 0.
        self.collections = self.collections.checked_add(1).unwrap_or(1);
        let now = self.collections;
        let mut m = Marker { heap: &mut self.heap, atoms: &mut self.atoms, todo: Vec::new(), weak: Vec::new(), bytes: 0, now };
        m.obj(self.global);
        self.protos.each(|o| m.obj(o));
        self.lib.iter().for_each(|v| m.value(v));
        self.templates.iter().for_each(|t| m.obj(t.2));
        self.wanted.iter().for_each(|w| m.obj(w.1));
        for l in self.lexicals.iter() {
            m.value(&l.v);
        }
        self.roots.iter().chain(&self.stack).for_each(|v| m.value(v));
        self.frames.iter().for_each(|f| m.frame(f));
        for t in &self.timers {
            m.value(&t.f);
            t.args.iter().for_each(|a| m.value(a));
        }
        self.microtasks.iter().for_each(|j| j.trace(&mut m));
        self.rejected.iter().for_each(|&p| m.obj(p));
        self.modules.iter().for_each(|x| x.trace(&mut m));
        if let Some(h) = &mut host {
            h.trace(u64::MAX, &mut m);
        }
        m.scan(&mut host);
        // A weak map keeps the values of keys that are alive for other reasons.
        loop {
            let mut more = false;
            for i in 0..m.weak.len() {
                let id = m.weak[i];
                let Kind::WeakMap(w) = &mut m.heap.get_mut(id).kind else { continue };
                let w = core::mem::take(w);
                for (k, v) in &w.entries {
                    if let (Value::Obj(k), Value::Obj(o)) = (k, v)
                        && m.is_marked(*k)
                        && !m.is_marked(*o)
                    {
                        m.obj(*o);
                        more = true;
                    }
                }
                m.heap.get_mut(id).kind = Kind::WeakMap(w);
            }
            if !more {
                break;
            }
            m.scan(&mut host);
        }
        let weak = core::mem::take(&mut m.weak);
        for id in weak {
            let dead = |heap: &Heap, k: &Value| matches!(k, Value::Obj(k) if !heap.get(*k).mark);
            let mut kind = core::mem::replace(&mut m.heap.get_mut(id).kind, Kind::Free);
            match &mut kind {
                Kind::WeakMap(w) | Kind::WeakSet(w) => {
                    let gone: Vec<Value> = w.entries.iter().filter(|(k, _)| dead(m.heap, k)).map(|(k, _)| k.clone()).collect();
                    gone.iter().for_each(|k| {
                        w.remove(k);
                    });
                    w.entries.iter().for_each(|(_, v)| m.value(v));
                }
                Kind::WeakRef(o) if *o != NONE && !m.heap.get(*o).mark => *o = NONE,
                _ => {}
            }
            m.heap.get_mut(id).kind = kind;
        }
        self.live_bytes = m.bytes;
        let heap = m.heap;
        for (c, chunk) in heap.chunks.iter_mut().enumerate() {
            for (i, o) in chunk.iter_mut().enumerate() {
                if o.mark {
                    o.mark = false;
                } else if !matches!(o.kind, Kind::Free) {
                    let id = (c * CHUNK + i) as ObjId;
                    if let (Kind::Host(n), Some(h)) = (&o.kind, &mut host) {
                        h.dropped(*n, id);
                    }
                    o.kind = Kind::Free;
                    o.props = Props::default();
                    heap.free.push(id);
                    heap.live -= 1;
                }
            }
        }
        self.live_bytes += self.atoms.sweep(now);
        self.host = host;
        self.allocated = 0;
        self.gc_at = (self.heap.live / 2).max(100_000);
    }
}
