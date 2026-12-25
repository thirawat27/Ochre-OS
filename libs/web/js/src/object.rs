//! Properties of objects: the internal methods of the specification for
//! ordinary objects, arrays, strings, functions, typed arrays and proxies.

use alloc::vec::Vec;

use crate::heap::*;
use crate::interp::{Ctl, Interp, MAX_ARRAY, Res};
use crate::names::{self, sym};
use crate::value::*;

type R<T> = Result<T, Ctl>;

/// A property descriptor with possibly missing fields.
#[derive(Default, Clone)]
pub struct Desc {
    pub value: Option<Value>,
    pub get: Option<Value>,
    pub set: Option<Value>,
    pub writable: Option<bool>,
    pub enumerable: Option<bool>,
    pub configurable: Option<bool>,
}

impl Desc {
    pub fn data(v: Value, flags: u8) -> Desc {
        Desc {
            value: Some(v),
            get: None,
            set: None,
            writable: Some(flags & WRITE != 0),
            enumerable: Some(flags & ENUM != 0),
            configurable: Some(flags & CONF != 0),
        }
    }
}

fn half(v: &Value) -> ObjId {
    v.as_obj().unwrap_or(NONE)
}

impl Interp {
    pub fn key_of(&mut self, s: &str) -> PropKey {
        match array_index(s).and_then(PropKey::index) {
            Some(k) => k,
            None => PropKey::atom(self.atoms.intern(&JsStr::from(s))),
        }
    }
    pub fn str_key(&mut self, s: &JsStr) -> PropKey {
        // Only short strings starting with a digit can be an index.
        if s.units() <= 10
            && s.unit(0).is_some_and(|c| (48..58).contains(&c))
            && let Some(k) = array_index(s).and_then(PropKey::index)
        {
            return k;
        }
        PropKey::atom(self.atoms.intern(s))
    }
    /// ToPropertyKey.
    pub fn to_key(&mut self, v: &Value) -> R<PropKey> {
        match v {
            Value::Num(n) => {
                let i = *n as u32;
                if i as f64 == *n
                    && let Some(k) = PropKey::index(i as usize)
                {
                    return Ok(k);
                }
                Ok(self.str_key(&JsStr::from_string(num_to_string(*n))))
            }
            Value::Str(s) => Ok(self.str_key(s)),
            Value::Sym(a) => Ok(PropKey::sym(*a)),
            Value::Obj(_) => {
                let p = self.to_primitive(v, "string")?;
                self.to_key(&p)
            }
            v => {
                let s = self.to_string(v)?;
                Ok(self.str_key(&s))
            }
        }
    }
    /// The key as scripts see it.
    pub fn key_value(&self, k: PropKey) -> Value {
        match k.as_index() {
            Some(i) => Value::Str(JsStr::from_string(alloc::format!("{i}"))),
            None if k.is_sym() => Value::Sym(k.atom_id()),
            None => Value::Str(self.atoms.list[k.atom_id() as usize].text.clone()),
        }
    }
    pub fn key_text(&self, k: PropKey) -> JsStr {
        match self.key_value(k) {
            Value::Str(s) => s,
            _ => {
                let a = &self.atoms.list[k.atom_id() as usize];
                if a.kind == AtomKind::Private { a.text.clone() } else { JsStr::from_string(alloc::format!("Symbol({})", a.text)) }
            }
        }
    }

    /// Make the properties of a function that are only made when asked for.
    pub fn unlazy(&mut self, id: ObjId) {
        let o = self.heap.get_mut(id);
        if !o.lazy {
            return;
        }
        o.lazy = false;
        let Kind::Func(c) = &o.kind else { return };
        let p = c.proto.clone();
        let name = p.name.map_or(JsStr::from(""), |n| self.atoms.list[n as usize].text.clone());
        let o = self.heap.get_mut(id);
        let old = core::mem::take(&mut o.props);
        o.props.push(PropKey::atom(names::LENGTH), Value::Num(p.length as f64), CONF);
        o.props.push(PropKey::atom(names::NAME), Value::Str(name), CONF);
        old.iter().for_each(|x| o.props.set(x.key, x.v.clone(), x.flags));
        if p.class || p.arrow || p.method || p.is_async && !p.gener {
            return;
        }
        let parent = match (p.gener, p.is_async) {
            (true, true) => self.protos.async_generator,
            (true, false) => self.protos.generator,
            _ => self.protos.object,
        };
        let proto = self.heap.alloc(Kind::Ordinary, Some(parent));
        if !p.gener {
            self.heap.get_mut(proto).props.push(PropKey::atom(names::CONSTRUCTOR), Value::Obj(id), HIDDEN);
        }
        self.heap.get_mut(id).props.push(PropKey::atom(names::PROTOTYPE), Value::Obj(proto), WRITE);
    }

    // ---- own properties -----------------------------------------------------------

    /// Make a list whose elements are out of date an array again.
    pub fn renew(&mut self, id: ObjId) {
        let Kind::Stale(n) = self.heap.get(id).kind else { return };
        // Without memory for it the list is empty, and the script stops soon.
        let v = self.renew.and_then(|f| f(self, n).ok()).unwrap_or_default();
        self.steps += v.len() as u64 / 8;
        self.heap.get_mut(id).kind = Kind::Array(v);
    }

