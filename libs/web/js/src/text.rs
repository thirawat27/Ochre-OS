//! String and RegExp.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use crate::builtins::*;
use crate::heap::*;
use crate::interp::*;
use crate::names::{self, sym};
use crate::regex::{Groups, Regex};
use crate::value::*;

type R<T> = Result<T, Ctl>;

fn this_str(it: &mut Interp, this: &Value) -> R<JsStr> {
    if this.is_nullish() {
        return Err(it.type_error("String.prototype method called on null or undefined"));
    }
    it.to_string(this)
}
fn str_arg(it: &mut Interp, a: &mut [Value], i: usize) -> R<JsStr> {
    let v = arg(a, i);
    it.to_string(&v)
}
fn is_space(c: u16) -> bool {
    char::from_u32(c as u32).is_some_and(|c| c.is_whitespace() && c != '\u{85}' || c == '\u{feff}')
}
fn trim(s: &JsStr, start: bool, end: bool) -> JsStr {
    let (mut a, mut b) = (0, s.units());
    while start && a < b && s.unit(a).is_some_and(is_space) {
        a += 1;
    }
    while end && b > a && s.unit(b - 1).is_some_and(is_space) {
        b -= 1;
    }
    s.slice(a, b)
}

fn regexp_of(it: &Interp, v: &Value) -> Option<Rc<Regex>> {
    match &it.obj(v.as_obj()?).kind {
        Kind::RegExp(r) => Some(r.clone()),
        _ => None,
    }
}

/// `$1`, `$<name>`, `$&` and the like in a replacement.
fn expand(it: &mut Interp, rep: &JsStr, s: &JsStr, (start, end): (usize, usize), g: &[Value], groups: &Value, out: &mut StrBuf) -> R<()> {
    let u = rep.to_units();
    let mut i = 0;
    while i < u.len() {
        if u[i] != 36 || i + 1 == u.len() {
            out.push_unit(u[i]);
            i += 1;
            continue;
        }
        let digit = |k: usize| u.get(k).filter(|c| (48..58).contains(*c)).map(|c| (*c - 48) as usize);
        match u[i + 1] {
            36 => out.push_unit(36),
            38 => {
                if let Some(Value::Str(m)) = g.first() {
                    out.push(m);
                }
            }
            96 => out.push(&s.slice(0, start)),
            39 => out.push(&s.slice(end.min(s.units()), s.units())),
            60 if !matches!(groups, Value::Undefined) => {
                if let Some(e) = u[i..].iter().position(|c| *c == 62) {
                    let k = it.str_key(&rep.slice(i + 2, i + e));
                    let v = it.get_key(groups, k)?;
                    if !matches!(v, Value::Undefined) {
                        let t = it.to_string(&v)?;
                        out.push(&t);
                    }
                    i += e + 1;
                    continue;
                }
                out.push_str("$<");
            }
            _ => {
                let one = digit(i + 1).filter(|n| (1..g.len()).contains(n));
                let two = digit(i + 1).zip(digit(i + 2)).map(|(a, b)| a * 10 + b).filter(|n| (1..g.len()).contains(n));
                match two.map(|n| (n, 3)).or(one.map(|n| (n, 2))) {
                    Some((n, len)) => {
                        if let Value::Str(t) = &g[n] {
                            out.push(t);
                        }
                        i += len;
                    }
                    None => {
                        out.push_unit(36);
                        i += 1;
                    }
                }
                continue;
            }
        }
        i += 2;
    }
    Ok(())
}

fn groups_object(it: &mut Interp, re: &Regex, vals: &[Value]) -> Res {
    if re.names.is_empty() {
        return Ok(Value::Undefined);
    }
    let o = it.alloc(Kind::Ordinary, None)?;
    for (n, g) in &re.names {
        it.put(o, n, vals.get(*g).cloned().unwrap_or_default());
    }
    Ok(Value::Obj(o))
}
fn group_values(s: &JsStr, g: &Groups) -> Vec<Value> {
    g.iter().map(|x| x.map_or(Value::Undefined, |(a, b)| Value::Str(s.slice(a, b)))).collect()
}

/// The array `exec` returns.
fn match_result(it: &mut Interp, re: &Regex, s: &JsStr, g: &Groups) -> Res {
    let vals = group_values(s, g);
    let groups = groups_object(it, re, &vals)?;
    let v = it.new_array(vals)?;
    let Value::Obj(o) = v else { return Ok(v) };
    let p = &mut it.obj_mut(o).props;
    p.push(PropKey::atom(names::INDEX), Value::Num(g[0].map_or(0, |x| x.0) as f64), PLAIN);
    p.push(PropKey::atom(names::INPUT), Value::Str(s.clone()), PLAIN);
    p.push(PropKey::atom(names::GROUPS), groups, PLAIN);
    if re.indices {
        let mut list = Vec::new();
        for x in g {
            list.push(match x {
                Some((a, b)) => it.new_array(alloc::vec![Value::Num(*a as f64), Value::Num(*b as f64)])?,
                None => Value::Undefined,
            });
        }
        let groups = groups_object(it, re, &list)?;
        let ix = it.new_array(list)?;
        if let Value::Obj(i) = ix {
            it.obj_mut(i).props.push(PropKey::atom(names::GROUPS), groups, PLAIN);
        }
        it.obj_mut(o).props.push(PropKey::atom(names::INDICES), ix, PLAIN);
    }
    Ok(v)
}

