//! Map, Set and their weak forms.

use alloc::boxed::Box;
use alloc::format;

use crate::builtins::*;
use crate::heap::*;
use crate::interp::*;
use crate::names::sym;
use crate::value::*;

type R<T> = Result<T, Ctl>;

#[derive(Clone, Copy, PartialEq)]
enum What {
    Map,
    Set,
    WeakMap,
    WeakSet,
}

fn data<'a>(it: &'a mut Interp, this: &Value, w: What) -> R<&'a mut MapData> {
    let ok = matches!(
        (this.as_obj().map(|o| &it.obj(o).kind), w),
        (Some(Kind::Map(_)), What::Map) | (Some(Kind::Set(_)), What::Set) | (Some(Kind::WeakMap(_)), What::WeakMap) | (Some(Kind::WeakSet(_)), What::WeakSet)
    );
    if !ok {
        let n = match w {
            What::Map => "Map",
            What::Set => "Set",
            What::WeakMap => "WeakMap",
            What::WeakSet => "WeakSet",
        };
        return Err(it.type_error(&format!("this is not a {n}")));
    }
    match &mut it.obj_mut(this.as_obj().unwrap_or(0)).kind {
        Kind::Map(m) | Kind::Set(m) | Kind::WeakMap(m) | Kind::WeakSet(m) => Ok(m),
        _ => Err(Ctl::Halt("not a collection")),
    }
}

/// `new Map(entries)` and the like: goes through the `set` or `add` of a derived class.
fn fill(it: &mut Interp, o: &Value, from: &Value, w: What) -> R<()> {
    if from.is_nullish() {
        return Ok(());
    }
    let map = matches!(w, What::Map | What::WeakMap);
    let add = it.get(o, if map { "set" } else { "add" })?;
    it.callable(&add, "collection")?;
    let plain = matches!(&add, Value::Obj(f) if matches!(it.obj(*f).kind, Kind::Native(..))) && matches!(w, What::Map | What::Set);
    it.iterate(from, &mut |it, e| {
        let args = if map {
            if !matches!(e, Value::Obj(_)) {
                return Err(it.type_error("iterator value is not an entry object"));
            }
            alloc::vec![it.get(&e, "0")?, it.get(&e, "1")?]
        } else {
            alloc::vec![e]
        };
        if plain {
            let mut a = args;
            let k = arg(&mut a, 0);
            let v = if map { arg(&mut a, 1) } else { k.clone() };
            data(it, o, w)?.set(k, v);
            return it.charge(40);
        }
        it.call(&add, o.clone(), args).map(|_| ())
    })
}

fn weak_key(it: &mut Interp, k: &Value) -> R<()> {
    if matches!(k, Value::Obj(_)) { Ok(()) } else { Err(it.type_error("invalid value used as a weak key")) }
}

macro_rules! common {
    ($it:expr, $p:expr, $w:expr) => {
        $it.method($p, "has", 1, |it, this, mut a, _| {
            let k = arg(&mut a, 0);
            Ok(Value::Bool(data(it, &this, $w)?.find(&k).is_some()))
        });
        $it.method($p, "delete", 1, |it, this, mut a, _| {
            let k = arg(&mut a, 0);
            Ok(Value::Bool(data(it, &this, $w)?.remove(&k)))
        });
    };
}
macro_rules! strong {
    ($it:expr, $p:expr, $w:expr, $($n:expr => $i:expr),*) => {
        $it.method($p, "clear", 0, |it, this, _, _| {
            data(it, &this, $w)?.clear();
            Ok(undef())
        });
        $it.accessor($p, "size", |it, this, _, _| Ok(Value::Num(data(it, &this, $w)?.live as f64)), None);
        $($it.method($p, $n, 0, |it, this, _, _| {
            data(it, &this, $w)?;
            it.new_iter(this, $i)
        });)*
    };
}
macro_rules! ctor {
    ($it:expr, $n:expr, $w:expr, $k:ident, $p:ident) => {
        $it.class(
            $n,
            0,
            |it, _, mut a, nc| {
                it.need_new(nc, $n)?;
                let o = it.instance(nc, Kind::$k(Box::default()), it.protos.$p)?;
                fill(it, &o, &arg(&mut a, 0), $w)?;
                Ok(o)
            },
            $it.protos.$p,
        )
    };
}