    /// [[GetOwnProperty]] of anything but a proxy.
    #[inline]
    pub fn own(&mut self, id: ObjId, k: PropKey) -> Option<Prop> {
        let o = self.heap.get(id);
        match &o.kind {
            Kind::Ordinary => return o.props.get(k).cloned(),
            Kind::Array(v) => {
                if let Some(i) = k.as_index() {
                    if let Some(x) = v.get(i)
                        && !matches!(x, Value::Empty)
                    {
                        let flags = [PLAIN, ENUM | WRITE, ENUM][o.locked as usize];
                        return Some(Prop { key: k, flags, v: x.clone() });
                    }
                } else if k == PropKey::atom(names::LENGTH) {
                    return Some(Prop { key: k, flags: if o.locked == 2 { 0 } else { WRITE }, v: Value::Num(v.len() as f64) });
                }
            }
            Kind::Stale(_) => {
                self.renew(id);
                return self.own(id, k);
            }
            Kind::Func(_) if o.lazy && (k.atom_id() == names::NAME || k.atom_id() == names::LENGTH || k.atom_id() == names::PROTOTYPE) => {
                self.unlazy(id);
                return self.heap.get(id).props.get(k).cloned();
            }
            Kind::Prim(Value::Str(s)) => {
                if let Some(i) = k.as_index() {
                    if let Some(c) = s.unit(i) {
                        return Some(Prop { key: k, flags: ENUM, v: Value::Str(JsStr::from_unit(c)) });
                    }
                } else if k == PropKey::atom(names::LENGTH) {
                    return Some(Prop { key: k, flags: 0, v: Value::Num(s.units() as f64) });
                }
            }
            Kind::Typed(t) if !t.view => {
                if let Some(i) = k.as_index() {
                    let t = **t;
                    return self.typed_get(&t, i).map(|v| Prop { key: k, flags: PLAIN, v });
                }
            }
            _ => {}
        }
        o.props.get(k).cloned()
    }
    /// [[GetOwnProperty]].
    pub fn get_own(&mut self, id: ObjId, k: PropKey) -> R<Option<Prop>> {
        if let Kind::Proxy(t, _) = self.heap.get(id).kind {
            if self.is_private(k) {
                return Ok(self.heap.get(id).props.get(k).cloned());
            }
            let Some((h, f)) = self.trap(id, names::GET_OWN)? else { return self.get_own(t, k) };
            let kv = self.key_value(k);
            let r = self.call(&f, h, alloc::vec![Value::Obj(t), kv])?;
            if !matches!(r, Value::Obj(_)) {
                let real = self.get_own(t, k)?;
                if !matches!(r, Value::Undefined) || real.is_some_and(|p| p.flags & CONF == 0) {
                    return Err(self.type_error("invalid result of the getOwnPropertyDescriptor trap"));
                }
                return Ok(None);
            }
            let d = self.to_desc(&r)?;
            let flags =
                (d.enumerable.unwrap_or(false) as u8 * ENUM) | (d.writable.unwrap_or(false) as u8 * WRITE) | (d.configurable.unwrap_or(false) as u8 * CONF);
            if flags & CONF == 0 && self.get_own(t, k)?.is_none_or(|p| p.flags & CONF != 0) {
                return Err(self.type_error("the getOwnPropertyDescriptor trap reported a configurable property as fixed"));
            }
            let v = match (&d.get, &d.set) {
                (None, None) => d.value.unwrap_or(Value::Undefined),
                (g, s) => Value::Accessor(g.as_ref().map_or(NONE, half), s.as_ref().map_or(NONE, half)),
            };
            return Ok(Some(Prop { key: k, flags, v }));
        }
        Ok(self.own(id, k))
    }

    pub fn is_private(&self, k: PropKey) -> bool {
        k.is_sym() && self.atoms.list[k.atom_id() as usize].kind == AtomKind::Private
    }

    /// A proxy's handler and its trap, if it has one.
    pub fn trap(&mut self, id: ObjId, name: u32) -> R<Option<(Value, Value)>> {
        self.deep()?;
        let Kind::Proxy(_, h) = self.heap.get(id).kind else { return Ok(None) };
        if h == NONE {
            return Err(self.type_error("cannot use a proxy that has been revoked"));
        }
        let h = Value::Obj(h);
        let f = self.get_key(&h, PropKey::atom(name))?;
        if f.is_nullish() {
            return Ok(None);
        }
        if !self.is_callable(&f) {
            return Err(self.type_error("proxy trap is not a function"));
        }
        Ok(Some((h, f)))
    }

    // ---- reading ------------------------------------------------------------------

    /// Find a property along the prototype chain; `Err` holds a proxy to ask.
    #[inline]
    pub fn find(&mut self, mut id: ObjId, k: PropKey) -> Result<Option<Value>, ObjId> {
        loop {
            if let Some(p) = self.own(id, k) {
                return Ok(Some(p.v));
            }
            let o = self.heap.get(id);
            match (&o.kind, o.proto) {
                (Kind::Proxy(..), _) => return Err(id),
                // Indices outside a typed array are not looked up further.
                (Kind::Typed(t), _) if !t.view && k.as_index().is_some() => return Ok(None),
                (_, Some(p)) => id = p,
                (_, None) => return Ok(None),
            }
        }
    }

