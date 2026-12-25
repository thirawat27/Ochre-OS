//! ArrayBuffer, the typed arrays and DataView.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;

use crate::bigint::BigInt;
use crate::builtins::*;
use crate::heap::*;
use crate::interp::*;
use crate::names::sym;
use crate::value::*;

type R<T> = Result<T, Ctl>;

const KINDS: [(&str, Elem); 11] = [
    ("Int8Array", Elem::I8),
    ("Uint8Array", Elem::U8),
    ("Uint8ClampedArray", Elem::U8C),
    ("Int16Array", Elem::I16),
    ("Uint16Array", Elem::U16),
    ("Int32Array", Elem::I32),
    ("Uint32Array", Elem::U32),
    ("Float32Array", Elem::F32),
    ("Float64Array", Elem::F64),
    ("BigInt64Array", Elem::I64),
    ("BigUint64Array", Elem::U64),
];

impl Elem {
    pub fn size(self) -> usize {
        match self {
            Elem::I8 | Elem::U8 | Elem::U8C => 1,
            Elem::I16 | Elem::U16 => 2,
            Elem::I32 | Elem::U32 | Elem::F32 => 4,
            _ => 8,
        }
    }
    fn name(self) -> &'static str {
        KINDS.iter().find(|k| k.1 == self).map_or("", |k| k.0)
    }
    fn big(self) -> bool {
        matches!(self, Elem::I64 | Elem::U64)
    }
    /// The value of `size` bytes, lowest first.
    fn read(self, b: &[u8]) -> Value {
        let mut w = [0u8; 8];
        w[..b.len()].copy_from_slice(b);
        let u = u64::from_le_bytes(w);
        Value::Num(match self {
            Elem::I8 => u as i8 as f64,
            Elem::U8 | Elem::U8C => u as u8 as f64,
            Elem::I16 => u as i16 as f64,
            Elem::U16 => u as u16 as f64,
            Elem::I32 => u as i32 as f64,
            Elem::U32 => u as u32 as f64,
            Elem::F32 => f32::from_bits(u as u32) as f64,
            Elem::F64 => f64::from_bits(u),
            Elem::I64 => return Value::BigInt(Rc::new(BigInt::from_i64(u as i64))),
            Elem::U64 => return Value::BigInt(Rc::new(BigInt::from_u64(u))),
        })
    }
    /// The bytes of a converted value.
    fn bytes(self, v: &Value) -> [u8; 8] {
        let n = match v {
            Value::Num(n) => *n,
            Value::BigInt(b) => return b.to_u64().to_le_bytes(),
            _ => f64::NAN,
        };
        let u = match self {
            Elem::F64 => n.to_bits(),
            Elem::F32 => (n as f32).to_bits() as u64,
            Elem::U8C => {
                // Halves go to the even number.
                let c = if n.is_nan() { 0.0 } else { n.clamp(0.0, 255.0) };
                cmath::rint(c) as u64
            }
            _ => to_uint32(n) as u64,
        };
        u.to_le_bytes()
    }
}