/// Match with `lastIndex` as `exec` does.
fn exec_raw(it: &mut Interp, this: &Value, re: &Regex, s: &JsStr) -> R<Option<Groups>> {
    let k = PropKey::atom(names::LAST_INDEX);
    let moving = re.global || re.sticky;
    let at = if moving {
        let v = it.get_key(this, k)?;
        it.to_length(&v)?
    } else {
        0
    };
    it.steps += 20;
    it.check_steps()?;
    let m = if at > s.units() { None } else { re.exec(s, at) };
    if moving {
        let end = m.as_ref().and_then(|g| g[0]).map_or(0, |g| g.1);
        it.set_key(this, k, Value::Num(end as f64), true)?;
    }
    Ok(m)
}
/// Step over an empty match so that a loop makes progress.
fn advance(re: &Regex, s: &JsStr, i: usize) -> usize {
    step_over(s, i, re.unicode)
}
fn step_over(s: &JsStr, i: usize, unicode: bool) -> usize {
    let pair = unicode && s.unit(i).is_some_and(|c| (0xd800..0xdc00).contains(&c)) && s.unit(i + 1).is_some_and(|c| (0xdc00..0xe000).contains(&c));
    i + 1 + pair as usize
}

fn all_matches(it: &mut Interp, re: &Regex, s: &JsStr, from: usize, once: bool) -> R<Vec<Groups>> {
    let mut out = Vec::new();
    let mut at = from;
    while at <= s.units()
        && let Some(g) = re.exec(s, at)
    {
        let (a, b) = g[0].unwrap_or((at, at));
        out.push(g);
        if once {
            break;
        }
        at = if a == b { advance(re, s, b) } else { b };
        it.steps += 10;
        it.check_steps()?;
        if out.len() > MAX_ARRAY {
            return Err(it.range_error("invalid array length"));
        }
    }
    Ok(out)
}

fn replace(it: &mut Interp, this: Value, mut a: Vec<Value>, all: bool) -> Res {
    if this.is_nullish() {
        return Err(it.type_error("String.prototype.replace called on null or undefined"));
    }
    let pat = arg(&mut a, 0);
    let mut rep = arg(&mut a, 1);
    let re = regexp_of(it, &pat);
    let s = it.to_string(&this)?;
    let call = it.is_callable(&rep);
    let found: Vec<Groups> = match &re {
        Some(re) => {
            if all && !re.global {
                return Err(it.type_error("replaceAll must be called with a global RegExp"));
            }
            if re.global {
                it.set_key(&pat, PropKey::atom(names::LAST_INDEX), Value::Num(0.0), true)?;
                all_matches(it, re, &s, 0, false)?
            } else {
                exec_raw(it, &pat, re, &s)?.into_iter().collect()
            }
        }
        None => {
            let p = it.to_string(&pat)?;
            let mut v = Vec::new();
            let mut at = 0;
            while let Some(i) = s.find(&p, at) {
                v.push(alloc::vec![Some((i, i + p.units()))]);
                at = i + p.units().max(1);
                if !all || at > s.units() {
                    break;
                }
            }
            v
        }
    };
    if !call {
        rep = Value::Str(it.to_string(&rep)?);
    }
    if found.is_empty() {
        return Ok(Value::Str(s));
    }
    let mut out = StrBuf::default();
    let mut last = 0;
    for g in found {
        let (start, end) = g[0].unwrap_or((0, 0));
        out.push(&s.slice(last, start));
        last = end;
        let vals = group_values(&s, &g);
        let groups = match &re {
            Some(re) => groups_object(it, re, &vals)?,
            None => Value::Undefined,
        };
        put(it, &rep, &s, (start, end), vals, groups, &mut out)?;
    }
    out.push(&s.slice(last, s.units()));
    Ok(Value::Str(out.finish()))
}

/// What stands in the place of a match: `rep` is a function, or a string with `$1` and the like.
fn put(it: &mut Interp, rep: &Value, s: &JsStr, at: (usize, usize), mut vals: Vec<Value>, groups: Value, out: &mut StrBuf) -> R<()> {
    if let Value::Str(r) = rep {
        expand(it, r, s, at, &vals, &groups, out)?;
    } else {
        vals.push(Value::Num(at.0 as f64));
        vals.push(Value::Str(s.clone()));
        if !matches!(groups, Value::Undefined) {
            vals.push(groups);
        }
        let r = it.call(rep, Value::Undefined, vals)?;
        let r = it.to_string(&r)?;
        out.push(&r);
    }
    if out.len() > MAX_STRING {
        return Err(it.range_error("invalid string length"));
    }
    Ok(())
}

fn split(it: &mut Interp, this: Value, mut a: Vec<Value>) -> Res {
    let s = this_str(it, &this)?;
    let limit = match arg(&mut a, 1) {
        Value::Undefined => u32::MAX as usize,
        v => to_uint32(it.to_number(&v)?) as usize,
    };
    let sep = arg(&mut a, 0);
    let mut out = Vec::new();
    if limit == 0 {
        return it.new_array(out);
    }
    if matches!(sep, Value::Undefined) {
        return it.new_array(alloc::vec![Value::Str(s)]);
    }
    if let Some(re) = regexp_of(it, &sep) {
        if s.is_empty() {
            return it.new_array(if re.exec(&s, 0).is_some() { out } else { alloc::vec![Value::Str(s)] });
        }
        let mut last = 0;
        let mut at = 0;
        while at < s.units()
            && let Some(g) = re.exec(&s, at)
        {
            let (a, b) = g[0].unwrap_or((at, at));
            if a >= s.units() {
                break;
            }
            // An empty match at the end of the last piece separates nothing.
            if b == last && a == b {
                at = advance(&re, &s, at);
                continue;
            }
            out.push(Value::Str(s.slice(last, a)));
            out.extend(group_values(&s, &g).into_iter().skip(1));
            last = b;
            at = if a == b { advance(&re, &s, b) } else { b };
            it.steps += 10;
            it.check_steps()?;
            if out.len() >= limit {
                out.truncate(limit);
                return it.new_array(out);
            }
        }
        out.push(Value::Str(s.slice(last, s.units())));
        return it.new_array(out);
    }
    let sep = it.to_string(&sep)?;
    if sep.is_empty() {
        out.extend(s.to_units().into_iter().take(limit).map(|c| Value::Str(JsStr::from_unit(c))));
        return it.new_array(out);
    }
    let mut last = 0;
    while let Some(i) = s.find(&sep, last) {
        out.push(Value::Str(s.slice(last, i)));
        last = i + sep.units();
        if out.len() >= limit {
            return it.new_array(out);
        }
    }
    out.push(Value::Str(s.slice(last, s.units())));
    it.new_array(out)
}