    /// [[Get]].
    pub fn get_obj(&mut self, id: ObjId, k: PropKey, this: &Value) -> Res {
        match self.find(id, k) {
            Ok(None) => Ok(Value::Undefined),
            Ok(Some(Value::Accessor(g, _))) => {
                if g == NONE {
                    return Ok(Value::Undefined);
                }
                self.call(&Value::Obj(g), this.clone(), Vec::new())
            }
            Ok(Some(v)) => Ok(v),
            Err(p) => {
                let Kind::Proxy(t, _) = self.heap.get(p).kind else { return Ok(Value::Undefined) };
                if self.is_private(k) {
                    return Ok(Value::Undefined);
                }
                let Some((h, f)) = self.trap(p, names::GET)? else { return self.get_obj(t, k, this) };
                let kv = self.key_value(k);
                let v = self.call(&f, h, alloc::vec![Value::Obj(t), kv, this.clone()])?;
                if let Some(q) = self.get_own(t, k)?
                    && q.flags & (CONF | WRITE) == 0
                    && !matches!(q.v, Value::Accessor(..))
                    && !q.v.same_value(&v)
                {
                    return Err(self.type_error("the get trap changed the value of a fixed property"));
                }
                Ok(v)
            }
        }
    }

    /// The object whose properties a primitive uses.
    pub fn proto_of_value(&self, v: &Value) -> Option<ObjId> {
        Some(match v {
            Value::Obj(o) => *o,
            Value::Str(_) => self.protos.string,
            Value::Num(_) => self.protos.number,
            Value::Bool(_) => self.protos.boolean,
            Value::Sym(_) => self.protos.symbol,
            Value::BigInt(_) => self.protos.bigint,
            _ => return None,
        })
    }

    /// `base[k]` for any value.
    #[inline]
    pub fn get_key(&mut self, base: &Value, k: PropKey) -> Res {
        match base {
            Value::Obj(o) => self.get_obj(*o, k, base),
            Value::Str(s) => {
                if let Some(i) = k.as_index() {
                    return Ok(s.unit(i).map_or(Value::Undefined, |c| Value::Str(JsStr::from_unit(c))));
                }
                if k == PropKey::atom(names::LENGTH) {
                    return Ok(Value::Num(s.units() as f64));
                }
                self.get_obj(self.protos.string, k, base)
            }
            _ => match self.proto_of_value(base) {
                Some(p) => self.get_obj(p, k, base),
                None => Err(self.nullish_error("read", base, "reading", k)),
            },
        }
    }
    pub fn nullish_error(&mut self, verb: &str, base: &Value, ing: &str, k: PropKey) -> Ctl {
        let what = if matches!(base, Value::Null) { "null" } else { "undefined" };
        let k = self.key_text(k);
        self.type_error(&alloc::format!("cannot {verb} properties of {what} ({ing} '{k}')"))
    }
    pub fn get(&mut self, base: &Value, k: &str) -> Res {
        let k = self.key_of(k);
        self.get_key(base, k)
    }
    pub fn get_atom(&mut self, base: &Value, n: u32) -> Res {
        self.get_key(base, PropKey::atom(n))
    }
    pub fn get_sym(&mut self, base: &Value, s: u32) -> Res {
        self.get_key(base, PropKey::sym(s))
    }
    /// GetMethod: undefined if missing, an error if it cannot be called.
    pub fn get_method(&mut self, base: &Value, k: PropKey) -> R<Option<Value>> {
        let f = self.get_key(base, k)?;
        if f.is_nullish() {
            return Ok(None);
        }
        if !self.is_callable(&f) {
            let k = self.key_text(k);
            return Err(self.type_error(&alloc::format!("{k} is not a function")));
        }
        Ok(Some(f))
    }

    /// [[HasProperty]].
    pub fn has(&mut self, id: ObjId, k: PropKey) -> R<bool> {
        match self.find(id, k) {
            Ok(v) => Ok(v.is_some()),
            Err(p) => {
                let Kind::Proxy(t, _) = self.heap.get(p).kind else { return Ok(false) };
                let Some((h, f)) = self.trap(p, names::HAS)? else { return self.has(t, k) };
                let kv = self.key_value(k);
                let r = self.call(&f, h, alloc::vec![Value::Obj(t), kv])?.truthy();
                if !r && self.get_own(t, k)?.is_some_and(|q| q.flags & CONF == 0) {
                    return Err(self.type_error("the has trap hid a fixed property"));
                }
                Ok(r)
            }
        }
    }

    // ---- writing ------------------------------------------------------------------

    /// Grow an array to `n` elements (new ones are holes).
    pub fn grow(&mut self, id: ObjId, n: usize) -> R<()> {
        if n > MAX_ARRAY {
            return Err(self.range_error("invalid array length"));
        }
        if let Kind::Array(v) = &mut self.heap.get_mut(id).kind
            && n > v.len()
        {
            let more = (n - v.len()) * 16;
            v.resize(n, Value::Empty);
            if more > 4096 {
                self.charge(more)?;
            }
        }
        Ok(())
    }

