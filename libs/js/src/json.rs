//! JSON.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::heap::*;
use crate::interp::*;
use crate::names;
use crate::value::*;

type R<T> = Result<T, Ctl>;

pub fn install(it: &mut Interp) {
    let j = it.start_object();
    let g = it.global;
    it.define(g, "JSON", Value::Obj(j));
    it.tag(j, "JSON");
    it.method(j, "parse", 2, |it, _, mut a, _| {
        let s = it.to_string(&arg(&mut a, 0))?;
        let u = s.to_units();
        let mut p = Parser { s: &u, i: 0 };
        let v = p.value(it)?;
        p.ws();
        if p.i < p.s.len() {
            return Err(p.err(it));
        }
        let f = arg(&mut a, 1);
        if it.is_callable(&f) {
            let root = it.new_object()?;
            it.put_key(root, PropKey::atom(names::EMPTY), v)?;
            return revive(it, &f, root, PropKey::atom(names::EMPTY));
        }
        Ok(v)
    });
    it.method(j, "stringify", 3, |it, _, mut a, _| {
        let (v, f) = (arg(&mut a, 0), arg(&mut a, 1));
        let mut space = arg(&mut a, 2);
        if let Value::Obj(o) = space
            && let Kind::Prim(p) = &it.obj(o).kind
        {
            space = p.clone();
        }
        let indent = match space {
            Value::Num(n) => JsStr::from_string(" ".repeat(n.clamp(0.0, 10.0) as usize)),
            Value::Str(s) => s.slice(0, s.units().min(10)),
            _ => JsStr::from(""),
        };
        let mut w = Writer { f: Value::Undefined, allow: None, indent, stack: Vec::new(), out: StrBuf::default() };
        if it.is_callable(&f) {
            w.f = f;
        } else if it.is_array(&f)? {
            let mut allow = Vec::new();
            for x in it.array_like(&f)? {
                let prim = matches!(x, Value::Str(_) | Value::Num(_)) || matches!(&x, Value::Obj(o) if matches!(it.obj(*o).kind, Kind::Prim(_)));
                if prim {
                    let s = it.to_string(&x)?;
                    let k = it.str_key(&s);
                    if !allow.contains(&k) {
                        allow.push(k);
                    }
                }
            }
            w.allow = Some(allow);
        }
        let v = if matches!(w.f, Value::Undefined) {
            w.prepare(it, None, PropKey::atom(names::EMPTY), v)?
        } else {
            let holder = it.new_object()?;
            it.put_key(holder, PropKey::atom(names::EMPTY), v.clone())?;
            w.prepare(it, Some(holder), PropKey::atom(names::EMPTY), v)?
        };
        Ok(if w.value(it, v)? { Value::Str(w.out.finish()) } else { Value::Undefined })
    });
}

fn revive(it: &mut Interp, f: &Value, holder: ObjId, k: PropKey) -> Res {
    it.deep()?;
    it.check_steps()?;
    let v = it.get_obj(holder, k, &Value::Obj(holder))?;
    if let Value::Obj(o) = v {
        for k in it.enum_keys(o)? {
            let x = revive(it, f, o, k)?;
            if matches!(x, Value::Undefined) {
                it.delete_key(o, k)?;
            } else {
                it.put_key(o, k, x)?;
            }
        }
    }
    let k = it.key_text(k);
    it.call(f, Value::Obj(holder), vec![Value::Str(k), v])
}