fn pattern(it: &mut Interp, v: Value, flags: &str) -> R<(Value, Rc<Regex>)> {
    if let Some(r) = regexp_of(it, &v) {
        return Ok((v, r));
    }
    let src = if matches!(v, Value::Undefined) { JsStr::from("(?:)") } else { it.to_string(&v)? };
    let v = it.new_regexp(&src, &JsStr::from(flags), it.protos.regexp)?;
    match regexp_of(it, &v) {
        Some(r) => Ok((v, r)),
        None => Err(it.type_error("not a regular expression")),
    }
}

fn match_(it: &mut Interp, this: Value, mut a: Vec<Value>) -> Res {
    let s = this_str(it, &this)?;
    let (v, re) = pattern(it, arg(&mut a, 0), "")?;
    if !re.global {
        return Ok(match exec_raw(it, &v, &re, &s)? {
            Some(g) => match_result(it, &re, &s, &g)?,
            None => Value::Null,
        });
    }
    it.set_key(&v, PropKey::atom(names::LAST_INDEX), Value::Num(0.0), true)?;
    let list = all_matches(it, &re, &s, 0, false)?;
    if list.is_empty() {
        return Ok(Value::Null);
    }
    it.new_array(list.iter().filter_map(|g| g[0]).map(|(a, b)| Value::Str(s.slice(a, b))).collect())
}

fn match_all(it: &mut Interp, this: Value, mut a: Vec<Value>) -> Res {
    let s = this_str(it, &this)?;
    let (v, re) = pattern(it, arg(&mut a, 0), "g")?;
    let at = it.get_atom(&v, names::LAST_INDEX)?;
    let at = it.to_length(&at)?;
    let mut out = Vec::new();
    for g in all_matches(it, &re, &s, at, !re.global)? {
        out.push(match_result(it, &re, &s, &g)?);
    }
    let list = it.new_array(out)?;
    it.new_iter(list, IterWhat::Values)
}

fn search(it: &mut Interp, this: Value, mut a: Vec<Value>) -> Res {
    let s = this_str(it, &this)?;
    let (_, re) = pattern(it, arg(&mut a, 0), "")?;
    Ok(Value::Num(re.exec(&s, 0).and_then(|g| g[0]).map_or(-1.0, |g| g.0 as f64)))
}

// Strings ask a pattern for its method, and the methods of RegExp ask it for `exec`. Scripts replace
// both, and mend what they think is broken. Without that all is done at once by the functions above.

const MATCH: usize = 0;
const MATCH_ALL: usize = 1;
const REPLACE: usize = 2;
const SEARCH: usize = 3;
const SPLIT: usize = 4;

fn directly(it: &mut Interp, which: usize, this: Value, a: Vec<Value>) -> Res {
    match which {
        MATCH => match_(it, this, a),
        MATCH_ALL => match_all(it, this, a),
        REPLACE => replace(it, this, a, false),
        SEARCH => search(it, this, a),
        _ => split(it, this, a),
    }
}

fn pattern_method(it: &mut Interp, which: usize, pat: &Value) -> R<Option<Value>> {
    if !matches!(pat, Value::Obj(_)) {
        return Ok(None);
    }
    it.get_method(pat, PropKey::sym(sym::PATTERNS + which as u32))
}

/// A method of String that takes a pattern.
fn by_pattern(it: &mut Interp, which: usize, this: Value, mut a: Vec<Value>) -> Res {
    if this.is_nullish() {
        return Err(it.type_error("String.prototype method called on null or undefined"));
    }
    let pat = a.first().cloned().unwrap_or_default();
    if which == MATCH_ALL && regexp_of(it, &pat).is_some() && !flags_of(it, &pat)?.contains('g') {
        return Err(it.type_error("matchAll must be called with a global RegExp"));
    }
    match pattern_method(it, which, &pat)? {
        Some(f) => {
            a[0] = this;
            a.truncate(if matches!(which, REPLACE | SPLIT) { 2 } else { 1 });
            it.call(&f, pat, a)
        }
        None => directly(it, which, this, a),
    }
}

