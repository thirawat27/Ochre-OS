//! Array methods that do not call back into scripts (the others are in
//! `prelude.js`).

use alloc::vec;
use alloc::vec::Vec;

use crate::builtins::*;
use crate::heap::*;
use crate::interp::*;
use crate::names::{self, sym};
use crate::value::*;

type R<T> = Result<T, Ctl>;

/// The elements of an array that may be worked on directly.
fn dense<'a>(it: &'a mut Interp, v: &Value) -> Option<&'a mut Vec<Value>> {
    it.renew(v.as_obj()?);
    let o = it.obj_mut(v.as_obj()?);
    match &mut o.kind {
        Kind::Array(a) if o.locked == 0 && o.extensible => Some(a),
        _ => None,
    }
}

/// The elements of `this` (holes stay holes).
fn elements(it: &mut Interp, this: &Value) -> R<Vec<Value>> {
    let o = it.to_object(this)?;
    if let Kind::Array(a) = &it.obj(o).kind {
        let a = a.clone();
        it.steps += a.len() as u64 / 8;
        return Ok(a);
    }
    let v = Value::Obj(o);
    let n = it.length_of(&v)?;
    if n > MAX_ARRAY {
        return Err(it.range_error("invalid array length"));
    }
    let mut out = Vec::new();
    for i in 0..n {
        let Some(k) = PropKey::index(i) else { break };
        out.push(if it.has(o, k)? { it.get_key(&v, k)? } else { Value::Empty });
    }
    it.steps += n as u64;
    it.check_steps()?;
    Ok(out)
}
/// Write back what a method made of the elements of `this`.
fn store(it: &mut Interp, this: &Value, v: Vec<Value>) -> R<()> {
    if v.len() > MAX_ARRAY {
        return Err(it.range_error("invalid array length"));
    }
    if let Some(a) = dense(it, this) {
        *a = v;
        return Ok(());
    }
    let o = it.to_object(this)?;
    let old = it.length_of(this)?.min(MAX_ARRAY);
    let n = v.len();
    for (i, x) in v.into_iter().enumerate() {
        let Some(k) = PropKey::index(i) else { break };
        match x {
            Value::Empty => {
                it.delete_key(o, k)?;
            }
            x => it.set_key(this, k, x, true)?,
        }
    }
    for i in n..old {
        if let Some(k) = PropKey::index(i) {
            it.delete_key(o, k)?;
        }
    }
    if matches!(it.obj(o).kind, Kind::Typed(_)) {
        return Ok(());
    }
    it.set_key(this, PropKey::atom(names::LENGTH), Value::Num(n as f64), true)
}

/// Text of the elements with a separator; an array inside itself is empty.
fn join(it: &mut Interp, this: &Value, sep: &JsStr) -> Res {
    it.deep()?;
    let o = it.to_object(this)?;
    if it.joining.contains(&o) {
        return Ok(Value::str(""));
    }
    it.joining.push(o);
    let r = join_inner(it, this, sep);
    it.joining.pop();
    r
}
fn join_inner(it: &mut Interp, this: &Value, sep: &JsStr) -> Res {
    let mut out = StrBuf::default();
    for (i, v) in elements(it, this)?.into_iter().enumerate() {
        if i > 0 {
            out.push(sep);
        }
        if !matches!(v, Value::Undefined | Value::Null | Value::Empty) {
            let s = it.to_string(&v)?;
            out.push(&s);
        }
        if out.len() > MAX_STRING {
            return Err(it.range_error("invalid string length"));
        }
    }
    Ok(Value::Str(out.finish()))
}

