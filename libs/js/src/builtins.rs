//! The standard library, first part: Object, Function, Symbol, errors,
//! Reflect, Proxy, Promise, generators, console, timers and the global
//! functions. What calls back into scripts is mostly written in JavaScript
//! (`prelude.js`), so that such calls do not nest native code.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::heap::*;
use crate::interp::*;
use crate::names::{self, sym};
use crate::object::Desc;
use crate::parser::Goal;
use crate::value::*;

type R<T> = Result<T, Ctl>;

pub fn pow(x: f64, y: f64) -> f64 {
    if y.is_nan() || ((x == 1.0 || x == -1.0) && y.is_infinite()) {
        return f64::NAN;
    }
    cmath::pow(x, y)
}

/// A relative index (negative counts from the end) clamped to 0..=len.
pub fn rel(it: &mut Interp, v: &Value, len: usize, default: usize) -> R<usize> {
    if matches!(v, Value::Undefined) {
        return Ok(default);
    }
    let x = it.to_int(v)?;
    Ok(if x < 0.0 { (len as f64 + x).max(0.0) as usize } else { x.min(len as f64) as usize })
}

pub fn undef() -> Value {
    Value::Undefined
}

impl Interp {
    pub(crate) fn start_object(&mut self) -> ObjId {
        self.heap.alloc(Kind::Ordinary, Some(self.protos.object))
    }
    /// A constructor function with its prototype object.
    pub(crate) fn class(&mut self, name: &str, len: usize, f: NativeFn, proto: ObjId) -> ObjId {
        let Ok(c) = self.native(name, len, f, Value::Undefined) else { return self.protos.function };
        self.obj_mut(c).ctor = true;
        self.obj_mut(c).props.push(PropKey::atom(names::PROTOTYPE), Value::Obj(proto), 0);
        self.define_key(proto, PropKey::atom(names::CONSTRUCTOR), Value::Obj(c));
        let g = self.global;
        self.define(g, name, Value::Obj(c));
        c
    }
    /// `Symbol.toStringTag` of a prototype.
    pub(crate) fn tag(&mut self, on: ObjId, name: &str) {
        self.obj_mut(on).props.set(PropKey::sym(sym::TO_STRING_TAG), Value::str(name), CONF);
    }
    pub(crate) fn constant(&mut self, on: ObjId, name: &str, v: Value) {
        let k = self.key_of(name);
        self.obj_mut(on).props.set(k, v, 0);
    }
    /// `static get [Symbol.species]() { return this }`.
    pub(crate) fn species(&mut self, c: ObjId) {
        if let Ok(g) = self.native("get [Symbol.species]", 0, |_, this, _, _| Ok(this), Value::Undefined) {
            self.obj_mut(c).props.set(PropKey::sym(sym::SPECIES), Value::Accessor(g, NONE), CONF);
        }
    }
    /// The object a native constructor makes.
    pub(crate) fn instance(&mut self, nc: &NativeCall, kind: Kind, default: ObjId) -> Res {
        let p = match &nc.new_target {
            Some(t) => self.proto_from(t, default)?,
            None => default,
        };
        Ok(Value::Obj(self.alloc(kind, Some(p))?))
    }
    pub(crate) fn need_new(&mut self, nc: &NativeCall, name: &str) -> R<()> {
        if nc.is_new { Ok(()) } else { Err(self.type_error(&format!("constructor {name} requires 'new'"))) }
    }
    pub(crate) fn callable(&mut self, f: &Value, what: &str) -> R<()> {
        if self.is_callable(f) { Ok(()) } else { Err(self.type_error(&format!("{what}: callback is not a function"))) }
    }
    fn global_fn(&mut self, name: &str, len: usize, f: NativeFn) {
        let g = self.global;
        self.method(g, name, len, f);
    }
    fn this_obj(&mut self, v: &Value, what: &str) -> R<ObjId> {
        match v {
            Value::Obj(o) => Ok(*o),
            _ => Err(self.type_error(&format!("{what} called on non-object"))),
        }
    }
}

const PRELUDE: &str = include_str!("prelude.js");
const INTL: &str = include_str!("intl.js");

/// `Intl` and the methods that use it are compiled when first asked for.
fn intl(it: &mut Interp) -> Res {
    if matches!(it.lib[LIB_INTL], Value::Undefined) {
        let h = it.start_object();
        it.method(h, "parts", 2, |it, _, mut a, _| {
            let (t, minutes) = (it.to_number(&arg(&mut a, 0))?, it.to_number(&arg(&mut a, 1))?);
            let p = crate::date::date_parts(t + minutes * 60_000.0);
            it.new_array(p.iter().map(|x| Value::Num(*x as f64)).collect())
        });
        it.method(h, "zone", 0, |it, _, _, _| Ok(Value::Num(it.tz_minutes as f64)));
        it.method(h, "fixed", 3, crate::number::fixed);
        it.method(h, "compare", 2, |_, _, mut a, _| match (arg(&mut a, 0), arg(&mut a, 1)) {
            (Value::Str(a), Value::Str(b)) => Ok(Value::Num(crate::text::compare_text(&a, &b) as i32 as f64)),
            _ => Ok(Value::Num(0.0)),
        });
        let v = it.run_library(INTL, "library", Value::Obj(h))?;
        it.lib[LIB_INTL] = v;
    }
    Ok(it.lib[LIB_INTL].clone())
}

impl Interp {
    /// Run a library script of the embedding program: a function that gets
    /// `helpers`. Its result; its functions do not show in stack traces.
    pub fn run_library(&mut self, src: &str, name: &str, helpers: Value) -> Res {
        let f = self.compile_script(src, name, Goal::Library)?;
        let f = self.call(&f, Value::Undefined, Vec::new())?;
        self.call(&f, Value::Undefined, vec![helpers])
    }
    /// Run a script from native code that a script called.
    pub fn eval(&mut self, src: &str) -> Res {
        let f = self.compile_script(src, "eval", Goal::Script)?;
        self.call(&f, Value::Obj(self.global), Vec::new())
    }
}

fn install_intl(it: &mut Interp) {
    let g = it.global;
    it.accessor(
        g,
        "Intl",
        |it, _, _, _| {
            let v = intl(it)?;
            it.get(&v, "Intl")
        },
        Some(|it, _, mut a, _| {
            let g = it.global;
            it.define(g, "Intl", arg(&mut a, 0));
            Ok(undef())
        }),
    );
    // The data names the function of `intl.js` that does the work.
    let locale: NativeFn = |it, this, mut a, nc| {
        let lib = intl(it)?;
        let Value::Str(n) = &nc.data else { return Ok(undef()) };
        let f = it.get(&lib, n)?;
        let v = it.get_atom(&this, names::VALUE_OF)?;
        let v = it.call(&v, this, Vec::new())?;
        it.call(&f, Value::Undefined, vec![v, arg(&mut a, 0), arg(&mut a, 1)])
    };
    for (p, n, f) in [
        (it.protos.date, "toLocaleString", "date"),
        (it.protos.date, "toLocaleDateString", "day"),
        (it.protos.date, "toLocaleTimeString", "time"),
        (it.protos.number, "toLocaleString", "number"),
        (it.protos.bigint, "toLocaleString", "number"),
    ] {
        if let Ok(f) = it.native(n, 0, locale, Value::str(f)) {
            it.define(p, n, Value::Obj(f));
        }
    }
}