    /// [[Set]]; false if it was refused.
    pub fn set_obj(&mut self, id: ObjId, k: PropKey, v: Value, this: &Value) -> R<bool> {
        let direct = matches!(this, Value::Obj(o) if *o == id);
        if direct {
            // The usual cases: an existing writable property, or an array element.
            let o = self.heap.get_mut(id);
            match &mut o.kind {
                Kind::Array(a) if o.locked == 0 => {
                    if let Some(i) = k.as_index() {
                        if let Some(x) = a.get_mut(i)
                            && !matches!(x, Value::Empty)
                        {
                            *x = v;
                            return Ok(true);
                        }
                    } else if let Some(p) = o.props.get_mut(k)
                        && p.flags & WRITE != 0
                        && !matches!(p.v, Value::Accessor(..))
                    {
                        p.v = v;
                        return Ok(true);
                    }
                }
                Kind::Ordinary | Kind::Func(_) | Kind::Error | Kind::Arguments | Kind::Host(_) => {
                    if let Some(p) = o.props.get_mut(k)
                        && p.flags & WRITE != 0
                        && !matches!(p.v, Value::Accessor(..))
                    {
                        p.v = v;
                        return Ok(true);
                    }
                }
                Kind::Typed(t) if !t.view => {
                    if let Some(i) = k.as_index() {
                        let t = **t;
                        self.typed_set(&t, i, &v)?;
                        return Ok(true);
                    }
                }
                _ => {}
            }
        }
        let mut at = Some(id);
        while let Some(o) = at {
            if let Kind::Proxy(t, _) = self.heap.get(o).kind {
                let Some((h, f)) = self.trap(o, names::SET)? else {
                    // Without a trap a set on the proxy itself defines through it.
                    return self.set_obj(t, k, v, this);
                };
                let kv = self.key_value(k);
                if !self.call(&f, h, alloc::vec![Value::Obj(t), kv, v.clone(), this.clone()])?.truthy() {
                    return Ok(false);
                }
                if let Some(q) = self.get_own(t, k)?
                    && q.flags & (CONF | WRITE) == 0
                    && !matches!(q.v, Value::Accessor(..))
                    && !q.v.same_value(&v)
                {
                    return Err(self.type_error("the set trap changed a fixed property"));
                }
                return Ok(true);
            }
            if let Some(p) = self.own(o, k) {
                if let Value::Accessor(_, s) = p.v {
                    if s == NONE {
                        return Ok(false);
                    }
                    self.call(&Value::Obj(s), this.clone(), alloc::vec![v])?;
                    return Ok(true);
                }
                if p.flags & WRITE == 0 {
                    return Ok(false);
                }
                break;
            }
            at = self.heap.get(o).proto;
        }
        let Value::Obj(to) = *this else { return Ok(false) };
        if matches!(self.heap.get(to).kind, Kind::Proxy(..)) || !direct {
            return match self.get_own(to, k)? {
                Some(p) if matches!(p.v, Value::Accessor(..)) || p.flags & WRITE == 0 => Ok(false),
                Some(_) => self.define_own(to, k, Desc { value: Some(v), ..Desc::default() }),
                None => self.define_own(to, k, Desc::data(v, PLAIN)),
            };
        }
        self.write_own(to, k, v)
    }

    /// Create or overwrite an own property found to be writable.
    fn write_own(&mut self, id: ObjId, k: PropKey, v: Value) -> R<bool> {
        let o = self.heap.get_mut(id);
        if let Kind::Array(a) = &mut o.kind {
            if let Some(i) = k.as_index() {
                if o.props.get(k).is_some() {
                    o.props.set(k, v, PLAIN);
                    return Ok(true);
                }
                if !o.extensible {
                    return Ok(false);
                }
                if i == a.len() {
                    if i >= MAX_ARRAY {
                        return Err(self.range_error("invalid array length"));
                    }
                    let grows = a.len() == a.capacity() && i > 1024;
                    a.push(v);
                    if grows {
                        self.charge(i * 16)?;
                    }
                    return Ok(true);
                }
                self.grow(id, i + 1)?;
                if let Kind::Array(a) = &mut self.heap.get_mut(id).kind {
                    a[i] = v;
                }
                return Ok(true);
            }
            if k == PropKey::atom(names::LENGTH) {
                return self.set_length(id, &v);
            }
        }
        match o.props.get_mut(k) {
            Some(p) => p.v = v,
            None if !o.extensible => return Ok(false),
            None => o.props.push(k, v, PLAIN),
        }
        Ok(true)
    }

    fn set_length(&mut self, id: ObjId, v: &Value) -> R<bool> {
        let n = self.to_number(v)?;
        if to_uint32(n) as f64 != n {
            return Err(self.range_error("invalid array length"));
        }
        let n = n as usize;
        self.grow(id, n)?;
        let o = self.heap.get_mut(id);
        if let Kind::Array(a) = &mut o.kind {
            if n < a.len() && o.locked != 0 {
                return Ok(false);
            }
            a.truncate(n);
            if a.capacity() > 64 && a.len() * 4 < a.capacity() {
                a.shrink_to(n * 2);
            }
        }
        let gone: Vec<PropKey> = o.props.iter().filter(|p| p.key.as_index().is_some_and(|i| i >= n)).map(|p| p.key).collect();
        gone.into_iter().for_each(|k| {
            o.props.remove(k);
        });
        Ok(true)
    }

    /// `base[k] = v` for any value; refusals are errors if `strict`.
    pub fn set_key(&mut self, base: &Value, k: PropKey, v: Value, strict: bool) -> R<()> {
        let ok = match self.proto_of_value(base) {
            Some(o) => self.set_obj(o, k, v, base)?,
            None => return Err(self.nullish_error("set", base, "setting", k)),
        };
        if !ok && strict {
            let k = self.key_text(k);
            return Err(self.type_error(&alloc::format!("cannot assign to read only property '{k}' of object")));
        }
        Ok(())
    }
    pub fn set(&mut self, base: &Value, k: &str, v: Value) -> R<()> {
        let k = self.key_of(k);
        self.set_key(base, k, v, false)
    }