impl Interp {
    /// What a value becomes before it is stored (this may run a script).
    fn element(&mut self, e: Elem, v: &Value) -> Res {
        if e.big() { Ok(Value::BigInt(self.to_bigint(v)?)) } else { Ok(Value::Num(self.to_number(v)?)) }
    }
    fn bytes_of(&self, buf: ObjId) -> &[u8] {
        match &self.obj(buf).kind {
            Kind::Buffer(b) => b,
            _ => &[],
        }
    }
    pub(crate) fn typed_get(&self, t: &Typed, i: usize) -> Option<Value> {
        if i >= t.len {
            return None;
        }
        let n = t.elem.size();
        self.bytes_of(t.buf).get(t.off + i * n..t.off + (i + 1) * n).map(|b| t.elem.read(b))
    }
    pub(crate) fn typed_set(&mut self, t: &Typed, i: usize, v: &Value) -> R<()> {
        let v = self.element(t.elem, v)?;
        let n = t.elem.size();
        if i < t.len
            && let Kind::Buffer(b) = &mut self.obj_mut(t.buf).kind
            && let Some(to) = b.get_mut(t.off + i * n..t.off + (i + 1) * n)
        {
            to.copy_from_slice(&t.elem.bytes(&v)[..n]);
        }
        Ok(())
    }
    fn new_buffer(&mut self, len: usize) -> R<ObjId> {
        if len > MAX_BYTES / 4 {
            return Err(self.range_error("array buffer allocation failed"));
        }
        self.charge(len)?;
        self.alloc(Kind::Buffer(vec![0; len]), Some(self.protos.buffer))
    }
    /// A `Uint8Array` with these bytes, for the embedding program.
    pub fn new_bytes(&mut self, b: Vec<u8>) -> Res {
        self.charge(b.len())?;
        let len = b.len();
        let buf = self.alloc(Kind::Buffer(b), Some(self.protos.buffer))?;
        let t = Typed { buf, elem: Elem::U8, off: 0, len, view: false };
        Ok(Value::Obj(self.alloc(Kind::Typed(Box::new(t)), Some(self.protos.typed[1]))?))
    }
    /// The bytes of an ArrayBuffer, typed array or DataView.
    pub fn byte_view(&self, v: &Value) -> Option<Vec<u8>> {
        match &self.obj(v.as_obj()?).kind {
            Kind::Buffer(b) => Some(b.clone()),
            Kind::Typed(t) => self.bytes_of(t.buf).get(t.off..t.off + t.len * if t.view { 1 } else { t.elem.size() }).map(|b| b.to_vec()),
            _ => None,
        }
    }
}

fn typed(it: &mut Interp, this: &Value) -> R<Typed> {
    if let Value::Obj(o) = this
        && let Kind::Typed(t) = &it.obj(*o).kind
        && !t.view
    {
        return Ok(**t);
    }
    Err(it.type_error("this is not a typed array"))
}

/// The memory of `(buffer, offset, length)` in elements of `size` bytes.
fn window(it: &mut Interp, buf: ObjId, off: &Value, len: &Value, size: usize) -> R<(usize, usize)> {
    let total = it.bytes_of(buf).len();
    let off = it.to_length(off)?;
    if !off.is_multiple_of(size) {
        return Err(it.range_error(&format!("start offset should be a multiple of {size}")));
    }
    let n = if matches!(len, Value::Undefined) {
        if off > total || !(total - off).is_multiple_of(size) {
            return Err(it.range_error("start offset or buffer length does not fit"));
        }
        (total - off) / size
    } else {
        it.to_length(len)?
    };
    match n.checked_mul(size).and_then(|b| b.checked_add(off)) {
        Some(end) if end <= total => Ok((off, n)),
        _ => Err(it.range_error("invalid typed array length")),
    }
}

fn make(it: &mut Interp, _: Value, mut a: Vec<Value>, nc: &NativeCall) -> Res {
    let i = if let Value::Num(i) = nc.data { i as usize } else { 0 };
    let elem = KINDS[i].1;
    it.need_new(nc, elem.name())?;
    let size = elem.size();
    let src = arg(&mut a, 0);
    let proto = it.protos.typed[i];
    let mut from = None;
    let t = match &src {
        Value::Obj(o) if matches!(it.obj(*o).kind, Kind::Buffer(_)) => {
            let (off, len) = window(it, *o, &arg(&mut a, 1), &arg(&mut a, 2), size)?;
            Typed { buf: *o, elem, off, len, view: false }
        }
        Value::Obj(_) => {
            let f = it.get_method(&src, PropKey::sym(sym::ITERATOR))?;
            let list = if f.is_some() { it.list_from(&src)? } else { it.array_like(&src)? };
            let buf = it.new_buffer(list.len() * size)?;
            let len = list.len();
            from = Some(list);
            Typed { buf, elem, off: 0, len, view: false }
        }
        v => {
            let len = it.to_int(v)?;
            if !(0.0..=(MAX_BYTES as f64)).contains(&len) {
                return Err(it.range_error("invalid typed array length"));
            }
            Typed { buf: it.new_buffer(len as usize * size)?, elem, off: 0, len: len as usize, view: false }
        }
    };
    for (i, x) in from.into_iter().flatten().enumerate() {
        it.typed_set(&t, i, &x)?;
    }
    it.instance(nc, Kind::Typed(Box::new(t)), proto)
}