pub fn install(it: &mut Interp) {
    let object = it.heap.alloc(Kind::Ordinary, None);
    it.protos.object = object;
    let function = it.heap.alloc(Kind::Native(|_, _, _, _| Ok(Value::Undefined), Value::Undefined), Some(object));
    it.protos.function = function;
    it.global = it.start_object();
    macro_rules! make {
        ($($n:ident),*) => { $(it.protos.$n = it.start_object();)* };
    }
    make!(
        number,
        boolean,
        symbol,
        bigint,
        error,
        date,
        regexp,
        map,
        set,
        weak_map,
        weak_set,
        weak_ref,
        promise,
        iter,
        generator,
        buffer,
        data_view,
        typed_array
    );
    make!(async_generator, generator_function, async_function, async_generator_function);
    it.protos.array = it.heap.alloc(Kind::Array(Vec::new()), Some(object));
    it.protos.string = it.heap.alloc(Kind::Prim(Value::str("")), Some(object));
    macro_rules! derive {
        ($($n:ident: $p:ident),*) => { $(it.protos.$n = it.heap.alloc(Kind::Ordinary, Some(it.protos.$p));)* };
    }
    derive!(type_error: error, range_error: error, reference_error: error, syntax_error: error, uri_error: error, eval_error: error, aggregate_error: error);
    derive!(array_iter: iter, string_iter: iter, map_iter: iter, set_iter: iter);
    for f in [it.protos.generator_function, it.protos.async_function, it.protos.async_generator_function] {
        it.obj_mut(f).proto = Some(function);
    }
    for i in 0..11 {
        it.protos.typed[i] = it.heap.alloc(Kind::Ordinary, Some(it.protos.typed_array));
    }
    let g = it.global;
    for n in ["globalThis", "window", "self"] {
        it.define(g, n, Value::Obj(g));
    }
    it.constant(g, "undefined", Value::Undefined);
    it.constant(g, "NaN", Value::Num(f64::NAN));
    it.constant(g, "Infinity", Value::Num(f64::INFINITY));

    it.lib = vec![Value::Undefined; 8];
    install_object(it);
    install_function(it);
    install_symbol(it);
    install_errors(it);
    install_reflect(it);
    install_promise(it);
    install_globals(it);
    crate::array::install(it);
    crate::text::install(it);
    crate::number::install(it);
    crate::json::install(it);
    crate::date::install(it);
    crate::collections::install(it);
    crate::typed::install(it);
    install_intl(it);

    // Helpers only the library sees.
    let h = it.start_object();
    it.method(h, "def", 2, |it, _, mut a, _| {
        // Move methods to `a[0]` as what cannot be enumerated.
        let (Value::Obj(to), Value::Obj(from)) = (arg(&mut a, 0), arg(&mut a, 1)) else { return Ok(undef()) };
        for k in it.keys(from)? {
            if let Some(p) = it.own(from, k) {
                it.obj_mut(to).props.set(k, p.v, p.flags & !ENUM);
            }
        }
        Ok(undef())
    });
    it.method(h, "agen", 3, |it, _, mut a, _| {
        // A request to an async generator: always a promise.
        let p = it.new_promise()?;
        let (g, how, v) = (arg(&mut a, 0), arg(&mut a, 1), arg(&mut a, 2));
        let id = g.as_obj().filter(|o| matches!(&it.obj(*o).kind, Kind::Coro(c) if c.kind == CoroKind::AsyncGenerator));
        let Some(id) = id else {
            let Ctl::Throw(e) = it.type_error("not an async generator") else { return Ok(undef()) };
            it.settle(p, e, false);
            return Ok(Value::Obj(p));
        };
        let how = match how {
            Value::Num(1.0) => Resume::Throw,
            Value::Num(2.0) => Resume::Return,
            _ => Resume::Next,
        };
        if let Some(c) = it.coro(id) {
            c.queue.push_back((how, v, Value::Obj(p)));
        }
        // `p` is only held here once the request was answered.
        it.pinned += 1;
        let r = it.agen_drain(id);
        it.pinned -= 1;
        r?;
        Ok(Value::Obj(p))
    });
    it.method(h, "iterNext", 1, |it, _, mut a, _| {
        let o = arg(&mut a, 0).as_obj().unwrap_or(it.global);
        let v = it.iter_next(o)?;
        let done = v.is_none();
        it.iter_result(v.unwrap_or(Value::Undefined), done)
    });
    let protos = [
        ("iter", it.protos.iter),
        ("generator", it.protos.generator),
        ("asyncGenerator", it.protos.async_generator),
        ("generatorFunction", it.protos.generator_function),
        ("asyncFunction", it.protos.async_function),
        ("asyncGeneratorFunction", it.protos.async_generator_function),
        ("typed", it.protos.typed_array),
        ("arrayIter", it.protos.array_iter),
        ("stringIter", it.protos.string_iter),
        ("mapIter", it.protos.map_iter),
        ("setIter", it.protos.set_iter),
    ];
    for (n, p) in protos {
        it.define(h, n, Value::Obj(p));
    }
    let lib = it.run_library(PRELUDE, "library", Value::Obj(h));
    match lib {
        Ok(Value::Obj(o)) => {
            for (n, i) in [("next", LIB_ITER_NEXT), ("genNext", LIB_GEN_NEXT), ("asyncFromSync", LIB_ASYNC_FROM_SYNC)] {
                it.lib[i] = it.get(&Value::Obj(o), n).unwrap_or(Value::Undefined);
            }
        }
        // Only a mistake in this library gets here; the tests would show it.
        Ok(_) => {}
        Err(Ctl::Throw(e)) => {
            let m = it.get_atom(&e, names::STACK).map(|s| it.to_display_string(&s)).unwrap_or_default();
            it.console.push(format!("error: library: {m}"));
        }
        Err(Ctl::Halt(m)) => it.console.push(format!("error: library: {m}")),
    }
}

// ---- Object -------------------------------------------------------------------------