    /// CreateDataProperty on an object made here (never refused).
    pub fn put_key(&mut self, id: ObjId, k: PropKey, v: Value) -> R<()> {
        if matches!(self.heap.get(id).kind, Kind::Ordinary) {
            self.heap.get_mut(id).props.set(k, v, PLAIN);
            return Ok(());
        }
        if !self.define_own(id, k, Desc::data(v, PLAIN))? {
            let k = self.key_text(k);
            return Err(self.type_error(&alloc::format!("cannot define property '{k}'")));
        }
        Ok(())
    }

    /// [[DefineOwnProperty]]; false if it was refused.
    pub fn define_own(&mut self, id: ObjId, k: PropKey, d: Desc) -> R<bool> {
        match &self.heap.get(id).kind {
            Kind::Proxy(t, _) => {
                let t = *t;
                let Some((h, f)) = self.trap(id, names::DEFINE_PROPERTY)? else { return self.define_own(t, k, d) };
                let (kv, dv) = (self.key_value(k), self.from_desc(&d)?);
                let fixed = d.configurable == Some(false);
                if !self.call(&f, h, alloc::vec![Value::Obj(t), kv, dv])?.truthy() {
                    return Ok(false);
                }
                let real = self.get_own(t, k)?;
                if fixed && real.is_none_or(|p| p.flags & CONF != 0) {
                    return Err(self.type_error("the defineProperty trap reported a fixed property that is not"));
                }
                return Ok(true);
            }
            Kind::Typed(t) if !t.view => {
                if let Some(i) = k.as_index() {
                    let t = **t;
                    if i >= t.len || d.get.is_some() || d.set.is_some() || d.writable == Some(false) || d.configurable == Some(false) {
                        return Ok(false);
                    }
                    if let Some(v) = &d.value {
                        self.typed_set(&t, i, v)?;
                    }
                    return Ok(true);
                }
            }
            _ => {}
        }
        let is_accessor = d.get.is_some() || d.set.is_some();
        let old = self.own(id, k);
        let (flags, v) = match &old {
            None => {
                if !self.heap.get(id).extensible {
                    return Ok(false);
                }
                let f = |b: Option<bool>, bit: u8| if b == Some(true) { bit } else { 0 };
                let flags = f(d.enumerable, ENUM) | f(d.writable, WRITE) | f(d.configurable, CONF);
                let v = if is_accessor {
                    Value::Accessor(d.get.as_ref().map_or(NONE, half), d.set.as_ref().map_or(NONE, half))
                } else {
                    d.value.unwrap_or(Value::Undefined)
                };
                (flags, v)
            }
            Some(o) => {
                let was_accessor = matches!(o.v, Value::Accessor(..));
                let is_data = d.value.is_some() || d.writable.is_some();
                if o.flags & CONF == 0 {
                    let bad = d.configurable == Some(true)
                        || d.enumerable.is_some_and(|e| e != (o.flags & ENUM != 0))
                        || is_accessor && !was_accessor
                        || is_data && was_accessor
                        || !was_accessor && o.flags & WRITE == 0 && (d.writable == Some(true) || d.value.as_ref().is_some_and(|v| !v.same_value(&o.v)));
                    let changed = match &o.v {
                        Value::Accessor(g, s) => d.get.as_ref().is_some_and(|v| half(v) != *g) || d.set.as_ref().is_some_and(|v| half(v) != *s),
                        _ => false,
                    };
                    if bad || changed {
                        return Ok(false);
                    }
                }
                let f = |b: Option<bool>, bit: u8, old: u8| match b {
                    Some(true) => bit,
                    Some(false) => 0,
                    None => old & bit,
                };
                let old_w = if is_accessor || was_accessor { 0 } else { o.flags };
                let flags = f(d.enumerable, ENUM, o.flags) | f(d.writable, WRITE, old_w) | f(d.configurable, CONF, o.flags);
                let v = if is_accessor || was_accessor && !is_data {
                    let (g, s) = if let Value::Accessor(g, s) = o.v { (g, s) } else { (NONE, NONE) };
                    Value::Accessor(d.get.as_ref().map_or(g, half), d.set.as_ref().map_or(s, half))
                } else {
                    d.value.unwrap_or(if was_accessor { Value::Undefined } else { o.v.clone() })
                };
                (flags, v)
            }
        };
        if matches!(self.heap.get(id).kind, Kind::Array(_)) {
            if k == PropKey::atom(names::LENGTH) {
                let ok = self.set_length(id, &v)?;
                if d.writable == Some(false) {
                    // Only whole arrays can be fixed; the length alone follows the elements.
                    self.heap.get_mut(id).extensible = false;
                }
                return Ok(ok);
            }
            if let Some(i) = k.as_index() {
                self.grow(id, i + 1)?;
                let o = self.heap.get_mut(id);
                let plain = flags == PLAIN && !matches!(v, Value::Accessor(..));
                if let Kind::Array(a) = &mut o.kind
                    && (plain || o.locked != 0)
                {
                    a[i] = v;
                    if !o.props.is_empty() {
                        o.props.remove(k);
                    }
                    return Ok(true);
                }
                // Unusual elements are kept among the properties, a hole marks them.
                if let Kind::Array(a) = &mut o.kind {
                    a[i] = Value::Empty;
                }
            }
        }
        self.heap.get_mut(id).props.set(k, v, flags);
        Ok(true)
    }