pub fn install(it: &mut Interp) {
    let bp = it.protos.buffer;
    let c = it.class(
        "ArrayBuffer",
        1,
        |it, _, mut a, nc| {
            it.need_new(nc, "ArrayBuffer")?;
            let n = it.to_length(&arg(&mut a, 0))?;
            let b = it.new_buffer(n)?;
            if let Some(t) = &nc.new_target {
                let p = it.proto_from(t, it.protos.buffer)?;
                it.obj_mut(b).proto = Some(p);
            }
            Ok(Value::Obj(b))
        },
        bp,
    );
    it.method(c, "isView", 1, |it, _, mut a, _| Ok(Value::Bool(matches!(arg(&mut a, 0), Value::Obj(o) if matches!(it.obj(o).kind, Kind::Typed(_))))));
    fn buffer(it: &mut Interp, this: &Value) -> R<ObjId> {
        match this {
            Value::Obj(o) if matches!(it.obj(*o).kind, Kind::Buffer(_)) => Ok(*o),
            _ => Err(it.type_error("this is not an ArrayBuffer")),
        }
    }
    it.accessor(
        bp,
        "byteLength",
        |it, this, _, _| {
            let b = buffer(it, &this)?;
            Ok(Value::Num(it.bytes_of(b).len() as f64))
        },
        None,
    );
    it.method(bp, "slice", 2, |it, this, mut a, _| {
        let b = buffer(it, &this)?;
        let n = it.bytes_of(b).len();
        let s = rel(it, &arg(&mut a, 0), n, 0)?;
        let e = rel(it, &arg(&mut a, 1), n, n)?.max(s);
        let part = it.bytes_of(b)[s..e].to_vec();
        it.charge(part.len())?;
        Ok(Value::Obj(it.alloc(Kind::Buffer(part), Some(it.protos.buffer))?))
    });
    it.tag(bp, "ArrayBuffer");

    let tp = it.protos.typed_array;
    let Ok(base) = it.native("TypedArray", 0, |it, _, _, _| Err(it.type_error("abstract class TypedArray is not directly constructable")), undef()) else {
        return;
    };
    it.obj_mut(base).ctor = true;
    it.obj_mut(base).props.push(PropKey::atom(crate::names::PROTOTYPE), Value::Obj(tp), 0);
    it.define(tp, "constructor", Value::Obj(base));
    it.species(base);
    for (i, (n, e)) in KINDS.iter().enumerate() {
        let p = it.protos.typed[i];
        let c = it.class(n, 3, make, p);
        if let Kind::Native(_, d) = &mut it.obj_mut(c).kind {
            *d = Value::Num(i as f64);
        }
        it.obj_mut(c).proto = Some(base);
        for o in [c, p] {
            it.constant(o, "BYTES_PER_ELEMENT", Value::Num(e.size() as f64));
        }
    }
    it.accessor(tp, "buffer", |it, this, _, _| Ok(Value::Obj(typed(it, &this)?.buf)), None);
    it.accessor(tp, "byteOffset", |it, this, _, _| Ok(Value::Num(typed(it, &this)?.off as f64)), None);
    it.accessor(tp, "length", |it, this, _, _| Ok(Value::Num(typed(it, &this)?.len as f64)), None);
    it.accessor(
        tp,
        "byteLength",
        |it, this, _, _| {
            let t = typed(it, &this)?;
            Ok(Value::Num((t.len * t.elem.size()) as f64))
        },
        None,
    );
    let tag: NativeFn = |it, this, _, _| Ok(typed(it, &this).map_or(Value::Undefined, |t| Value::str(t.elem.name())));
    if let Ok(g) = it.native("get [Symbol.toStringTag]", 0, tag, undef()) {
        it.obj_mut(tp).props.set(PropKey::sym(sym::TO_STRING_TAG), Value::Accessor(g, NONE), CONF);
    }
    // These work on anything with a length.
    let ap = Value::Obj(it.protos.array);
    for n in ["join", "lastIndexOf", "at", "keys", "entries", "values", "reverse", "copyWithin", "toString"] {
        let f = it.get(&ap, n).unwrap_or_default();
        it.define(tp, n, f);
    }
    let v = it.get(&ap, "values").unwrap_or_default();
    it.define_key(tp, PropKey::sym(sym::ITERATOR), v);
    // Readers of streams look for the end of a line again and again.
    fn find(it: &mut Interp, this: &Value, mut a: Vec<Value>, same: fn(&Value, &Value) -> bool) -> R<Option<usize>> {
        let t = typed(it, this)?;
        let s = rel(it, &arg(&mut a, 1), t.len, 0)?;
        let x = arg(&mut a, 0);
        let at = match (t.elem, &x) {
            (Elem::U8, Value::Num(n)) => {
                let b = it.bytes_of(t.buf).get(t.off + s..t.off + t.len).unwrap_or(&[]);
                if (0.0..256.0).contains(n) && *n == f64::from(*n as u8) { b.iter().position(|c| *c == *n as u8) } else { None }
            }
            _ => (s..t.len).position(|i| it.typed_get(&t, i).is_some_and(|y| same(&y, &x))),
        };
        it.steps += at.unwrap_or(t.len - s) as u64 / 8;
        Ok(at.map(|i| i + s))
    }
    it.method(tp, "indexOf", 1, |it, this, a, _| Ok(Value::Num(find(it, &this, a, Value::strict_eq)?.map_or(-1.0, |i| i as f64))));
    it.method(tp, "includes", 1, |it, this, a, _| Ok(Value::Bool(find(it, &this, a, Value::same_value_zero)?.is_some())));
    it.method(tp, "fill", 1, |it, this, mut a, _| {
        let t = typed(it, &this)?;
        let v = it.element(t.elem, &arg(&mut a, 0))?;
        let s = rel(it, &arg(&mut a, 1), t.len, 0)?;
        let e = rel(it, &arg(&mut a, 2), t.len, t.len)?;
        for i in s..e {
            it.typed_set(&t, i, &v)?;
        }
        it.steps += t.len as u64 / 8;
        Ok(this)
    });
    it.method(tp, "set", 1, |it, this, mut a, _| {
        let t = typed(it, &this)?;
        let src = arg(&mut a, 0);
        let at = it.to_int(&arg(&mut a, 1))?;
        let list = it.array_like(&src)?;
        if at < 0.0 || at + list.len() as f64 > t.len as f64 {
            return Err(it.range_error("offset is out of bounds"));
        }
        for (i, x) in list.iter().enumerate() {
            it.typed_set(&t, at as usize + i, x)?;
        }
        it.steps += list.len() as u64 / 8;
        Ok(undef())
    });
    it.method(tp, "subarray", 2, |it, this, mut a, _| {
        let t = typed(it, &this)?;
        let s = rel(it, &arg(&mut a, 0), t.len, 0)?;
        let e = rel(it, &arg(&mut a, 1), t.len, t.len)?.max(s);
        let n = Typed { off: t.off + s * t.elem.size(), len: e - s, ..t };
        let p = this.as_obj().and_then(|o| it.obj(o).proto);
        Ok(Value::Obj(it.alloc(Kind::Typed(Box::new(n)), p)?))
    });
    it.method(tp, "slice", 2, |it, this, mut a, _| {
        let t = typed(it, &this)?;
        let s = rel(it, &arg(&mut a, 0), t.len, 0)?;
        let e = rel(it, &arg(&mut a, 1), t.len, t.len)?.max(s);
        let n = t.elem.size();
        let part = it.bytes_of(t.buf)[t.off + s * n..t.off + e * n].to_vec();
        it.charge(part.len())?;
        let buf = it.alloc(Kind::Buffer(part), Some(it.protos.buffer))?;
        let p = this.as_obj().and_then(|o| it.obj(o).proto);
        Ok(Value::Obj(it.alloc(Kind::Typed(Box::new(Typed { buf, off: 0, len: e - s, ..t })), p)?))
    });

    let vp = it.protos.data_view;
    it.class(
        "DataView",
        1,
        |it, _, mut a, nc| {
            it.need_new(nc, "DataView")?;
            let buf = match arg(&mut a, 0) {
                Value::Obj(o) if matches!(it.obj(o).kind, Kind::Buffer(_)) => o,
                _ => return Err(it.type_error("first argument to DataView constructor must be an ArrayBuffer")),
            };
            let (off, len) = window(it, buf, &arg(&mut a, 1), &arg(&mut a, 2), 1)?;
            it.instance(nc, Kind::Typed(Box::new(Typed { buf, elem: Elem::U8, off, len, view: true })), it.protos.data_view)
        },
        vp,
    );
    it.tag(vp, "DataView");
    fn view(it: &mut Interp, this: &Value) -> R<Typed> {
        if let Value::Obj(o) = this
            && let Kind::Typed(t) = &it.obj(*o).kind
            && t.view
        {
            return Ok(**t);
        }
        Err(it.type_error("this is not a DataView"))
    }
    it.accessor(vp, "buffer", |it, this, _, _| Ok(Value::Obj(view(it, &this)?.buf)), None);
    it.accessor(vp, "byteOffset", |it, this, _, _| Ok(Value::Num(view(it, &this)?.off as f64)), None);
    it.accessor(vp, "byteLength", |it, this, _, _| Ok(Value::Num(view(it, &this)?.len as f64)), None);
    fn place(it: &mut Interp, t: &Typed, at: &Value, n: usize) -> R<usize> {
        let i = it.to_int(at)?;
        if i < 0.0 || i + n as f64 > t.len as f64 {
            return Err(it.range_error("offset is outside the bounds of the DataView"));
        }
        Ok(t.off + i as usize)
    }
    let get: NativeFn = |it, this, mut a, nc| {
        let e = KINDS[if let Value::Num(i) = nc.data { i as usize } else { 0 }].1;
        let t = view(it, &this)?;
        let n = e.size();
        let at = place(it, &t, &arg(&mut a, 0), n)?;
        let mut b = it.bytes_of(t.buf)[at..at + n].to_vec();
        if !arg(&mut a, 1).truthy() {
            b.reverse();
        }
        Ok(e.read(&b))
    };
    let set: NativeFn = |it, this, mut a, nc| {
        let e = KINDS[if let Value::Num(i) = nc.data { i as usize } else { 0 }].1;
        let t = view(it, &this)?;
        let n = e.size();
        let v = it.element(e, &arg(&mut a, 1))?;
        let at = place(it, &t, &arg(&mut a, 0), n)?;
        let mut b = e.bytes(&v)[..n].to_vec();
        if !arg(&mut a, 2).truthy() {
            b.reverse();
        }
        if let Kind::Buffer(to) = &mut it.obj_mut(t.buf).kind {
            to[at..at + n].copy_from_slice(&b);
        }
        Ok(undef())
    };
    for (i, (n, e)) in KINDS.iter().enumerate() {
        if *e == Elem::U8C {
            continue;
        }
        let short = n.trim_end_matches("Array");
        for (verb, len, f) in [("get", 1, get), ("set", 2, set)] {
            let name = format!("{verb}{short}");
            if let Ok(f) = it.native(&name, len, f, Value::Num(i as f64)) {
                it.define(vp, &name, Value::Obj(f));
            }
        }
    }
}