fn install_object(it: &mut Interp) {
    let op = it.protos.object;
    let c = it.class(
        "Object",
        1,
        |it, _, mut a, nc| {
            let v = arg(&mut a, 0);
            if nc.new_target.as_ref().is_some_and(|t| !matches!(t, Value::Obj(o) if *o == nc.callee)) || v.is_nullish() {
                return it.instance(nc, Kind::Ordinary, it.protos.object);
            }
            Ok(Value::Obj(it.to_object(&v)?))
        },
        op,
    );
    // The three listings differ in what they take of each property.
    let list: NativeFn = |it, _, mut a, nc| {
        let o = it.to_object(&arg(&mut a, 0))?;
        let what = if let Value::Num(n) = nc.data { n as u8 } else { 0 };
        let mut out = Vec::new();
        for k in it.enum_keys(o)? {
            let kv = it.key_value(k);
            if what == 0 {
                out.push(kv);
                continue;
            }
            let v = it.get_obj(o, k, &Value::Obj(o))?;
            out.push(if what == 1 { v } else { it.new_array(vec![kv, v])? });
        }
        it.new_array(out)
    };
    for (i, n) in ["keys", "values", "entries"].iter().enumerate() {
        if let Ok(f) = it.native(n, 1, list, Value::Num(i as f64)) {
            it.define(c, n, Value::Obj(f));
        }
    }
    it.method(c, "assign", 2, |it, _, a, _| {
        let to = it.to_object(a.first().unwrap_or(&Value::Undefined))?;
        for s in a.iter().skip(1).filter(|s| !s.is_nullish()) {
            let src = it.to_object(s)?;
            for k in it.keys(src)? {
                if it.get_own(src, k)?.is_some_and(|p| p.flags & ENUM != 0) {
                    let v = it.get_obj(src, k, &Value::Obj(src))?;
                    it.set_key(&Value::Obj(to), k, v, true)?;
                }
            }
        }
        Ok(Value::Obj(to))
    });
    it.method(c, "is", 2, |_, _, mut a, _| Ok(Value::Bool(arg(&mut a, 0).same_value(&arg(&mut a, 1)))));
    it.method(c, "create", 2, |it, _, mut a, _| {
        let p = match arg(&mut a, 0) {
            Value::Obj(p) => Some(p),
            Value::Null => None,
            _ => return Err(it.type_error("object prototype may only be an object or null")),
        };
        let o = it.alloc(Kind::Ordinary, p)?;
        let d = arg(&mut a, 1);
        if !matches!(d, Value::Undefined) {
            define_props(it, o, &d)?;
        }
        Ok(Value::Obj(o))
    });
    it.method(c, "getPrototypeOf", 1, |it, _, mut a, _| {
        let v = arg(&mut a, 0);
        if !matches!(v, Value::Obj(_)) {
            return it.proto_of_value(&v).map(Value::Obj).ok_or_else(|| it.type_error("cannot convert undefined or null to object"));
        }
        let o = it.to_object(&v)?;
        Ok(it.get_proto(o)?.map_or(Value::Null, Value::Obj))
    });
    it.method(c, "setPrototypeOf", 2, |it, _, mut a, _| {
        let o = arg(&mut a, 0);
        let p = match arg(&mut a, 1) {
            Value::Obj(p) => Some(p),
            Value::Null => None,
            _ => return Err(it.type_error("object prototype may only be an object or null")),
        };
        if o.is_nullish() {
            return Err(it.type_error("Object.setPrototypeOf called on null or undefined"));
        }
        if let Value::Obj(id) = o
            && !it.set_proto(id, p)?
        {
            return Err(it.type_error("object is not extensible"));
        }
        Ok(o)
    });
    it.method(c, "defineProperty", 3, |it, _, mut a, _| {
        let o = it.this_obj(&a.first().cloned().unwrap_or_default(), "Object.defineProperty")?;
        let k = it.to_key(&arg(&mut a, 1))?;
        let d = it.to_desc(&arg(&mut a, 2))?;
        if !it.define_own(o, k, d)? {
            let k = it.key_text(k);
            return Err(it.type_error(&format!("cannot redefine property: {k}")));
        }
        Ok(Value::Obj(o))
    });
    it.method(c, "defineProperties", 2, |it, _, mut a, _| {
        let o = it.this_obj(&a.first().cloned().unwrap_or_default(), "Object.defineProperties")?;
        define_props(it, o, &arg(&mut a, 1))?;
        Ok(Value::Obj(o))
    });
    it.method(c, "getOwnPropertyDescriptor", 2, |it, _, mut a, _| {
        let o = it.to_object(&arg(&mut a, 0))?;
        let k = it.to_key(&arg(&mut a, 1))?;
        let p = it.get_own(o, k)?;
        it.prop_desc(p)
    });
    it.method(c, "getOwnPropertyDescriptors", 1, |it, _, mut a, _| {
        let o = it.to_object(&arg(&mut a, 0))?;
        let out = it.new_object()?;
        for k in it.keys(o)? {
            let p = it.get_own(o, k)?;
            let d = it.prop_desc(p)?;
            it.put_key(out, k, d)?;
        }
        Ok(Value::Obj(out))
    });
    let names_of: NativeFn = |it, _, mut a, nc| {
        let o = it.to_object(&arg(&mut a, 0))?;
        let syms = matches!(nc.data, Value::Bool(true));
        let ks = it.keys(o)?;
        let v = ks.into_iter().filter(|k| k.is_sym() == syms).map(|k| it.key_value(k)).collect();
        it.new_array(v)
    };
    for (n, s) in [("getOwnPropertyNames", false), ("getOwnPropertySymbols", true)] {
        if let Ok(f) = it.native(n, 1, names_of, Value::Bool(s)) {
            it.define(c, n, Value::Obj(f));
        }
    }
    it.method(c, "freeze", 1, |it, _, mut a, _| lock(it, arg(&mut a, 0), true));
    it.method(c, "seal", 1, |it, _, mut a, _| lock(it, arg(&mut a, 0), false));
    it.method(c, "preventExtensions", 1, |it, _, mut a, _| {
        let v = arg(&mut a, 0);
        if let Value::Obj(o) = v
            && !it.prevent_extensions(o)?
        {
            return Err(it.type_error("cannot prevent extensions"));
        }
        Ok(v)
    });
    it.method(c, "isFrozen", 1, |it, _, mut a, _| match arg(&mut a, 0) {
        Value::Obj(o) => Ok(Value::Bool(it.is_locked(o, true)?)),
        _ => Ok(Value::Bool(true)),
    });
    it.method(c, "isSealed", 1, |it, _, mut a, _| match arg(&mut a, 0) {
        Value::Obj(o) => Ok(Value::Bool(it.is_locked(o, false)?)),
        _ => Ok(Value::Bool(true)),
    });
    it.method(c, "isExtensible", 1, |it, _, mut a, _| match arg(&mut a, 0) {
        Value::Obj(o) => Ok(Value::Bool(it.is_extensible(o)?)),
        _ => Ok(Value::Bool(false)),
    });
    it.method(c, "fromEntries", 1, |it, _, mut a, _| {
        let o = it.new_object()?;
        it.iterate(&arg(&mut a, 0), &mut |it, e| {
            if !matches!(e, Value::Obj(_)) {
                return Err(it.type_error("iterator value is not an entry object"));
            }
            let k = it.get(&e, "0")?;
            let v = it.get(&e, "1")?;
            let k = it.to_key(&k)?;
            it.put_key(o, k, v)
        })?;
        Ok(Value::Obj(o))
    });
    it.method(c, "hasOwn", 2, |it, _, mut a, _| {
        let o = it.to_object(&arg(&mut a, 0))?;
        let k = it.to_key(&arg(&mut a, 1))?;
        Ok(Value::Bool(it.get_own(o, k)?.is_some()))
    });
    it.method(op, "hasOwnProperty", 1, |it, this, mut a, _| {
        let k = it.to_key(&arg(&mut a, 0))?;
        let o = it.to_object(&this)?;
        Ok(Value::Bool(it.get_own(o, k)?.is_some()))
    });
    it.method(op, "propertyIsEnumerable", 1, |it, this, mut a, _| {
        let k = it.to_key(&arg(&mut a, 0))?;
        let o = it.to_object(&this)?;
        Ok(Value::Bool(it.get_own(o, k)?.is_some_and(|p| p.flags & ENUM != 0)))
    });
    it.method(op, "isPrototypeOf", 1, |it, this, mut a, _| {
        let (Value::Obj(p), Value::Obj(mut o)) = (this, arg(&mut a, 0)) else { return Ok(Value::Bool(false)) };
        while let Some(x) = it.get_proto(o)? {
            if x == p {
                return Ok(Value::Bool(true));
            }
            o = x;
        }
        Ok(Value::Bool(false))
    });
    it.method(op, "valueOf", 0, |it, this, _, _| Ok(Value::Obj(it.to_object(&this)?)));
    it.method(op, "toLocaleString", 0, |it, this, _, _| {
        let f = it.get_atom(&this, names::TO_STRING)?;
        it.call(&f, this, Vec::new())
    });
    it.method(op, "toString", 0, |it, this, _, _| {
        let o = match &this {
            Value::Undefined => return Ok(Value::str("[object Undefined]")),
            Value::Null => return Ok(Value::str("[object Null]")),
            v => it.to_object(v)?,
        };
        let tag = it.get_sym(&this, sym::TO_STRING_TAG)?;
        if let Value::Str(t) = tag {
            return Ok(Value::str(&format!("[object {t}]")));
        }
        let array = it.is_array(&Value::Obj(o))?;
        let t = match &it.obj(o).kind {
            _ if array => "Array",
            _ if it.is_callable(&Value::Obj(o)) => "Function",
            Kind::Error => "Error",
            Kind::Arguments => "Arguments",
            Kind::Date(_) => "Date",
            Kind::RegExp(_) => "RegExp",
            Kind::Prim(Value::Str(_)) => "String",
            Kind::Prim(Value::Num(_)) => "Number",
            Kind::Prim(Value::Bool(_)) => "Boolean",
            _ => "Object",
        };
        Ok(Value::str(&format!("[object {t}]")))
    });
    it.accessor(
        op,
        "__proto__",
        |it, this, _, _| match &this {
            Value::Obj(o) => Ok(it.get_proto(*o)?.map_or(Value::Null, Value::Obj)),
            v => Ok(it.proto_of_value(v).map_or(Value::Undefined, Value::Obj)),
        },
        Some(|it, this, mut a, _| {
            let p = match arg(&mut a, 0) {
                Value::Obj(p) => Some(p),
                Value::Null => None,
                _ => return Ok(undef()),
            };
            if let Value::Obj(o) = this
                && !it.set_proto(o, p)?
            {
                return Err(it.type_error("object is not extensible"));
            }
            Ok(undef())
        }),
    );
}