    /// [[Delete]].
    pub fn delete_key(&mut self, id: ObjId, k: PropKey) -> R<bool> {
        if let Kind::Proxy(t, _) = self.heap.get(id).kind {
            let Some((h, f)) = self.trap(id, names::DELETE_PROPERTY)? else { return self.delete_key(t, k) };
            let kv = self.key_value(k);
            let r = self.call(&f, h, alloc::vec![Value::Obj(t), kv])?.truthy();
            if r && self.get_own(t, k)?.is_some_and(|p| p.flags & CONF == 0) {
                return Err(self.type_error("the deleteProperty trap hid a fixed property"));
            }
            return Ok(r);
        }
        match self.own(id, k) {
            None => Ok(true),
            Some(p) if p.flags & CONF == 0 => Ok(false),
            Some(_) => {
                let o = self.heap.get_mut(id);
                if let (Kind::Array(a), Some(i)) = (&mut o.kind, k.as_index())
                    && let Some(x) = a.get_mut(i)
                    && !matches!(x, Value::Empty)
                {
                    *x = Value::Empty;
                    return Ok(true);
                }
                if matches!(o.kind, Kind::Typed(_)) && k.as_index().is_some() {
                    return Ok(false);
                }
                o.props.remove(k);
                Ok(true)
            }
        }
    }
    pub fn delete(&mut self, id: ObjId, k: &str) -> bool {
        let k = self.key_of(k);
        self.delete_key(id, k).unwrap_or(false)
    }

    /// [[OwnPropertyKeys]]: indices in order, then strings, then symbols.
    pub fn keys(&mut self, id: ObjId) -> R<Vec<PropKey>> {
        if let Kind::Proxy(t, _) = self.heap.get(id).kind {
            let Some((h, f)) = self.trap(id, names::OWN_KEYS)? else { return self.keys(t) };
            let list = self.call(&f, h, alloc::vec![Value::Obj(t)])?;
            let mut out: Vec<PropKey> = Vec::new();
            for v in self.array_like(&list)? {
                if !matches!(v, Value::Str(_) | Value::Sym(_)) {
                    return Err(self.type_error("the ownKeys trap must return strings and symbols"));
                }
                out.push(self.to_key(&v)?);
            }
            let mut sorted = out.clone();
            sorted.sort_unstable();
            if sorted.windows(2).any(|w| w[0] == w[1]) {
                return Err(self.type_error("the ownKeys trap returned a key twice"));
            }
            let open = self.is_extensible(t)?;
            for k in self.keys(t)? {
                let missing = sorted.binary_search(&k).is_err();
                if missing && (!open || self.get_own(t, k)?.is_some_and(|p| p.flags & CONF == 0)) {
                    return Err(self.type_error("the ownKeys trap left out a fixed property"));
                }
            }
            return Ok(out);
        }
        self.unlazy(id);
        self.renew(id);
        let o = self.heap.get(id);
        let mut out: Vec<PropKey> = Vec::new();
        let mut length = false;
        match &o.kind {
            Kind::Array(a) => {
                out.extend(a.iter().enumerate().filter(|(_, v)| !matches!(v, Value::Empty)).filter_map(|(i, _)| PropKey::index(i)));
                length = true;
            }
            Kind::Prim(Value::Str(s)) => {
                out.extend((0..s.units()).filter_map(PropKey::index));
                length = true;
            }
            Kind::Typed(t) if !t.view => out.extend((0..t.len).filter_map(PropKey::index)),
            _ => {}
        }
        let n = out.len();
        out.extend(o.props.iter().map(|p| p.key).filter(|k| k.as_index().is_some()));
        if out.len() > n {
            out.sort_unstable();
        }
        if length {
            out.push(PropKey::atom(names::LENGTH));
        }
        out.extend(o.props.iter().map(|p| p.key).filter(|k| k.as_index().is_none() && !k.is_sym()));
        out.extend(o.props.iter().map(|p| p.key).filter(|k| k.is_sym() && self.atoms.list[k.atom_id() as usize].kind == AtomKind::Symbol));
        Ok(out)
    }
    /// Names of the enumerable own properties (`Object.keys`).
    pub fn enum_keys(&mut self, id: ObjId) -> R<Vec<PropKey>> {
        let proxy = matches!(self.heap.get(id).kind, Kind::Proxy(..));
        let mut out = Vec::new();
        for k in self.keys(id)? {
            if k.is_sym() {
                continue;
            }
            let p = if proxy { self.get_own(id, k)? } else { self.own(id, k) };
            if p.is_some_and(|p| p.flags & ENUM != 0) {
                out.push(k);
            }
        }
        Ok(out)
    }

    // ---- prototypes and integrity ---------------------------------------------------