/// The same method of RegExp.
fn of_regexp(it: &mut Interp, which: usize, this: Value, mut a: Vec<Value>) -> Res {
    if !matches!(this, Value::Obj(_)) {
        return Err(it.type_error("this is not a RegExp object"));
    }
    let s = str_arg(it, &mut a, 0)?;
    let more = arg(&mut a, 1);
    if regexp_of(it, &this).is_some() && it.get_atom(&this, names::EXEC)?.as_obj() == it.regexp_exec {
        return directly(it, which, Value::Str(s), alloc::vec![this, more]);
    }
    match which {
        MATCH => {
            let flags = flags_of(it, &this)?;
            if !flags.contains('g') {
                return exec(it, &this, &s);
            }
            let mut out = Vec::new();
            each(it, &this, &s, &flags, |it, m| {
                let t = it.get(m, "0")?;
                out.push(Value::Str(it.to_string(&t)?));
                Ok(())
            })?;
            if out.is_empty() { Ok(Value::Null) } else { it.new_array(out) }
        }
        MATCH_ALL => {
            let flags = flags_of(it, &this)?;
            let at = it.get_atom(&this, names::LAST_INDEX)?;
            let at = it.to_length(&at)?;
            let copy = another(it, &this, &flags)?;
            it.set_key(&copy, PropKey::atom(names::LAST_INDEX), Value::Num(at as f64), true)?;
            let mut out = Vec::new();
            each_from(it, &copy, &s, &flags, |_, m| {
                out.push(m.clone());
                Ok(())
            })?;
            let list = it.new_array(out)?;
            it.new_iter(list, IterWhat::Values)
        }
        REPLACE => replace_by_exec(it, &this, &s, more),
        SEARCH => {
            let k = PropKey::atom(names::LAST_INDEX);
            let old = it.get_key(&this, k)?;
            it.set_key(&this, k, Value::Num(0.0), true)?;
            let m = exec(it, &this, &s)?;
            it.set_key(&this, k, old, true)?;
            if m.is_nullish() { Ok(Value::Num(-1.0)) } else { it.get_atom(&m, names::INDEX) }
        }
        _ => split_by_exec(it, &this, &s, more),
    }
}

fn flags_of(it: &mut Interp, re: &Value) -> R<JsStr> {
    let f = it.get(re, "flags")?;
    it.to_string(&f)
}

/// The method `exec` of whatever this is.
fn exec(it: &mut Interp, re: &Value, s: &JsStr) -> Res {
    it.steps += 20;
    it.check_steps()?;
    let f = it.get_atom(re, names::EXEC)?;
    if !it.is_callable(&f) {
        return exec_itself(it, re, s);
    }
    let m = it.call(&f, re.clone(), alloc::vec![Value::Str(s.clone())])?;
    if !matches!(m, Value::Obj(_) | Value::Null) {
        return Err(it.type_error("exec must return an object or null"));
    }
    Ok(m)
}

fn exec_itself(it: &mut Interp, this: &Value, s: &JsStr) -> Res {
    let re = this_re(it, this)?;
    Ok(match exec_raw(it, this, &re, s)? {
        Some(g) => match_result(it, &re, s, &g)?,
        None => Value::Null,
    })
}

/// All matches from the beginning if there is the flag `g`, else the first one.
fn each(it: &mut Interp, re: &Value, s: &JsStr, flags: &JsStr, f: impl FnMut(&mut Interp, &Value) -> R<()>) -> R<()> {
    if flags.contains('g') {
        it.set_key(re, PropKey::atom(names::LAST_INDEX), Value::Num(0.0), true)?;
    }
    each_from(it, re, s, flags, f)
}

fn each_from(it: &mut Interp, re: &Value, s: &JsStr, flags: &JsStr, mut f: impl FnMut(&mut Interp, &Value) -> R<()>) -> R<()> {
    let k = PropKey::atom(names::LAST_INDEX);
    for _ in 0..MAX_ARRAY {
        let m = exec(it, re, s)?;
        if m.is_nullish() {
            return Ok(());
        }
        f(it, &m)?;
        if !flags.contains('g') {
            return Ok(());
        }
        let t = it.get(&m, "0")?;
        if it.to_string(&t)?.is_empty() {
            let at = it.get_key(re, k)?;
            let at = it.to_length(&at)?;
            it.set_key(re, k, Value::Num(step_over(s, at, is_unicode(flags)) as f64), true)?;
        }
    }
    Err(it.range_error("invalid array length"))
}

fn is_unicode(flags: &JsStr) -> bool {
    flags.contains('u') || flags.contains('v')
}

/// A RegExp like this one, made by what its constructor names for that.
fn another(it: &mut Interp, re: &Value, flags: &JsStr) -> Res {
    let proto = Value::Obj(it.protos.regexp);
    let mut c = it.get(re, "constructor")?;
    if !matches!(c, Value::Undefined) {
        c = it.get_key(&c, PropKey::sym(sym::SPECIES))?;
    }
    if c.is_nullish() {
        c = it.get(&proto, "constructor")?;
    }
    it.construct(&c, alloc::vec![re.clone(), Value::Str(flags.clone())], None)
}

fn replace_by_exec(it: &mut Interp, re: &Value, s: &JsStr, mut rep: Value) -> Res {
    if !it.is_callable(&rep) {
        rep = Value::Str(it.to_string(&rep)?);
    }
    let flags = flags_of(it, re)?;
    let mut all = Vec::new();
    each(it, re, s, &flags, |_, m| {
        all.push(m.clone());
        Ok(())
    })?;
    let mut out = StrBuf::default();
    let mut last = 0;
    for m in all {
        let n = it.get(&m, "length")?;
        let n = it.to_length(&n)?.clamp(1, MAX_ARRAY);
        let mut vals = Vec::new();
        for i in 0..n {
            let v = it.get(&m, &format!("{i}"))?;
            vals.push(if i > 0 && matches!(v, Value::Undefined) { v } else { Value::Str(it.to_string(&v)?) });
            it.steps += 1;
            it.check_steps()?;
        }
        let at = it.get_atom(&m, names::INDEX)?;
        let at = it.to_int(&at)?.clamp(0.0, s.units() as f64) as usize;
        let end = at + if let Value::Str(t) = &vals[0] { t.units() } else { 0 };
        let groups = it.get_atom(&m, names::GROUPS)?;
        let mut piece = StrBuf::default();
        put(it, &rep, s, (at, end), vals, groups, &mut piece)?;
        if at >= last {
            out.push(&s.slice(last, at));
            out.push(&piece.finish());
            last = end;
        }
        if out.len() > MAX_STRING {
            return Err(it.range_error("invalid string length"));
        }
    }
    out.push(&s.slice(last.min(s.units()), s.units()));
    Ok(Value::Str(out.finish()))
}