fn lock(it: &mut Interp, v: Value, freeze: bool) -> Res {
    if let Value::Obj(o) = v
        && !it.lock(o, freeze)?
    {
        return Err(it.type_error("cannot prevent extensions"));
    }
    Ok(v)
}

fn define_props(it: &mut Interp, o: ObjId, props: &Value) -> R<()> {
    let p = it.to_object(props)?;
    let mut list = Vec::new();
    for k in it.keys(p)? {
        if it.get_own(p, k)?.is_some_and(|p| p.flags & ENUM != 0) {
            let d = it.get_obj(p, k, &Value::Obj(p))?;
            list.push((k, it.to_desc(&d)?));
        }
    }
    for (k, d) in list {
        if !it.define_own(o, k, d)? {
            let k = it.key_text(k);
            return Err(it.type_error(&format!("cannot redefine property: {k}")));
        }
    }
    Ok(())
}

// ---- Function -----------------------------------------------------------------------

/// `new Function(...)` and its generator and async forms.
fn make_function(it: &mut Interp, a: Vec<Value>, head: &str) -> Res {
    let mut parts = Vec::new();
    for v in &a {
        parts.push(it.to_string(v)?);
    }
    let body = parts.pop().unwrap_or(JsStr::from(""));
    let params = parts.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(",");
    let (_, src) = crate::parser::parse_function(&params, &body, head, &mut it.atoms, NATIVE_STACK / 2).map_err(|e| it.syntax_error(&e))?;
    let f = it.compile_script(&src, "Function", Goal::Script)?;
    it.call(&f, Value::Undefined, Vec::new())
}

fn install_function(it: &mut Interp) {
    let fp = it.protos.function;
    it.class("Function", 1, |it, _, a, _| make_function(it, a, "function"), fp);
    {
        let p = &mut it.obj_mut(fp).props;
        p.set(PropKey::atom(names::LENGTH), Value::Num(0.0), CONF);
        p.set(PropKey::atom(names::NAME), Value::str(""), CONF);
    }
    // These constructors are only reachable through the functions they make.
    let hidden: [(ObjId, &str, NativeFn); 3] = [
        (it.protos.generator_function, "GeneratorFunction", |it, _, a, _| make_function(it, a, "function*")),
        (it.protos.async_function, "AsyncFunction", |it, _, a, _| make_function(it, a, "async function")),
        (it.protos.async_generator_function, "AsyncGeneratorFunction", |it, _, a, _| make_function(it, a, "async function*")),
    ];
    for (p, n, f) in hidden {
        if let Ok(c) = it.native(n, 1, f, Value::Undefined) {
            it.obj_mut(c).ctor = true;
            it.obj_mut(c).props.push(PropKey::atom(names::PROTOTYPE), Value::Obj(p), 0);
            it.obj_mut(p).props.push(PropKey::atom(names::CONSTRUCTOR), Value::Obj(c), CONF);
        }
        it.tag(p, n);
    }
    it.method(fp, "call", 1, |it, this, mut a, _| {
        let t = arg(&mut a, 0);
        it.call(&this, t, a.into_iter().skip(1).collect())
    });
    it.method(fp, "apply", 2, |it, this, mut a, _| {
        let list = arg(&mut a, 1);
        let args = if list.is_nullish() { Vec::new() } else { it.array_like(&list)? };
        it.call(&this, arg(&mut a, 0), args)
    });
    it.method(fp, "bind", 1, |it, this, mut a, _| {
        let Value::Obj(f) = this else { return Err(it.type_error("bind must be called on a function")) };
        it.callable(&this, "bind")?;
        let t = arg(&mut a, 0);
        let args: Vec<Value> = a.into_iter().skip(1).collect();
        let len = match it.get_own(f, PropKey::atom(names::LENGTH))? {
            Some(Prop { v: Value::Num(n), .. }) => (n - args.len() as f64).max(0.0),
            _ => 0.0,
        };
        let name = it.get_atom(&this, names::NAME)?;
        let name = if let Value::Str(s) = name { s } else { JsStr::from("") };
        // Not copied: a function may be bound over and over.
        let name = it.concat(&JsStr::from("bound "), &name)?;
        let p = it.get_proto(f)?;
        let b = it.alloc(Kind::Bound(alloc::boxed::Box::new((this, t, args))), p)?;
        let props = &mut it.obj_mut(b).props;
        props.push(PropKey::atom(names::LENGTH), Value::Num(len), CONF);
        props.push(PropKey::atom(names::NAME), name, CONF);
        Ok(Value::Obj(b))
    });
    it.method(fp, "toString", 0, |it, this, _, _| {
        it.callable(&this, "Function.prototype.toString")?;
        if let Value::Obj(o) = this
            && let Kind::Func(c) = &it.obj(o).kind
            && let Some(s) = c.proto.source.as_ref().filter(|s| !s.library)
            && let Some(t) = s.text.as_str().get(c.proto.src.0 as usize..c.proto.src.1 as usize)
        {
            return Ok(Value::str(t));
        }
        let n = it.get_atom(&this, names::NAME)?;
        let n = it.to_display_string(&n);
        Ok(Value::str(&format!("function {n}() {{ [native code] }}")))
    });
    if let Ok(f) = it.native("[Symbol.hasInstance]", 1, |it, this, mut a, _| Ok(Value::Bool(it.has_instance(&this, &arg(&mut a, 0))?)), Value::Undefined) {
        it.lib[LIB_HAS_INSTANCE] = Value::Obj(f);
        it.obj_mut(fp).props.set(PropKey::sym(sym::HAS_INSTANCE), Value::Obj(f), 0);
    }
}

// ---- Symbol -------------------------------------------------------------------------

fn this_sym(it: &mut Interp, v: &Value) -> R<u32> {
    match v {
        Value::Sym(s) => return Ok(*s),
        Value::Obj(o) => {
            if let Kind::Prim(Value::Sym(s)) = &it.obj(*o).kind {
                return Ok(*s);
            }
        }
        _ => {}
    }
    Err(it.type_error("not a symbol"))
}