pub fn install(it: &mut Interp) {
    let (mp, sp, wm, ws, wr) = (it.protos.map, it.protos.set, it.protos.weak_map, it.protos.weak_set, it.protos.weak_ref);
    let c = ctor!(it, "Map", What::Map, Map, map);
    it.species(c);
    let c = ctor!(it, "Set", What::Set, Set, set);
    it.species(c);
    ctor!(it, "WeakMap", What::WeakMap, WeakMap, weak_map);
    ctor!(it, "WeakSet", What::WeakSet, WeakSet, weak_set);
    for (p, n) in [(mp, "Map"), (sp, "Set"), (wm, "WeakMap"), (ws, "WeakSet"), (wr, "WeakRef")] {
        it.tag(p, n);
    }
    common!(it, mp, What::Map);
    common!(it, sp, What::Set);
    common!(it, wm, What::WeakMap);
    common!(it, ws, What::WeakSet);
    strong!(it, mp, What::Map, "keys" => IterWhat::Keys, "values" => IterWhat::Values, "entries" => IterWhat::Entries);
    strong!(it, sp, What::Set, "values" => IterWhat::Values, "entries" => IterWhat::Entries);
    for (p, from, to) in [(mp, "entries", None), (sp, "values", Some("keys"))] {
        let f = it.get(&Value::Obj(p), from).unwrap_or_default();
        it.define_key(p, PropKey::sym(sym::ITERATOR), f.clone());
        if let Some(n) = to {
            it.define(p, n, f);
        }
    }
    it.method(mp, "get", 1, |it, this, mut a, _| {
        let k = arg(&mut a, 0);
        Ok(data(it, &this, What::Map)?.get(&k).cloned().unwrap_or_default())
    });
    it.method(mp, "set", 2, |it, this, mut a, _| {
        let (k, v) = (arg(&mut a, 0), arg(&mut a, 1));
        data(it, &this, What::Map)?.set(k, v);
        it.charge(40)?;
        Ok(this)
    });
    it.method(sp, "add", 1, |it, this, mut a, _| {
        let k = arg(&mut a, 0);
        // The value is kept twice so that `entries` gives pairs.
        let v = if matches!(k, Value::Num(n) if n == 0.0) { Value::Num(0.0) } else { k };
        data(it, &this, What::Set)?.set(v.clone(), v);
        it.charge(40)?;
        Ok(this)
    });
    it.method(wm, "get", 1, |it, this, mut a, _| {
        let k = arg(&mut a, 0);
        Ok(data(it, &this, What::WeakMap)?.get(&k).cloned().unwrap_or_default())
    });
    it.method(wm, "set", 2, |it, this, mut a, _| {
        let (k, v) = (arg(&mut a, 0), arg(&mut a, 1));
        weak_key(it, &k)?;
        data(it, &this, What::WeakMap)?.set(k, v);
        it.charge(40)?;
        Ok(this)
    });
    it.method(ws, "add", 1, |it, this, mut a, _| {
        let k = arg(&mut a, 0);
        weak_key(it, &k)?;
        data(it, &this, What::WeakSet)?.set(k, undef());
        it.charge(40)?;
        Ok(this)
    });
    it.class(
        "WeakRef",
        1,
        |it, _, mut a, nc| {
            it.need_new(nc, "WeakRef")?;
            let t = arg(&mut a, 0);
            weak_key(it, &t)?;
            it.instance(nc, Kind::WeakRef(t.as_obj().unwrap_or(NONE)), it.protos.weak_ref)
        },
        wr,
    );
    it.method(wr, "deref", 0, |it, this, _, _| match this.as_obj().map(|o| &it.obj(o).kind) {
        Some(Kind::WeakRef(NONE)) => Ok(undef()),
        Some(Kind::WeakRef(o)) => Ok(Value::Obj(*o)),
        _ => Err(it.type_error("this is not a WeakRef")),
    });
    // Callbacks of a FinalizationRegistry may come late or never: here never.
    let fp = it.start_object();
    it.class(
        "FinalizationRegistry",
        1,
        |it, _, mut a, nc| {
            it.need_new(nc, "FinalizationRegistry")?;
            it.callable(&arg(&mut a, 0), "FinalizationRegistry")?;
            let p = it.get(&Value::Obj(nc.callee), "prototype")?;
            it.instance(nc, Kind::Ordinary, p.as_obj().unwrap_or(it.protos.object))
        },
        fp,
    );
    it.method(fp, "register", 2, |_, _, _, _| Ok(undef()));
    it.method(fp, "unregister", 1, |_, _, _, _| Ok(Value::Bool(false)));
    it.tag(fp, "FinalizationRegistry");
}