struct Parser<'a> {
    s: &'a [u16],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> u16 {
        self.s.get(self.i).copied().unwrap_or(0)
    }
    fn ws(&mut self) {
        while matches!(self.peek(), 32 | 9 | 10 | 13) {
            self.i += 1;
        }
    }
    fn err(&self, it: &mut Interp) -> Ctl {
        if self.i >= self.s.len() {
            it.syntax_error("unexpected end of JSON input")
        } else {
            it.syntax_error(&format!("unexpected token in JSON at position {}", self.i))
        }
    }
    fn word(&mut self, it: &mut Interp, w: &str, v: Value) -> Res {
        for c in w.bytes() {
            if self.peek() != c as u16 {
                return Err(self.err(it));
            }
            self.i += 1;
        }
        Ok(v)
    }
    /// After an element: true to go on, false at the closing bracket.
    fn more(&mut self, it: &mut Interp, close: u8) -> R<bool> {
        self.ws();
        let c = self.peek();
        if c != 44 && c != close as u16 {
            return Err(self.err(it));
        }
        self.i += 1;
        Ok(c == 44)
    }

    fn value(&mut self, it: &mut Interp) -> Res {
        self.ws();
        match self.peek() {
            123 => {
                it.deep()?;
                self.i += 1;
                let o = it.new_object()?;
                self.ws();
                if self.peek() == 125 {
                    self.i += 1;
                    return Ok(Value::Obj(o));
                }
                loop {
                    self.ws();
                    if self.peek() != 34 {
                        return Err(self.err(it));
                    }
                    let k = self.string(it)?;
                    let k = it.str_key(&k);
                    self.ws();
                    if self.peek() != 58 {
                        return Err(self.err(it));
                    }
                    self.i += 1;
                    let v = self.value(it)?;
                    it.obj_mut(o).props.set(k, v, PLAIN);
                    if !self.more(it, b'}')? {
                        return Ok(Value::Obj(o));
                    }
                }
            }
            91 => {
                it.deep()?;
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.peek() == 93 {
                    self.i += 1;
                    return it.new_array(v);
                }
                loop {
                    v.push(self.value(it)?);
                    if !self.more(it, b']')? {
                        return it.new_array(v);
                    }
                }
            }
            34 => Ok(Value::Str(self.string(it)?)),
            116 => self.word(it, "true", Value::Bool(true)),
            102 => self.word(it, "false", Value::Bool(false)),
            110 => self.word(it, "null", Value::Null),
            45 | 48..=57 => self.number(it),
            _ => Err(self.err(it)),
        }
    }
    fn number(&mut self, it: &mut Interp) -> Res {
        let start = self.i;
        self.i += (self.peek() == 45) as usize;
        let first = self.i;
        self.digits(it)?;
        if self.s[first] == 48 && self.i - first > 1 {
            self.i = first + 1;
            return Err(self.err(it));
        }
        if self.peek() == 46 {
            self.i += 1;
            self.digits(it)?;
        }
        if matches!(self.peek(), 69 | 101) {
            self.i += 1;
            self.i += matches!(self.peek(), 43 | 45) as usize;
            self.digits(it)?;
        }
        let t: String = self.s[start..self.i].iter().map(|c| *c as u8 as char).collect();
        Ok(Value::Num(t.parse().unwrap_or(f64::NAN)))
    }
    fn digits(&mut self, it: &mut Interp) -> R<()> {
        let start = self.i;
        while matches!(self.peek(), 48..=57) {
            self.i += 1;
        }
        if self.i == start { Err(self.err(it)) } else { Ok(()) }
    }
    fn string(&mut self, it: &mut Interp) -> R<JsStr> {
        self.i += 1;
        let start = self.i;
        let mut out: Option<Vec<u16>> = None;
        loop {
            let c = self.peek();
            match c {
                34 => {
                    let s = JsStr::from_units(out.as_deref().unwrap_or(&self.s[start..self.i]));
                    self.i += 1;
                    return Ok(s);
                }
                92 => {
                    let out = out.get_or_insert_with(|| self.s[start..self.i].to_vec());
                    self.i += 1;
                    let e = self.s.get(self.i).copied().unwrap_or(0);
                    out.push(match e {
                        34 | 92 | 47 => e,
                        98 => 8,
                        102 => 12,
                        110 => 10,
                        114 => 13,
                        116 => 9,
                        117 => {
                            let h = self
                                .s
                                .get(self.i + 1..self.i + 5)
                                .and_then(|h| h.iter().try_fold(0, |v, c| Some(v << 4 | char::from_u32(*c as u32)?.to_digit(16)?)));
                            let Some(h) = h else { return Err(self.err(it)) };
                            self.i += 4;
                            h as u16
                        }
                        _ => return Err(self.err(it)),
                    });
                    self.i += 1;
                }
                0..=31 => return Err(self.err(it)),
                _ => {
                    if let Some(o) = &mut out {
                        o.push(c);
                    }
                    self.i += 1;
                }
            }
        }
    }
}