fn install_symbol(it: &mut Interp) {
    let sp = it.protos.symbol;
    let c = it.class(
        "Symbol",
        0,
        |it, _, mut a, nc| {
            if nc.is_new {
                return Err(it.type_error("Symbol is not a constructor"));
            }
            let d = match arg(&mut a, 0) {
                Value::Undefined => JsStr::from(""),
                v => it.to_string(&v)?,
            };
            Ok(Value::Sym(it.atoms.symbol(&d, AtomKind::Symbol, false)))
        },
        sp,
    );
    for (i, n) in names::SYMBOLS.iter().enumerate() {
        it.constant(c, n, Value::Sym(sym::ITERATOR + i as u32));
    }
    // The registry of `Symbol.for`: key to symbol, held by the function.
    let reg = it.start_object();
    for (n, f) in [
        (
            "for",
            (|it, _, mut a, nc| {
                let s = it.to_string(&arg(&mut a, 0))?;
                let (Value::Obj(reg), k) = (nc.data.clone(), PropKey::atom(it.atoms.intern(&s))) else { return Ok(undef()) };
                if let Some(p) = it.obj(reg).props.get(k) {
                    return Ok(p.v.clone());
                }
                let v = Value::Sym(it.atoms.symbol(&s, AtomKind::Symbol, false));
                it.obj_mut(reg).props.push(k, v.clone(), PLAIN);
                Ok(v)
            }) as NativeFn,
        ),
        ("keyFor", |it, _, mut a, nc| {
            let s = arg(&mut a, 0);
            if !matches!(s, Value::Sym(_)) {
                return Err(it.type_error("not a symbol"));
            }
            let Value::Obj(reg) = nc.data else { return Ok(undef()) };
            let k = it.obj(reg).props.iter().find(|p| p.v.strict_eq(&s)).map(|p| p.key);
            Ok(k.map_or(Value::Undefined, |k| it.key_value(k)))
        }),
    ] {
        if let Ok(f) = it.native(n, 1, f, Value::Obj(reg)) {
            it.define(c, n, Value::Obj(f));
        }
    }
    it.method(sp, "toString", 0, |it, this, _, _| {
        let s = this_sym(it, &this)?;
        Ok(Value::str(&format!("Symbol({})", it.atoms.list[s as usize].text)))
    });
    it.method(sp, "valueOf", 0, |it, this, _, _| Ok(Value::Sym(this_sym(it, &this)?)));
    it.accessor(
        sp,
        "description",
        |it, this, _, _| {
            let s = this_sym(it, &this)?;
            Ok(Value::Str(it.atoms.list[s as usize].text.clone()))
        },
        None,
    );
    if let Ok(f) = it.native("[Symbol.toPrimitive]", 1, |it, this, _, _| Ok(Value::Sym(this_sym(it, &this)?)), Value::Undefined) {
        it.obj_mut(sp).props.set(PropKey::sym(sym::TO_PRIMITIVE), Value::Obj(f), CONF);
    }
    it.tag(sp, "Symbol");
}

// ---- errors -------------------------------------------------------------------------

fn install_errors(it: &mut Interp) {
    let ep = it.protos.error;
    let make: NativeFn = |it, _, mut a, nc| {
        let Value::Obj(c) = nc.data else { return Ok(undef()) };
        let e = it.instance(nc, Kind::Error, c)?;
        let Value::Obj(id) = e else { return Ok(e) };
        if c == it.protos.aggregate_error {
            let list = it.list_from(&arg(&mut a, 0))?;
            let list = it.new_array(list)?;
            it.define_key(id, PropKey::atom(names::ERRORS), list);
            a.remove(0);
        }
        let msg = match arg(&mut a, 0) {
            Value::Undefined => JsStr::from(""),
            v => {
                let m = it.to_string(&v)?;
                it.define_key(id, PropKey::atom(names::MESSAGE), Value::Str(m.clone()));
                m
            }
        };
        if let Value::Obj(o) = arg(&mut a, 1)
            && it.has(o, PropKey::atom(names::CAUSE))?
        {
            let c = it.get_atom(&Value::Obj(o), names::CAUSE)?;
            it.define_key(id, PropKey::atom(names::CAUSE), c);
        }
        it.add_stack(id, &msg);
        Ok(e)
    };
    let base = it.class("Error", 1, make, ep);
    let kinds = [
        ("Error", ep),
        ("TypeError", it.protos.type_error),
        ("RangeError", it.protos.range_error),
        ("ReferenceError", it.protos.reference_error),
        ("SyntaxError", it.protos.syntax_error),
        ("URIError", it.protos.uri_error),
        ("EvalError", it.protos.eval_error),
        ("AggregateError", it.protos.aggregate_error),
    ];
    for (n, p) in kinds {
        let c = if n == "Error" { base } else { it.class(n, if n == "AggregateError" { 2 } else { 1 }, make, p) };
        if let Kind::Native(_, d) = &mut it.obj_mut(c).kind {
            *d = Value::Obj(p);
        }
        if c != base {
            it.obj_mut(c).proto = Some(base);
        }
        it.define_key(p, PropKey::atom(names::NAME), Value::str(n));
        it.define_key(p, PropKey::atom(names::MESSAGE), Value::str(""));
    }
    it.method(base, "captureStackTrace", 2, |it, _, mut a, _| {
        if let Value::Obj(o) = arg(&mut a, 0) {
            it.add_stack(o, "");
        }
        Ok(undef())
    });
    it.method(ep, "toString", 0, |it, this, _, _| {
        it.this_obj(&this, "Error.prototype.toString")?;
        let mut field = |n: u32, d: &str| -> R<JsStr> {
            match it.get_atom(&this, n)? {
                Value::Undefined => Ok(JsStr::from(d)),
                v => it.to_string(&v),
            }
        };
        let (n, m) = (field(names::NAME, "Error")?, field(names::MESSAGE, "")?);
        Ok(match (n.is_empty(), m.is_empty()) {
            (true, _) => Value::Str(m),
            (_, true) => Value::Str(n),
            _ => Value::str(&format!("{n}: {m}")),
        })
    });
}

// ---- Reflect and Proxy --------------------------------------------------------------