    pub fn get_proto(&mut self, id: ObjId) -> R<Option<ObjId>> {
        if let Kind::Proxy(t, _) = self.heap.get(id).kind {
            let Some((h, f)) = self.trap(id, names::GET_PROTO)? else { return self.get_proto(t) };
            return match self.call(&f, h, alloc::vec![Value::Obj(t)])? {
                Value::Obj(o) => Ok(Some(o)),
                Value::Null => Ok(None),
                _ => Err(self.type_error("the getPrototypeOf trap must return an object or null")),
            };
        }
        Ok(self.heap.get(id).proto)
    }
    pub fn set_proto(&mut self, id: ObjId, p: Option<ObjId>) -> R<bool> {
        if let Kind::Proxy(t, _) = self.heap.get(id).kind {
            let Some((h, f)) = self.trap(id, names::SET_PROTO)? else { return self.set_proto(t, p) };
            let pv = p.map_or(Value::Null, Value::Obj);
            return Ok(self.call(&f, h, alloc::vec![Value::Obj(t), pv])?.truthy());
        }
        if self.heap.get(id).proto == p {
            return Ok(true);
        }
        if !self.heap.get(id).extensible {
            return Ok(false);
        }
        let mut at = p;
        while let Some(o) = at {
            if o == id {
                return Err(self.type_error("cyclic prototype chain"));
            }
            at = self.heap.get(o).proto;
        }
        self.heap.get_mut(id).proto = p;
        Ok(true)
    }
    pub fn is_extensible(&mut self, id: ObjId) -> R<bool> {
        if let Kind::Proxy(t, _) = self.heap.get(id).kind {
            let Some((h, f)) = self.trap(id, names::IS_EXTENSIBLE)? else { return self.is_extensible(t) };
            return Ok(self.call(&f, h, alloc::vec![Value::Obj(t)])?.truthy());
        }
        Ok(self.heap.get(id).extensible)
    }
    pub fn prevent_extensions(&mut self, id: ObjId) -> R<bool> {
        if let Kind::Proxy(t, _) = self.heap.get(id).kind {
            let Some((h, f)) = self.trap(id, names::PREVENT_EXTENSIONS)? else { return self.prevent_extensions(t) };
            return Ok(self.call(&f, h, alloc::vec![Value::Obj(t)])?.truthy());
        }
        self.heap.get_mut(id).extensible = false;
        Ok(true)
    }
    /// `Object.seal` and `Object.freeze`.
    pub fn lock(&mut self, id: ObjId, freeze: bool) -> R<bool> {
        if !self.prevent_extensions(id)? {
            return Ok(false);
        }
        if matches!(self.heap.get(id).kind, Kind::Proxy(..)) {
            for k in self.keys(id)? {
                if let Some(p) = self.get_own(id, k)? {
                    let writable = if freeze && !matches!(p.v, Value::Accessor(..)) { Some(false) } else { None };
                    self.define_own(id, k, Desc { configurable: Some(false), writable, ..Desc::default() })?;
                }
            }
            return Ok(true);
        }
        self.unlazy(id);
        let atoms = &self.atoms.list;
        let o = self.heap.get_mut(id);
        if matches!(&o.kind, Kind::Typed(t) if t.len > 0) && freeze {
            return Err(self.type_error("cannot freeze array buffer views with elements"));
        }
        o.locked = o.locked.max(1 + freeze as u8);
        for p in o.props.iter_mut() {
            if p.key.is_sym() && atoms[p.key.atom_id() as usize].kind == AtomKind::Private {
                continue;
            }
            p.flags &= !CONF;
            if freeze && !matches!(p.v, Value::Accessor(..)) {
                p.flags &= !WRITE;
            }
        }
        Ok(true)
    }
    pub fn is_locked(&mut self, id: ObjId, frozen: bool) -> R<bool> {
        if self.is_extensible(id)? {
            return Ok(false);
        }
        for k in self.keys(id)? {
            if let Some(p) = self.get_own(id, k)?
                && (p.flags & CONF != 0 || frozen && p.flags & WRITE != 0 && !matches!(p.v, Value::Accessor(..)))
                && !(k == PropKey::atom(names::LENGTH) && matches!(self.heap.get(id).kind, Kind::Array(_)) && self.heap.get(id).locked < 2 && !frozen)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // ---- descriptors --------------------------------------------------------------

    /// ToPropertyDescriptor.
    pub fn to_desc(&mut self, v: &Value) -> R<Desc> {
        let Value::Obj(o) = *v else { return Err(self.type_error("property description must be an object")) };
        let mut field = |n: u32| -> R<Option<Value>> {
            let k = PropKey::atom(n);
            if self.has(o, k)? { self.get_key(v, k).map(Some) } else { Ok(None) }
        };
        let d = Desc {
            enumerable: field(names::ENUMERABLE)?.map(|v| v.truthy()),
            configurable: field(names::CONFIGURABLE)?.map(|v| v.truthy()),
            value: field(names::VALUE)?,
            writable: field(names::WRITABLE)?.map(|v| v.truthy()),
            get: field(names::GET)?,
            set: field(names::SET)?,
        };
        for f in [&d.get, &d.set].into_iter().flatten() {
            if !matches!(f, Value::Undefined) && !self.is_callable(f) {
                return Err(self.type_error("getter and setter must be functions"));
            }
        }
        if (d.get.is_some() || d.set.is_some()) && (d.value.is_some() || d.writable.is_some()) {
            return Err(self.type_error("a property cannot both have accessors and be writable or have a value"));
        }
        Ok(d)
    }
    #[allow(clippy::wrong_self_convention)]
    fn from_desc(&mut self, d: &Desc) -> Res {
        let o = self.new_object()?;
        let b = |x: Option<bool>| x.map(Value::Bool);
        let fields = [
            (names::VALUE, d.value.clone()),
            (names::WRITABLE, b(d.writable)),
            (names::GET, d.get.clone()),
            (names::SET, d.set.clone()),
            (names::ENUMERABLE, b(d.enumerable)),
            (names::CONFIGURABLE, b(d.configurable)),
        ];
        for (n, v) in fields {
            if let Some(v) = v {
                self.put_key(o, PropKey::atom(n), v)?;
            }
        }
        Ok(Value::Obj(o))
    }
    /// FromPropertyDescriptor.
    pub fn prop_desc(&mut self, p: Option<Prop>) -> Res {
        let Some(p) = p else { return Ok(Value::Undefined) };
        let mut d = Desc::data(p.v.clone(), p.flags);
        if let Value::Accessor(g, s) = p.v {
            let f = |o: ObjId| Some(if o == NONE { Value::Undefined } else { Value::Obj(o) });
            (d.value, d.writable, d.get, d.set) = (None, None, f(g), f(s));
        }
        self.from_desc(&d)
    }

    // ---- conversions --------------------------------------------------------------

    /// ToPrimitive with hint "string", "number" or "default".
    pub fn to_primitive(&mut self, v: &Value, hint: &str) -> Res {
        if !matches!(v, Value::Obj(_)) {
            return Ok(v.clone());
        }
        if let Some(f) = self.get_method(v, PropKey::sym(sym::TO_PRIMITIVE))? {
            let r = self.call(&f, v.clone(), alloc::vec![Value::str(hint)])?;
            if !matches!(r, Value::Obj(_)) {
                return Ok(r);
            }
        } else {
            let order = if hint == "string" { [names::TO_STRING, names::VALUE_OF] } else { [names::VALUE_OF, names::TO_STRING] };
            for n in order {
                let f = self.get_atom(v, n)?;
                if self.is_callable(&f) {
                    let r = self.call(&f, v.clone(), Vec::new())?;
                    if !matches!(r, Value::Obj(_)) {
                        return Ok(r);
                    }
                }
            }
        }
        Err(self.type_error("cannot convert object to primitive value"))
    }
    pub fn to_string(&mut self, v: &Value) -> R<JsStr> {
        Ok(match v {
            Value::Str(s) => s.clone(),
            Value::Num(n) => {
                let i = *n as i32;
                if i as f64 == *n { JsStr::from_string(alloc::format!("{i}")) } else { JsStr::from_string(num_to_string(*n)) }
            }
            Value::Bool(b) => JsStr::from(if *b { "true" } else { "false" }),
            Value::Null => JsStr::from("null"),
            Value::BigInt(b) => JsStr::from_string(b.to_text(10)),
            Value::Sym(_) => return Err(self.type_error("cannot convert a Symbol value to a string")),
            Value::Obj(_) => {
                let p = self.to_primitive(v, "string")?;
                self.to_string(&p)?
            }
            _ => JsStr::from("undefined"),
        })
    }
    pub fn to_number(&mut self, v: &Value) -> R<f64> {
        Ok(match v {
            Value::Num(n) => *n,
            Value::Str(s) => str_to_num(s),
            Value::Bool(b) => *b as u8 as f64,
            Value::Null => 0.0,
            Value::Sym(_) => return Err(self.type_error("cannot convert a Symbol value to a number")),
            Value::BigInt(_) => return Err(self.type_error("cannot convert a BigInt value to a number")),
            Value::Obj(_) => {
                let p = self.to_primitive(v, "number")?;
                self.to_number(&p)?
            }
            _ => f64::NAN,
        })
    }
    /// ToNumeric: a number or a BigInt.
    pub fn to_numeric(&mut self, v: &Value) -> Res {
        let p = self.to_primitive(v, "number")?;
        match p {
            Value::Num(_) | Value::BigInt(_) => Ok(p),
            p => Ok(Value::Num(self.to_number(&p)?)),
        }
    }
    /// ToIntegerOrInfinity.
    pub fn to_int(&mut self, v: &Value) -> R<f64> {
        let n = self.to_number(v)?;
        Ok(if n.is_nan() { 0.0 } else { trunc(n) + 0.0 })
    }
    /// ToLength.
    pub fn to_length(&mut self, v: &Value) -> R<usize> {
        Ok(self.to_int(v)?.clamp(0.0, 9007199254740991.0) as usize)
    }
    pub fn to_object(&mut self, v: &Value) -> R<ObjId> {
        let Some(p) = self.proto_of_value(v) else { return Err(self.type_error("cannot convert undefined or null to object")) };
        if let Value::Obj(o) = v {
            self.renew(*o);
            return Ok(*o);
        }
        self.alloc(Kind::Prim(v.clone()), Some(p))
    }

    /// The length of an array or array-like object.
    pub fn length_of(&mut self, v: &Value) -> R<usize> {
        if let Value::Obj(o) = v
            && let Kind::Array(a) = &self.heap.get(*o).kind
        {
            return Ok(a.len());
        }
        let n = self.get_atom(v, names::LENGTH)?;
        self.to_length(&n)
    }
    /// The elements of an array or array-like object.
    pub fn array_like(&mut self, v: &Value) -> R<Vec<Value>> {
        let Value::Obj(o) = v else { return Err(self.type_error("expected an array-like object")) };
        if let Kind::Array(a) = &self.heap.get(*o).kind
            && !a.iter().any(|x| matches!(x, Value::Empty))
        {
            return Ok(a.clone());
        }
        let n = self.length_of(v)?;
        if n > MAX_ARRAY {
            return Err(self.range_error("invalid array length"));
        }
        let mut out = Vec::new();
        for i in 0..n {
            let k = PropKey::index(i).unwrap_or(PropKey::atom(names::EMPTY));
            out.push(self.get_key(v, k)?);
        }
        Ok(out)
    }

    /// IsArray (also through proxies).
    pub fn is_array(&mut self, v: &Value) -> R<bool> {
        let Value::Obj(mut o) = *v else { return Ok(false) };
        loop {
            match self.heap.get(o).kind {
                Kind::Array(_) | Kind::Stale(_) => return Ok(true),
                Kind::Proxy(_, NONE) => return Err(self.type_error("cannot use a proxy that has been revoked")),
                Kind::Proxy(t, _) => o = t,
                _ => return Ok(false),
            }
        }
    }
}