fn split_by_exec(it: &mut Interp, re: &Value, s: &JsStr, limit: Value) -> Res {
    let flags = flags_of(it, re)?;
    let sticky = if flags.contains('y') { flags.clone() } else { JsStr::from_string(format!("{flags}y")) };
    let re = another(it, re, &sticky)?;
    let limit = match limit {
        Value::Undefined => u32::MAX as usize,
        v => to_uint32(it.to_number(&v)?) as usize,
    };
    let mut out = Vec::new();
    if limit == 0 {
        return it.new_array(out);
    }
    if s.is_empty() {
        if exec(it, &re, s)?.is_nullish() {
            out.push(Value::Str(s.clone()));
        }
        return it.new_array(out);
    }
    let k = PropKey::atom(names::LAST_INDEX);
    let (mut last, mut at) = (0, 0);
    while at < s.units() {
        it.set_key(&re, k, Value::Num(at as f64), true)?;
        let m = exec(it, &re, s)?;
        let end = it.get_key(&re, k)?;
        let end = it.to_length(&end)?.min(s.units());
        if m.is_nullish() || end == last {
            at = step_over(s, at, is_unicode(&flags));
            continue;
        }
        out.push(Value::Str(s.slice(last, at)));
        let n = it.get(&m, "length")?;
        for i in 1..it.to_length(&n)?.clamp(1, MAX_ARRAY) {
            out.push(it.get(&m, &format!("{i}"))?);
        }
        if out.len() >= limit {
            out.truncate(limit);
            return it.new_array(out);
        }
        // An `exec` of a script may go back; this does not.
        last = end;
        at = end.max(at + usize::from(end < at));
    }
    out.push(Value::Str(s.slice(last, s.units())));
    it.new_array(out)
}

fn pad(it: &mut Interp, this: Value, mut a: Vec<Value>, start: bool) -> Res {
    let s = this_str(it, &this)?;
    let n = it.to_length(&arg(&mut a, 0))?;
    let fill = match arg(&mut a, 1) {
        Value::Undefined => JsStr::from(" "),
        v => it.to_string(&v)?,
    };
    if n <= s.units() || fill.is_empty() {
        return Ok(Value::Str(s));
    }
    if n > MAX_STRING {
        return Err(it.range_error("invalid string length"));
    }
    let more = n - s.units();
    let mut p = StrBuf::default();
    if !start {
        p.push(&s);
    }
    for _ in 0..more / fill.units() {
        p.push(&fill);
    }
    p.push(&fill.slice(0, more % fill.units()));
    if start {
        p.push(&s);
    }
    Ok(Value::Str(p.finish()))
}

/// Change the case of well-formed parts; lone surrogates stay.
fn map_case(s: &JsStr, f: fn(&str) -> String) -> Value {
    if let Flat::Ascii(t) = s.flat() {
        return Value::Str(JsStr::from_string(f(t)));
    }
    if char::decode_utf16(s.to_units()).all(|c| c.is_ok()) {
        return Value::Str(JsStr::from_string(f(s)));
    }
    let mut out = StrBuf::default();
    for c in char::decode_utf16(s.to_units()) {
        match c {
            Ok(c) => out.push_str(&f(c.encode_utf8(&mut [0; 4]))),
            Err(e) => out.push_unit(e.unpaired_surrogate()),
        }
    }
    Value::Str(out.finish())
}

/// A sort key close to the root collation: letters without case and marks
/// first; Thai leading vowels after the consonant they are read with.
fn collate(s: &JsStr) -> (Vec<u32>, Vec<u32>) {
    let mut cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i + 1 < cs.len() {
        if ('\u{e40}'..='\u{e44}').contains(&cs[i]) && ('\u{e01}'..='\u{e2e}').contains(&cs[i + 1]) {
            cs.swap(i, i + 1);
            i += 1;
        }
        i += 1;
    }
    let mut first = Vec::new();
    let mut second = Vec::new();
    for c in cs {
        // Thai tone marks and the like only matter between equal words.
        if ('\u{e47}'..='\u{e4e}').contains(&c) || ('\u{300}'..='\u{36f}').contains(&c) {
            second.push(c as u32);
            continue;
        }
        let (base, mark) = crate::normalize::base(c);
        let l = base.to_lowercase().next().unwrap_or(base);
        let class = if l.is_whitespace() {
            0
        } else if l.is_alphabetic() {
            3
        } else if l.is_numeric() {
            2
        } else {
            1
        };
        first.push(class << 24 | l as u32);
        second.push(mark << 1 | (base != l) as u32);
    }
    (first, second)
}

pub fn compare_text(a: &JsStr, b: &JsStr) -> core::cmp::Ordering {
    let ((a1, a2), (b1, b2)) = (collate(a), collate(b));
    a1.cmp(&b1).then(a2.cmp(&b2))
}