fn install_reflect(it: &mut Interp) {
    let r = it.start_object();
    let g = it.global;
    it.define(g, "Reflect", Value::Obj(r));
    it.tag(r, "Reflect");
    it.method(r, "apply", 3, |it, _, mut a, _| {
        let args = it.array_like(&arg(&mut a, 2))?;
        it.call(&arg(&mut a, 0), arg(&mut a, 1), args)
    });
    it.method(r, "construct", 2, |it, _, mut a, _| {
        let args = it.array_like(&arg(&mut a, 1))?;
        let f = arg(&mut a, 0);
        let nt = if a.len() > 2 { arg(&mut a, 2) } else { f.clone() };
        if !it.is_ctor(&nt) {
            return Err(it.type_error("not a constructor"));
        }
        it.construct(&f, args, Some(&nt))
    });
    it.method(r, "defineProperty", 3, |it, _, mut a, _| {
        let o = it.this_obj(&arg(&mut a, 0), "Reflect.defineProperty")?;
        let k = it.to_key(&arg(&mut a, 1))?;
        let d = it.to_desc(&arg(&mut a, 2))?;
        Ok(Value::Bool(it.define_own(o, k, d)?))
    });
    it.method(r, "deleteProperty", 2, |it, _, mut a, _| {
        let o = it.this_obj(&arg(&mut a, 0), "Reflect.deleteProperty")?;
        let k = it.to_key(&arg(&mut a, 1))?;
        Ok(Value::Bool(it.delete_key(o, k)?))
    });
    it.method(r, "get", 2, |it, _, mut a, _| {
        let o = it.this_obj(&a.first().cloned().unwrap_or_default(), "Reflect.get")?;
        let k = it.to_key(&arg(&mut a, 1))?;
        let this = if a.len() > 2 { arg(&mut a, 2) } else { Value::Obj(o) };
        it.get_obj(o, k, &this)
    });
    it.method(r, "set", 3, |it, _, mut a, _| {
        let o = it.this_obj(&a.first().cloned().unwrap_or_default(), "Reflect.set")?;
        let k = it.to_key(&arg(&mut a, 1))?;
        let v = arg(&mut a, 2);
        let this = if a.len() > 3 { arg(&mut a, 3) } else { Value::Obj(o) };
        Ok(Value::Bool(it.set_obj(o, k, v, &this)?))
    });
    it.method(r, "getOwnPropertyDescriptor", 2, |it, _, mut a, _| {
        let o = it.this_obj(&arg(&mut a, 0), "Reflect.getOwnPropertyDescriptor")?;
        let k = it.to_key(&arg(&mut a, 1))?;
        let p = it.get_own(o, k)?;
        it.prop_desc(p)
    });
    it.method(r, "getPrototypeOf", 1, |it, _, mut a, _| {
        let o = it.this_obj(&arg(&mut a, 0), "Reflect.getPrototypeOf")?;
        Ok(it.get_proto(o)?.map_or(Value::Null, Value::Obj))
    });
    it.method(r, "setPrototypeOf", 2, |it, _, mut a, _| {
        let o = it.this_obj(&arg(&mut a, 0), "Reflect.setPrototypeOf")?;
        let p = match arg(&mut a, 1) {
            Value::Obj(p) => Some(p),
            Value::Null => None,
            _ => return Err(it.type_error("object prototype may only be an object or null")),
        };
        match it.set_proto(o, p) {
            Ok(b) => Ok(Value::Bool(b)),
            // Here a cycle is a refusal, not an error.
            Err(Ctl::Throw(_)) if !matches!(it.obj(o).kind, Kind::Proxy(..)) => Ok(Value::Bool(false)),
            Err(e) => Err(e),
        }
    });
    it.method(r, "has", 2, |it, _, mut a, _| {
        let o = it.this_obj(&arg(&mut a, 0), "Reflect.has")?;
        let k = it.to_key(&arg(&mut a, 1))?;
        Ok(Value::Bool(it.has(o, k)?))
    });
    it.method(r, "ownKeys", 1, |it, _, mut a, _| {
        let o = it.this_obj(&arg(&mut a, 0), "Reflect.ownKeys")?;
        let v = it.keys(o)?.into_iter().map(|k| it.key_value(k)).collect();
        it.new_array(v)
    });
    it.method(r, "isExtensible", 1, |it, _, mut a, _| {
        let o = it.this_obj(&arg(&mut a, 0), "Reflect.isExtensible")?;
        Ok(Value::Bool(it.is_extensible(o)?))
    });
    it.method(r, "preventExtensions", 1, |it, _, mut a, _| {
        let o = it.this_obj(&arg(&mut a, 0), "Reflect.preventExtensions")?;
        Ok(Value::Bool(it.prevent_extensions(o)?))
    });

    fn make(it: &mut Interp, a: &mut [Value]) -> R<ObjId> {
        let (Value::Obj(t), Value::Obj(h)) = (arg(a, 0), arg(a, 1)) else {
            return Err(it.type_error("cannot create proxy with a non-object as target or handler"));
        };
        let p = it.alloc(Kind::Proxy(t, h), None)?;
        it.obj_mut(p).ctor = it.is_ctor(&Value::Obj(t));
        Ok(p)
    }
    let Ok(c) = it.native(
        "Proxy",
        2,
        |it, _, mut a, nc| {
            it.need_new(nc, "Proxy")?;
            Ok(Value::Obj(make(it, &mut a)?))
        },
        Value::Undefined,
    ) else {
        return;
    };
    it.obj_mut(c).ctor = true;
    it.define(g, "Proxy", Value::Obj(c));
    it.method(c, "revocable", 2, |it, _, mut a, _| {
        let p = make(it, &mut a)?;
        let f = it.native(
            "",
            0,
            |it, _, _, nc| {
                if let Value::Obj(p) = nc.data {
                    it.obj_mut(p).kind = Kind::Proxy(NONE, NONE);
                }
                Ok(undef())
            },
            Value::Obj(p),
        )?;
        let o = it.new_object()?;
        it.put(o, "proxy", Value::Obj(p));
        it.put(o, "revoke", Value::Obj(f));
        Ok(Value::Obj(o))
    });
}

// ---- Promise ------------------------------------------------------------------------

fn install_promise(it: &mut Interp) {
    let pp = it.protos.promise;
    let c = it.class(
        "Promise",
        1,
        |it, _, mut a, nc| {
            it.need_new(nc, "Promise")?;
            let f = arg(&mut a, 0);
            if !it.is_callable(&f) {
                return Err(it.type_error("promise resolver is not a function"));
            }
            let d = PromiseData { state: PromiseState::Pending, reactions: Vec::new(), handled: false };
            let p = it.instance(nc, Kind::Promise(alloc::boxed::Box::new(d)), it.protos.promise)?;
            let (ok, err) = it.resolvers(p.as_obj().unwrap_or(NONE))?;
            if let Err(e) = it.call(&f, Value::Undefined, vec![ok, err.clone()]) {
                let Ctl::Throw(e) = e else { return Err(e) };
                it.call(&err, Value::Undefined, vec![e])?;
            }
            Ok(p)
        },
        pp,
    );
    it.lib[LIB_PROMISE] = Value::Obj(c);
    it.species(c);
    it.tag(pp, "Promise");
    it.method(pp, "then", 2, |it, this, mut a, _| {
        let p = this.as_obj().filter(|o| matches!(it.obj(*o).kind, Kind::Promise(_)));
        let Some(p) = p else { return Err(it.type_error("Promise.prototype.then called on a value that is not a promise")) };
        let mut c = it.get_atom(&this, names::CONSTRUCTOR)?;
        if matches!(c, Value::Obj(_)) {
            c = it.get_sym(&c, sym::SPECIES)?;
        }
        let plain = c.is_nullish() || matches!((&c, &it.lib[LIB_PROMISE]), (Value::Obj(a), Value::Obj(b)) if a == b);
        let (ok, err) = (arg(&mut a, 0), arg(&mut a, 1));
        if plain {
            let q = it.new_promise()?;
            it.react(p, Reaction::Then { ok, err, resolve: Value::Undefined, reject: Value::Undefined, promise: Value::Obj(q) });
            return Ok(Value::Obj(q));
        }
        // A derived class: its constructor hands out the functions to settle it.
        let cap = it.new_array(Vec::new())?;
        let exec = it.native(
            "",
            2,
            |it, _, mut a, nc| {
                if let Value::Obj(o) = nc.data
                    && let Kind::Array(v) = &mut it.obj_mut(o).kind
                {
                    *v = vec![arg(&mut a, 0), arg(&mut a, 1)];
                }
                Ok(undef())
            },
            cap.clone(),
        )?;
        let q = it.construct(&c, vec![Value::Obj(exec)], None)?;
        let (resolve, reject) = (it.get(&cap, "0")?, it.get(&cap, "1")?);
        it.callable(&resolve, "promise capability")?;
        it.callable(&reject, "promise capability")?;
        it.react(p, Reaction::Then { ok, err, resolve, reject, promise: q.clone() });
        Ok(q)
    });
}