pub fn install(it: &mut Interp) {
    let ap = it.protos.array;
    let c = it.class(
        "Array",
        1,
        |it, _, a, nc| {
            let v = match a.first() {
                Some(Value::Num(n)) if a.len() == 1 => {
                    if to_uint32(*n) as f64 != *n || *n as usize > MAX_ARRAY {
                        return Err(it.range_error("invalid array length"));
                    }
                    it.charge(*n as usize * 16)?;
                    vec![Value::Empty; *n as usize]
                }
                _ => a,
            };
            it.instance(nc, Kind::Array(v), it.protos.array)
        },
        ap,
    );
    it.lib[LIB_ARRAY] = Value::Obj(c);
    it.species(c);
    it.method(c, "isArray", 1, |it, _, mut a, _| Ok(Value::Bool(it.is_array(&arg(&mut a, 0))?)));
    it.method(c, "of", 0, |it, this, a, _| {
        if it.is_ctor(&this) && !matches!((&this, &it.lib[LIB_ARRAY]), (Value::Obj(a), Value::Obj(b)) if a == b) {
            let o = it.construct(&this, vec![Value::Num(a.len() as f64)], None)?;
            store(it, &o, a)?;
            return Ok(o);
        }
        it.new_array(a)
    });
    it.method(ap, "push", 1, |it, this, a, _| {
        if let Some(v) = dense(it, &this) {
            let n = v.len();
            if n + a.len() > MAX_ARRAY {
                return Err(it.range_error("invalid array length"));
            }
            let full = n > 1024 && v.len() == v.capacity();
            v.extend(a);
            let len = v.len();
            if full {
                it.charge(n * 16)?;
            }
            return Ok(Value::Num(len as f64));
        }
        let mut n = it.length_of(&this)?;
        for x in a {
            let k = it.to_key(&Value::Num(n as f64))?;
            it.set_key(&this, k, x, true)?;
            n += 1;
        }
        it.set_key(&this, PropKey::atom(names::LENGTH), Value::Num(n as f64), true)?;
        Ok(Value::Num(n as f64))
    });
    it.method(ap, "pop", 0, |it, this, _, _| {
        if let Some(v) = dense(it, &this) {
            return Ok(v.pop().unwrap_or_default().unhole());
        }
        let mut v = elements(it, &this)?;
        let x = v.pop().unwrap_or_default();
        store(it, &this, v)?;
        Ok(x.unhole())
    });
    it.method(ap, "shift", 0, |it, this, _, _| {
        if let Some(v) = dense(it, &this) {
            let x = if v.is_empty() { Value::Undefined } else { v.remove(0) };
            // Moving many elements is not free.
            let n = v.len();
            it.steps += n as u64 / 64;
            it.check_steps()?;
            return Ok(x.unhole());
        }
        let mut v = elements(it, &this)?;
        let x = if v.is_empty() { Value::Undefined } else { v.remove(0) };
        store(it, &this, v)?;
        Ok(x.unhole())
    });
    it.method(ap, "unshift", 1, |it, this, a, _| {
        let mut v = elements(it, &this)?;
        v.splice(0..0, a);
        let n = v.len();
        store(it, &this, v)?;
        Ok(Value::Num(n as f64))
    });
    it.method(ap, "slice", 2, |it, this, mut a, _| {
        let v = elements(it, &this)?;
        let s = rel(it, &arg(&mut a, 0), v.len(), 0)?;
        let e = rel(it, &arg(&mut a, 1), v.len(), v.len())?;
        it.new_array(v.get(s..e.max(s)).unwrap_or(&[]).to_vec())
    });
    it.method(ap, "splice", 2, |it, this, mut a, _| {
        let mut v = elements(it, &this)?;
        let s = rel(it, &arg(&mut a, 0), v.len(), 0)?;
        let n = match a.len() {
            0 => 0,
            1 => v.len() - s,
            _ => it.to_int(&arg(&mut a, 1))?.clamp(0.0, (v.len() - s) as f64) as usize,
        };
        let out = v.splice(s..s + n, a.into_iter().skip(2)).collect();
        store(it, &this, v)?;
        it.new_array(out)
    });
    it.method(ap, "concat", 1, |it, this, a, _| {
        let mut out = Vec::new();
        for x in core::iter::once(Value::Obj(it.to_object(&this)?)).chain(a) {
            let mut spread = it.is_array(&x)?;
            if matches!(x, Value::Obj(_)) {
                let s = it.get_sym(&x, sym::SPREADABLE)?;
                if !matches!(s, Value::Undefined) {
                    spread = s.truthy();
                }
            }
            if spread {
                out.extend(elements(it, &x)?);
            } else {
                out.push(x);
            }
            if out.len() > MAX_ARRAY {
                return Err(it.range_error("invalid array length"));
            }
        }
        it.new_array(out)
    });
    it.method(ap, "join", 1, |it, this, mut a, _| {
        let sep = match arg(&mut a, 0) {
            Value::Undefined => JsStr::from(","),
            v => it.to_string(&v)?,
        };
        join(it, &this, &sep)
    });
    it.method(ap, "toString", 0, |it, this, _, _| join(it, &this, &JsStr::from(",")));
    it.method(ap, "reverse", 0, |it, this, _, _| {
        let mut v = elements(it, &this)?;
        v.reverse();
        store(it, &this, v)?;
        Ok(this)
    });
    it.method(ap, "indexOf", 1, |it, this, mut a, _| {
        // Whoever goes on from the last place does not pay for all that is before and after.
        if let Value::Obj(o) = this
            && let Kind::Array(v) = &it.obj(o).kind
        {
            let n = v.len();
            let s = rel(it, &arg(&mut a, 1), n, 0)?;
            let x = arg(&mut a, 0);
            let Kind::Array(v) = &it.obj(o).kind else { return Ok(Value::Num(-1.0)) };
            let at = v.iter().take(n).skip(s).position(|y| y.strict_eq(&x));
            it.steps += at.unwrap_or(n - s) as u64 / 8;
            return Ok(Value::Num(at.map_or(-1.0, |i| (i + s) as f64)));
        }
        let v = elements(it, &this)?;
        let s = rel(it, &arg(&mut a, 1), v.len(), 0)?;
        let x = arg(&mut a, 0);
        Ok(Value::Num(v.iter().skip(s).position(|y| y.strict_eq(&x)).map_or(-1.0, |i| (i + s) as f64)))
    });
    it.method(ap, "lastIndexOf", 1, |it, this, mut a, _| {
        let v = elements(it, &this)?;
        let end = match a.get(1).cloned() {
            None => v.len(),
            Some(e) => {
                let e = it.to_int(&e)?;
                if e < 0.0 { (v.len() as f64 + e + 1.0).max(0.0) as usize } else { (e as usize).saturating_add(1).min(v.len()) }
            }
        };
        let x = arg(&mut a, 0);
        Ok(Value::Num(v[..end].iter().rposition(|y| y.strict_eq(&x)).map_or(-1.0, |i| i as f64)))
    });
    it.method(ap, "includes", 1, |it, this, mut a, _| {
        let v = elements(it, &this)?;
        let s = rel(it, &arg(&mut a, 1), v.len(), 0)?;
        let x = arg(&mut a, 0);
        Ok(Value::Bool(v.into_iter().skip(s).any(|y| y.unhole().same_value_zero(&x))))
    });
    it.method(ap, "fill", 1, |it, this, mut a, _| {
        let mut v = elements(it, &this)?;
        let s = rel(it, &arg(&mut a, 1), v.len(), 0)?;
        let e = rel(it, &arg(&mut a, 2), v.len(), v.len())?;
        if s < e {
            v[s..e].fill(arg(&mut a, 0));
        }
        store(it, &this, v)?;
        Ok(this)
    });
    it.method(ap, "at", 1, |it, this, mut a, _| {
        let n = it.length_of(&this)? as f64;
        let i = it.to_int(&arg(&mut a, 0))?;
        let i = if i < 0.0 { n + i } else { i };
        if !(0.0..n).contains(&i) {
            return Ok(Value::Undefined);
        }
        let k = it.to_key(&Value::Num(i))?;
        it.get_key(&this, k)
    });
    it.method(ap, "copyWithin", 2, |it, this, mut a, _| {
        let mut v = elements(it, &this)?;
        let n = v.len();
        let to = rel(it, &arg(&mut a, 0), n, 0)?;
        let s = rel(it, &arg(&mut a, 1), n, 0)?;
        let e = rel(it, &arg(&mut a, 2), n, n)?;
        let part = v.get(s..e.max(s)).unwrap_or(&[]).to_vec();
        for (i, x) in part.into_iter().enumerate().take(n - to) {
            v[to + i] = x;
        }
        store(it, &this, v)?;
        Ok(this)
    });
    for (n, w) in [("keys", IterWhat::Keys), ("entries", IterWhat::Entries), ("values", IterWhat::Values)] {
        let f: NativeFn = match w {
            IterWhat::Keys => |it, this, _, _| {
                let o = it.to_object(&this)?;
                it.new_iter(Value::Obj(o), IterWhat::Keys)
            },
            IterWhat::Entries => |it, this, _, _| {
                let o = it.to_object(&this)?;
                it.new_iter(Value::Obj(o), IterWhat::Entries)
            },
            IterWhat::Values => |it, this, _, _| {
                let o = it.to_object(&this)?;
                it.new_iter(Value::Obj(o), IterWhat::Values)
            },
        };
        it.method(ap, n, 0, f);
    }
    let values = it.get(&Value::Obj(ap), "values").unwrap_or_default();
    it.lib[LIB_VALUES] = values.clone();
    it.define_key(ap, PropKey::sym(sym::ITERATOR), values);
}