fn install_string(it: &mut Interp) {
    let sp = it.protos.string;
    let c = it.class(
        "String",
        1,
        |it, _, mut a, nc| {
            let s = match a.first() {
                None => JsStr::from(""),
                Some(Value::Sym(_)) if !nc.is_new => return Ok(Value::str(&it.display(&a[0]))),
                _ => it.to_string(&arg(&mut a, 0))?,
            };
            if nc.is_new { it.instance(nc, Kind::Prim(Value::Str(s)), it.protos.string) } else { Ok(Value::Str(s)) }
        },
        sp,
    );
    it.method(c, "fromCharCode", 1, |it, _, a, _| {
        let mut out = StrBuf::default();
        for x in &a {
            out.push_unit(to_uint32(it.to_number(x)?) as u16);
        }
        Ok(Value::Str(out.finish()))
    });
    it.method(c, "fromCodePoint", 1, |it, _, a, _| {
        let mut out = StrBuf::default();
        for x in &a {
            let n = it.to_number(x)?;
            if !is_int(n) || !(0.0..=1114111.0).contains(&n) {
                return Err(it.range_error("invalid code point"));
            }
            out.push_code(n as u32);
        }
        Ok(Value::Str(out.finish()))
    });
    it.method(c, "raw", 1, |it, _, a, _| {
        let raw = it.get_atom(a.first().unwrap_or(&Value::Undefined), names::RAW)?;
        let mut out = StrBuf::default();
        for (i, p) in it.array_like(&raw)?.iter().enumerate() {
            if i > 0
                && let Some(v) = a.get(i)
            {
                let s = it.to_string(v)?;
                out.push(&s);
            }
            let s = it.to_string(p)?;
            out.push(&s);
        }
        Ok(Value::Str(out.finish()))
    });
    let value: NativeFn = |it, this, _, _| match &this {
        Value::Str(_) => Ok(this),
        Value::Obj(o) => match &it.obj(*o).kind {
            Kind::Prim(v @ Value::Str(_)) => Ok(v.clone()),
            _ => Err(it.type_error("not a string")),
        },
        _ => Err(it.type_error("not a string")),
    };
    it.method(sp, "toString", 0, value);
    it.method(sp, "valueOf", 0, value);
    it.method(sp, "charAt", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let i = it.to_int(&arg(&mut a, 0))?;
        Ok(Value::Str(if i < 0.0 { JsStr::from("") } else { s.unit(i as usize).map_or(JsStr::from(""), JsStr::from_unit) }))
    });
    it.method(sp, "charCodeAt", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let i = it.to_int(&arg(&mut a, 0))?;
        Ok(Value::Num(if i < 0.0 { f64::NAN } else { s.unit(i as usize).map_or(f64::NAN, |c| c as f64) }))
    });
    it.method(sp, "codePointAt", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let i = it.to_int(&arg(&mut a, 0))?;
        let i = if i < 0.0 { return Ok(undef()) } else { i as usize };
        let Some(c) = s.unit(i) else { return Ok(undef()) };
        let two = char::decode_utf16([c, s.unit(i + 1).unwrap_or(0)]).next();
        Ok(Value::Num(match two {
            Some(Ok(c)) => c as u32 as f64,
            _ => c as f64,
        }))
    });
    it.method(sp, "at", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let i = it.to_int(&arg(&mut a, 0))?;
        let i = if i < 0.0 { s.units() as f64 + i } else { i };
        Ok(if i < 0.0 { undef() } else { s.unit(i as usize).map_or(undef(), |c| Value::Str(JsStr::from_unit(c))) })
    });
    it.method(sp, "indexOf", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let t = str_arg(it, &mut a, 0)?;
        let from = it.to_int(&arg(&mut a, 1))?.clamp(0.0, s.units() as f64) as usize;
        Ok(Value::Num(s.find(&t, from).map_or(-1.0, |i| i as f64)))
    });
    it.method(sp, "lastIndexOf", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let t = str_arg(it, &mut a, 0)?;
        let n = it.to_number(&arg(&mut a, 1))?;
        let Some(room) = s.units().checked_sub(t.units()) else { return Ok(Value::Num(-1.0)) };
        let from = if n.is_nan() { room } else { (n.max(0.0) as usize).min(room) };
        let (u, t) = (s.to_units(), t.to_units());
        Ok(Value::Num((0..=from).rev().find(|&i| u[i..].starts_with(&t)).map_or(-1.0, |i| i as f64)))
    });
    // The search text of these may not be a pattern.
    fn plain(it: &mut Interp, a: &mut [Value]) -> R<JsStr> {
        if regexp_of(it, a.first().unwrap_or(&Value::Undefined)).is_some() {
            return Err(it.type_error("first argument must not be a regular expression"));
        }
        str_arg(it, a, 0)
    }
    it.method(sp, "includes", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let t = plain(it, &mut a)?;
        let from = it.to_int(&arg(&mut a, 1))?.clamp(0.0, s.units() as f64) as usize;
        Ok(Value::Bool(s.find(&t, from).is_some()))
    });
    it.method(sp, "startsWith", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let t = plain(it, &mut a)?;
        let at = it.to_int(&arg(&mut a, 1))?.clamp(0.0, s.units() as f64) as usize;
        Ok(Value::Bool(at + t.units() <= s.units() && s.slice(at, at + t.units()) == t))
    });
    it.method(sp, "endsWith", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let t = plain(it, &mut a)?;
        let end = match arg(&mut a, 1) {
            Value::Undefined => s.units(),
            v => it.to_int(&v)?.clamp(0.0, s.units() as f64) as usize,
        };
        Ok(Value::Bool(end >= t.units() && s.slice(end - t.units(), end) == t))
    });
    it.method(sp, "slice", 2, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let b = rel(it, &arg(&mut a, 0), s.units(), 0)?;
        let e = rel(it, &arg(&mut a, 1), s.units(), s.units())?;
        Ok(Value::Str(s.slice(b, e.max(b))))
    });
    it.method(sp, "substring", 2, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let n = s.units() as f64;
        let b = it.to_int(&arg(&mut a, 0))?.clamp(0.0, n) as usize;
        let e = match arg(&mut a, 1) {
            Value::Undefined => s.units(),
            v => it.to_int(&v)?.clamp(0.0, n) as usize,
        };
        Ok(Value::Str(s.slice(b.min(e), b.max(e))))
    });
    it.method(sp, "substr", 2, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let b = rel(it, &arg(&mut a, 0), s.units(), 0)?;
        let n = match arg(&mut a, 1) {
            Value::Undefined => s.units(),
            v => it.to_int(&v)?.clamp(0.0, s.units() as f64) as usize,
        };
        Ok(Value::Str(s.slice(b, (b + n).min(s.units()))))
    });
    for n in ["toUpperCase", "toLocaleUpperCase"] {
        it.method(sp, n, 0, |it, this, _, _| Ok(map_case(&this_str(it, &this)?, str::to_uppercase)));
    }
    for n in ["toLowerCase", "toLocaleLowerCase"] {
        it.method(sp, n, 0, |it, this, _, _| Ok(map_case(&this_str(it, &this)?, str::to_lowercase)));
    }
    it.method(sp, "trim", 0, |it, this, _, _| Ok(Value::Str(trim(&this_str(it, &this)?, true, true))));
    for n in ["trimStart", "trimLeft"] {
        it.method(sp, n, 0, |it, this, _, _| Ok(Value::Str(trim(&this_str(it, &this)?, true, false))));
    }
    for n in ["trimEnd", "trimRight"] {
        it.method(sp, n, 0, |it, this, _, _| Ok(Value::Str(trim(&this_str(it, &this)?, false, true))));
    }
    it.method(sp, "padStart", 2, |it, this, a, _| pad(it, this, a, true));
    it.method(sp, "padEnd", 2, |it, this, a, _| pad(it, this, a, false));
    it.method(sp, "repeat", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let n = it.to_int(&arg(&mut a, 0))?;
        if n < 0.0 || n.is_infinite() {
            return Err(it.range_error("invalid count value"));
        }
        if n * s.units() as f64 > MAX_STRING as f64 {
            return Err(it.range_error("invalid string length"));
        }
        Ok(Value::Str(s.repeat(if s.is_empty() { 0 } else { n as usize })))
    });
    it.method(sp, "concat", 1, |it, this, a, _| {
        let mut s = this_str(it, &this)?;
        for x in &a {
            let t = it.to_string(x)?;
            let Value::Str(r) = it.concat(&s, &t)? else { continue };
            s = r;
        }
        Ok(Value::Str(s))
    });
    it.method(sp, "localeCompare", 1, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let t = str_arg(it, &mut a, 0)?;
        Ok(Value::Num(compare_text(&s, &t) as i32 as f64))
    });
    it.method(sp, "normalize", 0, |it, this, mut a, _| {
        let s = this_str(it, &this)?;
        let form = match arg(&mut a, 0) {
            Value::Undefined => JsStr::from("NFC"),
            v => it.to_string(&v)?,
        };
        let compose = match form.as_str() {
            "NFC" | "NFKC" => true,
            "NFD" | "NFKD" => false,
            _ => return Err(it.range_error("the normalization form should be one of NFC, NFD, NFKC, NFKD")),
        };
        Ok(Value::Str(crate::normalize::normalize(&s, compose)))
    });
    it.method(sp, "isWellFormed", 0, |it, this, _, _| {
        let s = this_str(it, &this)?;
        Ok(Value::Bool(char::decode_utf16(s.to_units()).all(|c| c.is_ok())))
    });
    it.method(sp, "toWellFormed", 0, |it, this, _, _| {
        let s = this_str(it, &this)?;
        Ok(Value::Str(JsStr::from_string(char::decode_utf16(s.to_units()).map(|c| c.unwrap_or('\u{fffd}')).collect())))
    });
    it.method(sp, "match", 1, |it, this, a, _| by_pattern(it, MATCH, this, a));
    it.method(sp, "matchAll", 1, |it, this, a, _| by_pattern(it, MATCH_ALL, this, a));
    it.method(sp, "replace", 2, |it, this, a, _| by_pattern(it, REPLACE, this, a));
    it.method(sp, "search", 1, |it, this, a, _| by_pattern(it, SEARCH, this, a));
    it.method(sp, "split", 2, |it, this, a, _| by_pattern(it, SPLIT, this, a));
    it.method(sp, "replaceAll", 2, |it, this, mut a, _| {
        let pat = arg(&mut a, 0);
        if regexp_of(it, &pat).is_none() && !matches!(pat, Value::Obj(_)) {
            a[..1].iter_mut().for_each(|x| *x = pat.clone());
            return replace(it, this, a, true);
        }
        if regexp_of(it, &pat).is_some() && !flags_of(it, &pat)?.contains('g') {
            return Err(it.type_error("replaceAll must be called with a global RegExp"));
        }
        match pattern_method(it, REPLACE, &pat)? {
            Some(f) => it.call(&f, pat, alloc::vec![this, arg(&mut a, 1)]),
            None => replace(it, this, alloc::vec![pat, arg(&mut a, 1)], true),
        }
    });
    if let Ok(f) = it.native(
        "[Symbol.iterator]",
        0,
        |it, this, _, _| {
            let s = this_str(it, &this)?;
            it.new_iter(Value::Str(s), IterWhat::Values)
        },
        Value::Undefined,
    ) {
        it.define_key(sp, PropKey::sym(sym::ITERATOR), Value::Obj(f));
    }
    // The HTML methods some old pages still use.
    let html: NativeFn = |it, this, _, nc| {
        let s = this_str(it, &this)?;
        let Value::Str(t) = &nc.data else { return Ok(undef()) };
        Ok(Value::str(&format!("<{t}>{s}</{t}>")))
    };
    for (n, t) in [("bold", "b"), ("italics", "i"), ("sub", "sub"), ("sup", "sup"), ("big", "big"), ("small", "small")] {
        if let Ok(f) = it.native(n, 0, html, Value::str(t)) {
            it.define(sp, n, Value::Obj(f));
        }
    }
}