// ---- globals ------------------------------------------------------------------------

fn install_globals(it: &mut Interp) {
    let con = it.start_object();
    let g = it.global;
    it.define(g, "console", Value::Obj(con));
    let log: NativeFn = |it, _, a, nc| {
        let line = format_log(it, &a);
        let line = match &nc.data {
            Value::Str(s) if !s.is_empty() => format!("{s}: {line}"),
            _ => line,
        };
        // The list may wait long for its reader: neither many lines nor long ones.
        let line = if line.len() > 10_000 { line.chars().take(5_000).chain("...".chars()).collect() } else { line };
        if it.console.len() < 10_000 {
            it.console.push(line);
        }
        Ok(undef())
    };
    for (name, level) in [
        ("log", ""),
        ("info", ""),
        ("debug", ""),
        ("dir", ""),
        ("table", ""),
        ("group", ""),
        ("groupCollapsed", ""),
        ("trace", "trace"),
        ("warn", "warning"),
        ("error", "error"),
    ] {
        if let Ok(f) = it.native(name, 0, log, Value::str(level)) {
            it.define(con, name, Value::Obj(f));
        }
    }
    it.method(con, "assert", 0, |it, _, a, _| {
        if !a.first().is_some_and(|v| v.truthy()) {
            let line = format_log(it, a.get(1..).unwrap_or(&[]));
            it.console.push(format!("error: assertion failed: {line}"));
        }
        Ok(undef())
    });
    for n in ["groupEnd", "time", "timeEnd", "timeLog", "count", "countReset", "clear", "profile", "profileEnd"] {
        it.method(con, n, 0, |_, _, _, _| Ok(undef()));
    }

    it.global_fn("parseInt", 2, |it, _, mut a, _| {
        let s = it.to_string(&arg(&mut a, 0))?;
        let mut t = s.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        let neg = t.starts_with('-');
        t = t.strip_prefix(['-', '+']).unwrap_or(t);
        let mut radix = to_int32(it.to_number(&arg(&mut a, 1))?) as u32;
        if (radix == 0 || radix == 16)
            && let Some(r) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"))
        {
            t = r;
            radix = 16;
        }
        if radix == 0 {
            radix = 10;
        }
        if !(2..=36).contains(&radix) {
            return Ok(Value::Num(f64::NAN));
        }
        let end = t.find(|c: char| c.to_digit(radix).is_none()).unwrap_or(t.len());
        let t = &t[..end];
        if t.is_empty() {
            return Ok(Value::Num(f64::NAN));
        }
        let v = if radix == 10 { t.parse().unwrap_or(f64::NAN) } else { t.chars().fold(0.0, |v, c| v * radix as f64 + c.to_digit(radix).unwrap_or(0) as f64) };
        Ok(Value::Num(if neg { -v } else { v }))
    });
    it.global_fn("parseFloat", 1, |it, _, mut a, _| {
        let s = it.to_string(&arg(&mut a, 0))?;
        Ok(Value::Num(float_prefix(s.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}'))))
    });
    it.global_fn("isNaN", 1, |it, _, mut a, _| Ok(Value::Bool(it.to_number(&arg(&mut a, 0))?.is_nan())));
    it.global_fn("isFinite", 1, |it, _, mut a, _| Ok(Value::Bool(it.to_number(&arg(&mut a, 0))?.is_finite())));

    // The data are the characters left alone.
    let enc: NativeFn = |it, _, mut a, nc| {
        let s = it.to_string(&arg(&mut a, 0))?;
        let Value::Str(keep) = &nc.data else { return Ok(undef()) };
        let mut out = String::new();
        for c in char::decode_utf16(s.to_units()) {
            let Ok(c) = c else { return Err(uri_error(it)) };
            if c.is_ascii_alphanumeric() || keep.contains(c) {
                out.push(c);
                continue;
            }
            let mut b = [0u8; 4];
            for byte in c.encode_utf8(&mut b).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        Ok(Value::Str(JsStr::from_string(out)))
    };
    let dec: NativeFn = |it, _, mut a, nc| {
        let s = it.to_string(&arg(&mut a, 0))?;
        let Value::Str(keep) = &nc.data else { return Ok(undef()) };
        let mut out = String::new();
        let mut rest = s.as_str();
        while let Some(i) = rest.find('%') {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            let byte = |k: usize| rest.get(3 * k..3 * k + 3).filter(|h| h.starts_with('%')).and_then(|h| u8::from_str_radix(&h[1..], 16).ok());
            let Some(first) = byte(0) else { return Err(uri_error(it)) };
            let n = if first < 128 { 1 } else { first.leading_ones() as usize };
            let bytes: Option<Vec<u8>> = (0..n.min(4)).map(byte).collect();
            let Some(c) = bytes.as_deref().and_then(|b| core::str::from_utf8(b).ok()) else { return Err(uri_error(it)) };
            out.push_str(if keep.contains(c) { &rest[..3] } else { c });
            rest = &rest[3 * n..];
        }
        out.push_str(rest);
        Ok(Value::Str(JsStr::from_string(out)))
    };
    for (n, f, d) in [
        ("encodeURIComponent", enc, "-_.!~*'()"),
        ("encodeURI", enc, "-_.!~*'();/?:@&=+$,#"),
        ("decodeURIComponent", dec, ""),
        ("decodeURI", dec, ";/?:@&=+$,#"),
    ] {
        if let Ok(f) = it.native(n, 1, f, Value::str(d)) {
            it.define(g, n, Value::Obj(f));
        }
    }
    it.global_fn("escape", 1, |it, _, mut a, _| {
        let s = it.to_string(&arg(&mut a, 0))?;
        let mut out = String::new();
        for c in s.to_units() {
            match char::from_u32(c as u32) {
                Some(ch) if ch.is_ascii_alphanumeric() || "@*_+-./".contains(ch) => out.push(ch),
                _ if c < 256 => out.push_str(&format!("%{c:02X}")),
                _ => out.push_str(&format!("%u{c:04X}")),
            }
        }
        Ok(Value::Str(JsStr::from_string(out)))
    });
    it.global_fn("unescape", 1, |it, _, mut a, _| {
        let s = it.to_string(&arg(&mut a, 0))?;
        let u = s.to_units();
        let mut out = StrBuf::default();
        let mut i = 0;
        let hex = |i: usize, n: usize| u.get(i..i + n)?.iter().try_fold(0u16, |v, c| Some(v << 4 | char::from_u32(*c as u32)?.to_digit(16)? as u16));
        while i < u.len() {
            let (c, n) = match (u[i], u.get(i + 1)) {
                (37, Some(117)) if hex(i + 2, 4).is_some() => (hex(i + 2, 4), 6),
                (37, _) if hex(i + 1, 2).is_some() => (hex(i + 1, 2), 3),
                (c, _) => (Some(c), 1),
            };
            out.push_unit(c.unwrap_or(0));
            i += n;
        }
        Ok(Value::Str(out.finish()))
    });
    it.global_fn("eval", 1, |it, _, mut a, _| {
        // Always as if called indirectly: in the global scope.
        let Value::Str(s) = arg(&mut a, 0) else { return Ok(a.first().cloned().unwrap_or_default()) };
        it.eval(&s)
    });

    let timer: NativeFn = |it, _, mut a, nc| {
        let f = arg(&mut a, 0);
        if !it.is_callable(&f) {
            return Err(it.type_error("timer callback is not a function (strings are not run)"));
        }
        let delay = match arg(&mut a, 1) {
            Value::Undefined => 0.0,
            v => it.to_number(&v)?,
        };
        let every = matches!(nc.data, Value::Bool(true));
        let id = it.add_timer(f, delay, every, a.into_iter().skip(2).collect())?;
        Ok(Value::Num(id as f64))
    };
    for (n, every) in [("setTimeout", false), ("setInterval", true)] {
        if let Ok(f) = it.native(n, 2, timer, Value::Bool(every)) {
            it.define(g, n, Value::Obj(f));
        }
    }
    let clear: NativeFn = |it, _, mut a, _| {
        if let Value::Num(id) = arg(&mut a, 0) {
            it.timers.retain(|t| t.id as f64 != id);
        }
        Ok(undef())
    };
    for n in ["clearTimeout", "clearInterval", "cancelAnimationFrame", "cancelIdleCallback"] {
        it.global_fn(n, 1, clear);
    }
    it.global_fn("requestAnimationFrame", 1, |it, _, mut a, _| {
        let f = arg(&mut a, 0);
        it.callable(&f, "requestAnimationFrame")?;
        // The callback gets the time since the page started.
        let run = it.native(
            "",
            0,
            |it, _, _, nc| {
                let g = Value::Obj(it.global);
                let p = it.get(&g, "performance")?;
                let now = if p.is_nullish() {
                    Value::Num(it.now_ms)
                } else {
                    let f = it.get(&p, "now")?;
                    it.call(&f, p, Vec::new())?
                };
                it.call_task(&nc.data, Value::Undefined, vec![now])
            },
            f,
        )?;
        Ok(Value::Num(it.add_timer(Value::Obj(run), 16.0, false, Vec::new())? as f64))
    });
    it.global_fn("queueMicrotask", 1, |it, _, mut a, _| {
        let f = arg(&mut a, 0);
        it.callable(&f, "queueMicrotask")?;
        it.microtasks.push_back(Job::Call(f));
        Ok(undef())
    });
    it.global_fn("structuredClone", 1, |it, _, mut a, _| {
        let v = arg(&mut a, 0);
        clone_value(it, &v, &mut Vec::new())
    });
}

/// The longest prefix that is a decimal literal (or Infinity).
fn float_prefix(t: &str) -> f64 {
    let b = t.as_bytes();
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        i
    };
    let start = matches!(b.first(), Some(b'+' | b'-')) as usize;
    if t[start..].starts_with("Infinity") {
        return if b[0] == b'-' { f64::NEG_INFINITY } else { f64::INFINITY };
    }
    let mut i = digits(start);
    let mut any = i > start;
    if b.get(i) == Some(&b'.') {
        let j = digits(i + 1);
        any |= j > i + 1;
        i = j;
    }
    if !any {
        return f64::NAN;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let s = i + 1 + matches!(b.get(i + 1), Some(b'+' | b'-')) as usize;
        let j = digits(s);
        if j > s {
            i = j;
        }
    }
    t[..i].parse().unwrap_or(f64::NAN)
}

fn format_log(it: &mut Interp, a: &[Value]) -> String {
    let mut out = String::new();
    let mut rest = a;
    // `%s`, `%d`, `%o` and the like in the first argument; `%c` is styling.
    if let Some(Value::Str(f)) = a.first()
        && f.contains('%')
        && a.len() > 1
    {
        rest = &a[1..];
        let mut it2 = f.chars().peekable();
        while let Some(c) = it2.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match it2.peek().copied() {
                Some('%') => out.push('%'),
                Some(k @ ('s' | 'd' | 'i' | 'f' | 'o' | 'O' | 'j' | 'c')) if !rest.is_empty() => {
                    if k != 'c' {
                        out.push_str(&it.display(&rest[0]));
                    }
                    rest = &rest[1..];
                }
                _ => {
                    out.push('%');
                    continue;
                }
            }
            it2.next();
        }
    }
    for v in rest {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&it.display(v));
    }
    out
}