struct Writer {
    /// The replacer function.
    f: Value,
    allow: Option<Vec<PropKey>>,
    indent: JsStr,
    stack: Vec<ObjId>,
    out: StrBuf,
}

impl Writer {
    /// `toJSON`, the replacer, and unwrapping of a value before it is written.
    fn prepare(&mut self, it: &mut Interp, holder: Option<ObjId>, k: PropKey, mut v: Value) -> Res {
        if matches!(v, Value::Obj(_) | Value::BigInt(_)) {
            let f = it.get_atom(&v, names::TO_JSON)?;
            if it.is_callable(&f) {
                let k = it.key_text(k);
                v = it.call(&f, v, vec![Value::Str(k)])?;
            }
        }
        if let (Some(h), false) = (holder, matches!(self.f, Value::Undefined)) {
            let k = it.key_text(k);
            v = it.call(&self.f, Value::Obj(h), vec![Value::Str(k), v])?;
        }
        if let Value::Obj(o) = v
            && let Kind::Prim(p) = &it.obj(o).kind
        {
            return Ok(match p {
                Value::Num(_) => Value::Num(it.to_number(&v)?),
                Value::Str(_) => Value::Str(it.to_string(&v)?),
                p => p.clone(),
            });
        }
        Ok(v)
    }
    fn line(&mut self) {
        if !self.indent.is_empty() {
            self.out.push_unit(10);
            (0..self.stack.len()).for_each(|_| self.out.push(&self.indent));
        }
    }
    /// Write a prepared value; false if it has no JSON form.
    fn value(&mut self, it: &mut Interp, v: Value) -> R<bool> {
        let id = match &v {
            Value::Null => {
                self.out.push_str("null");
                return Ok(true);
            }
            Value::Bool(b) => {
                self.out.push_str(if *b { "true" } else { "false" });
                return Ok(true);
            }
            Value::Num(n) => {
                if n.is_finite() {
                    self.out.push_str(&num_to_string(*n));
                } else {
                    self.out.push_str("null");
                }
                return Ok(true);
            }
            Value::Str(s) => {
                quote(s, &mut self.out);
                return Ok(true);
            }
            Value::BigInt(_) => return Err(it.type_error("do not know how to serialize a BigInt")),
            Value::Obj(o) if !it.is_callable(&v) => *o,
            _ => return Ok(false),
        };
        if self.stack.contains(&id) {
            return Err(it.type_error("converting circular structure to JSON"));
        }
        it.deep()?;
        if self.out.len() > MAX_STRING {
            return Err(it.range_error("invalid string length"));
        }
        it.steps += 1;
        it.check_steps()?;
        self.stack.push(id);
        let holder = Some(id);
        let mut any = false;
        if it.is_array(&v)? {
            self.out.push_unit(91);
            let n = it.length_of(&v)?;
            for i in 0..n {
                let k = it.to_key(&Value::Num(i as f64))?;
                let x = it.get_key(&v, k)?;
                let x = self.prepare(it, holder, k, x)?;
                if any {
                    self.out.push_unit(44);
                }
                any = true;
                self.line();
                if !self.value(it, x)? {
                    self.out.push_str("null");
                }
            }
            self.stack.pop();
            if any {
                self.line();
            }
            self.out.push_unit(93);
        } else {
            self.out.push_unit(123);
            let keys = match &self.allow {
                Some(k) => k.clone(),
                None => it.enum_keys(id)?,
            };
            for k in keys {
                let x = it.get_obj(id, k, &v)?;
                let x = self.prepare(it, holder, k, x)?;
                if matches!(x, Value::Undefined | Value::Sym(_)) || it.is_callable(&x) {
                    continue;
                }
                if any {
                    self.out.push_unit(44);
                }
                any = true;
                self.line();
                quote(&it.key_text(k), &mut self.out);
                self.out.push_unit(58);
                if !self.indent.is_empty() {
                    self.out.push_unit(32);
                }
                self.value(it, x)?;
            }
            self.stack.pop();
            if any {
                self.line();
            }
            self.out.push_unit(125);
        }
        Ok(true)
    }
}