impl Interp {
    pub(crate) fn new_regexp(&mut self, src: &JsStr, flags: &JsStr, proto: ObjId) -> Res {
        let key = (src.clone(), flags.clone());
        let re = match self.regexes.get(&key) {
            Some(r) => r.clone(),
            None => {
                let r = Regex::new(src, flags).map_err(|e| self.syntax_error(&format!("invalid regular expression /{src}/: {e}")))?;
                if self.regexes.len() > 500 {
                    self.regexes.clear();
                }
                let r = Rc::new(r);
                self.regexes.insert(key, r.clone());
                r
            }
        };
        let o = self.alloc(Kind::RegExp(re), Some(proto))?;
        self.obj_mut(o).props.push(PropKey::atom(names::LAST_INDEX), Value::Num(0.0), WRITE);
        Ok(Value::Obj(o))
    }
}

/// The pattern as it can be written between slashes.
fn source(re: &Regex) -> JsStr {
    if re.source.is_empty() {
        return JsStr::from("(?:)");
    }
    let mut out = StrBuf::default();
    let (mut class, mut esc) = (false, false);
    for c in re.source.to_units() {
        if !esc {
            match c {
                91 => class = true,
                93 => class = false,
                47 if !class => out.push_unit(92),
                _ => {}
            }
        }
        esc = !esc && c == 92;
        if c == 10 {
            out.push_str("\\n");
        } else {
            out.push_unit(c);
        }
    }
    out.finish()
}