fn uri_error(it: &mut Interp) -> Ctl {
    Ctl::Throw(it.make_error(it.protos.uri_error, "URI malformed"))
}

/// The structured clone algorithm for the library's own kinds of object.
fn clone_value(it: &mut Interp, v: &Value, seen: &mut Vec<(ObjId, ObjId)>) -> Res {
    let id = match v {
        Value::Obj(o) => *o,
        Value::Sym(_) => return Err(it.type_error("a symbol could not be cloned")),
        v => return Ok(v.clone()),
    };
    if let Some(x) = seen.iter().find(|s| s.0 == id) {
        return Ok(Value::Obj(x.1));
    }
    it.deep()?;
    it.steps += seen.len() as u64;
    it.check_steps()?;
    let p = it.protos;
    let (kind, proto) = match &it.obj(id).kind {
        Kind::Ordinary | Kind::Arguments => (Kind::Ordinary, p.object),
        Kind::Array(a) => (Kind::Array(vec![Value::Empty; a.len()]), p.array),
        Kind::Prim(x) if !matches!(x, Value::Sym(_)) => (Kind::Prim(x.clone()), it.proto_of_value(x).unwrap_or(p.object)),
        Kind::Error => (Kind::Error, it.obj(id).proto.unwrap_or(p.error)),
        Kind::Date(t) => (Kind::Date(*t), p.date),
        Kind::RegExp(r) => (Kind::RegExp(r.clone()), p.regexp),
        Kind::Map(_) => (Kind::Map(Default::default()), p.map),
        Kind::Set(_) => (Kind::Set(Default::default()), p.set),
        Kind::Buffer(b) => (Kind::Buffer(b.clone()), p.buffer),
        Kind::Typed(t) => {
            let mut t = **t;
            let proto = it.obj(id).proto.unwrap_or(p.typed_array);
            let Value::Obj(b) = clone_value(it, &Value::Obj(t.buf), seen)? else { return Ok(undef()) };
            t.buf = b;
            (Kind::Typed(alloc::boxed::Box::new(t)), proto)
        }
        _ => {
            let s = it.display_short(v);
            return Err(it.type_error(&format!("{s} could not be cloned")));
        }
    };
    let copy = it.alloc(kind, Some(proto))?;
    seen.push((id, copy));
    let pairs = match &it.obj(id).kind {
        Kind::Map(m) | Kind::Set(m) => m.entries.iter().filter(|e| !matches!(e.0, Value::Empty)).cloned().collect(),
        _ => Vec::new(),
    };
    for (k, x) in pairs {
        let (k, x) = (clone_value(it, &k, seen)?, clone_value(it, &x, seen)?);
        if let Kind::Map(m) | Kind::Set(m) = &mut it.obj_mut(copy).kind {
            m.set(k, x);
        }
    }
    if matches!(it.obj(id).kind, Kind::Typed(_)) {
        return Ok(Value::Obj(copy));
    }
    if matches!(it.obj(id).kind, Kind::Error) {
        for n in [names::MESSAGE, names::STACK] {
            if let Some(p) = it.own(id, PropKey::atom(n)) {
                it.obj_mut(copy).props.push(p.key, p.v, p.flags);
            }
        }
    }
    for k in it.enum_keys(id)? {
        let x = it.get_obj(id, k, v)?;
        let x = clone_value(it, &x, seen)?;
        it.define_own(copy, k, Desc::data(x, PLAIN))?;
    }
    Ok(Value::Obj(copy))
}