fn this_re(it: &mut Interp, this: &Value) -> R<Rc<Regex>> {
    regexp_of(it, this).ok_or_else(|| it.type_error("this is not a RegExp object"))
}

fn install_regexp(it: &mut Interp) {
    let rp = it.protos.regexp;
    let c = it.class(
        "RegExp",
        2,
        |it, _, mut a, nc| {
            let (p, f) = (arg(&mut a, 0), arg(&mut a, 1));
            let old = regexp_of(it, &p);
            if old.is_some() && !nc.is_new && matches!(f, Value::Undefined) {
                return Ok(p);
            }
            let src = match (&old, &p) {
                (Some(r), _) => r.source.clone(),
                (_, Value::Undefined) => JsStr::from(""),
                _ => it.to_string(&p)?,
            };
            let flags = match (&old, &f) {
                (Some(r), Value::Undefined) => r.flags.clone(),
                (_, Value::Undefined) => JsStr::from(""),
                _ => it.to_string(&f)?,
            };
            let proto = match &nc.new_target {
                Some(t) => it.proto_from(t, it.protos.regexp)?,
                None => it.protos.regexp,
            };
            it.new_regexp(&src, &flags, proto)
        },
        rp,
    );
    it.species(c);
    it.method(rp, "exec", 1, |it, this, mut a, _| {
        this_re(it, &this)?;
        let s = str_arg(it, &mut a, 0)?;
        exec_itself(it, &this, &s)
    });
    let made = Value::Obj(rp);
    it.regexp_exec = it.get_atom(&made, names::EXEC).ok().and_then(|f| f.as_obj());
    it.method(rp, "test", 1, |it, this, mut a, _| {
        let s = str_arg(it, &mut a, 0)?;
        if let Some(re) = regexp_of(it, &this)
            && it.get_atom(&this, names::EXEC)?.as_obj() == it.regexp_exec
        {
            return Ok(Value::Bool(exec_raw(it, &this, &re, &s)?.is_some()));
        }
        if !matches!(this, Value::Obj(_)) {
            return Err(it.type_error("this is not a RegExp object"));
        }
        Ok(Value::Bool(!exec(it, &this, &s)?.is_nullish()))
    });
    it.method(rp, "toString", 0, |it, this, _, _| {
        let re = this_re(it, &this)?;
        Ok(Value::str(&format!("/{}/{}", source(&re), sorted_flags(&re))))
    });
    it.method(rp, "compile", 2, |_, this, _, _| Ok(this));
    it.accessor(
        rp,
        "source",
        |it, this, _, _| if this.as_obj() == Some(it.protos.regexp) { Ok(Value::str("(?:)")) } else { Ok(Value::Str(source(&*this_re(it, &this)?))) },
        None,
    );
    it.accessor(rp, "flags", |it, this, _, _| Ok(Value::Str(sorted_flags(&*this_re(it, &this)?))), None);
    for (n, f) in [("global", "g"), ("ignoreCase", "i"), ("multiline", "m"), ("dotAll", "s"), ("sticky", "y"), ("unicode", "u"), ("hasIndices", "d")] {
        let get: NativeFn = |it, this, _, nc| {
            let Some(re) = regexp_of(it, &this) else { return Ok(undef()) };
            let Value::Str(f) = &nc.data else { return Ok(undef()) };
            Ok(Value::Bool(re.flags.contains(f.as_str())))
        };
        if let Ok(g) = it.native(&format!("get {n}"), 0, get, Value::str(f)) {
            let k = it.key_of(n);
            it.obj_mut(rp).props.set(k, Value::Accessor(g, NONE), CONF);
        }
    }
    for (i, (n, len)) in [("match", 1), ("matchAll", 1), ("replace", 2), ("search", 1), ("split", 2)].into_iter().enumerate() {
        let f: NativeFn = |it, this, a, nc| of_regexp(it, if let Value::Num(n) = nc.data { n as usize } else { 0 }, this, a);
        if let Ok(f) = it.native(&format!("[Symbol.{n}]"), len, f, Value::Num(i as f64)) {
            it.define_key(rp, PropKey::sym(sym::PATTERNS + i as u32), Value::Obj(f));
        }
    }
    // It is known by its place, so it stays when a script puts another there.
    it.roots.extend(it.regexp_exec.map(Value::Obj));
}
fn sorted_flags(re: &Regex) -> JsStr {
    let mut f: Vec<char> = re.flags.chars().collect();
    f.sort_unstable();
    JsStr::from_string(f.into_iter().collect())
}

pub fn install(it: &mut Interp) {
    install_string(it);
    install_regexp(it);
}
