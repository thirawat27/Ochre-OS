//! Number, Boolean, BigInt and Math.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use crate::bigint::BigInt;
use crate::builtins::*;
use crate::heap::*;
use crate::interp::*;
use crate::value::*;

type R<T> = Result<T, Ctl>;

fn this_num(it: &mut Interp, this: &Value) -> R<f64> {
    match this {
        Value::Num(n) => return Ok(*n),
        Value::Obj(o) => {
            if let Kind::Prim(Value::Num(n)) = it.obj(*o).kind {
                return Ok(n);
            }
        }
        _ => {}
    }
    Err(it.type_error("not a number"))
}

/// Cut decimal digits (with or without a point) after `keep` characters,
/// rounding half up. The text must be longer than that by enough digits to
/// tell a half from almost a half.
fn cut(s: &str, keep: usize) -> String {
    let mut b: Vec<u8> = s.as_bytes()[..keep].to_vec();
    let next = s.as_bytes()[keep..].iter().find(|c| **c != b'.');
    if next.is_some_and(|c| *c >= b'5') {
        let mut i = b.len();
        loop {
            if i == 0 {
                b.insert(0, b'1');
                break;
            }
            i -= 1;
            match b[i] {
                b'.' => {}
                b'9' => b[i] = b'0',
                _ => {
                    b[i] += 1;
                    break;
                }
            }
        }
    }
    b.into_iter().map(|c| c as char).collect()
}

/// `n` with `d` decimals, halves rounded away from zero.
pub fn to_fixed(n: f64, d: usize) -> String {
    let s = format!("{:.*}", d + 30, n.abs());
    let point = s.len() - d - 30;
    let t = cut(&s, if d == 0 { point - 1 } else { point + d });
    if n < 0.0 { format!("-{t}") } else { t }
}

/// The first `p` significant digits of a positive number and its exponent.
fn digits(n: f64, p: usize) -> (String, i32) {
    let s = format!("{:.*e}", p + 29, n);
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let mut e: i32 = e.parse().unwrap_or(0);
    let mut t = cut(&m.replace('.', ""), p);
    if t.len() > p {
        t.truncate(p);
        e += 1;
    }
    (t, e)
}

fn exponent(d: &str, e: i32) -> String {
    let point = if d.len() > 1 { "." } else { "" };
    format!("{}{point}{}e{}{}", &d[..1], &d[1..], if e < 0 { '-' } else { '+' }, e.abs())
}

/// `(x, decimals, significant)`: text of |x| with at most so many decimals,
/// or significant digits if that is given. For `Intl`.
pub fn fixed(it: &mut Interp, _: Value, mut a: Vec<Value>, _: &NativeCall) -> Res {
    let x = it.to_number(&arg(&mut a, 0))?.abs();
    if !x.is_finite() {
        return Ok(Value::str(if x.is_nan() { "NaN" } else { "∞" }));
    }
    let d = it.to_int(&arg(&mut a, 1))?.clamp(0.0, 100.0) as usize;
    let d = match arg(&mut a, 2) {
        Value::Undefined => d,
        _ if x == 0.0 => 0,
        v => {
            let p = it.to_int(&v)?.clamp(1.0, 21.0) as i32;
            let (t, e) = digits(x, p as usize);
            if e >= p {
                // Digits before the point are rounded, too.
                let mut t = t;
                t.extend(core::iter::repeat_n('0', (e + 1 - p) as usize));
                return Ok(Value::str(&t));
            }
            (p - 1 - e) as usize
        }
    };
    // Round what the shortest form of the number says (1.005 is 1.01).
    let s = num_to_string(x);
    if s.contains('e') {
        return Ok(Value::str(&to_fixed(x, d)));
    }
    let point = s.find('.').unwrap_or(s.len());
    let dec = s.len().saturating_sub(point + 1);
    let t = if dec <= d {
        let mut t = s.clone();
        if d > 0 {
            if dec == 0 {
                t.push('.');
            }
            t.extend(core::iter::repeat_n('0', d - dec));
        }
        t
    } else {
        cut(&s, if d == 0 { point } else { point + 1 + d })
    };
    Ok(Value::str(&t))
}

fn digits_arg(it: &mut Interp, v: Value, low: f64, what: &str) -> R<usize> {
    let d = it.to_int(&v)?;
    if !(low..=100.0).contains(&d) {
        return Err(it.range_error(&format!("{what} between {low} and 100")));
    }
    Ok(d as usize)
}

fn install_number(it: &mut Interp) {
    let np = it.protos.number;
    let c = it.class(
        "Number",
        1,
        |it, _, mut a, nc| {
            let n = if a.is_empty() {
                0.0
            } else {
                match it.to_numeric(&arg(&mut a, 0))? {
                    Value::BigInt(b) => b.to_f64(),
                    Value::Num(n) => n,
                    _ => f64::NAN,
                }
            };
            if nc.is_new { it.instance(nc, Kind::Prim(Value::Num(n)), it.protos.number) } else { Ok(Value::Num(n)) }
        },
        np,
    );
    for (k, v) in [
        ("MAX_SAFE_INTEGER", 9007199254740991.0),
        ("MIN_SAFE_INTEGER", -9007199254740991.0),
        ("EPSILON", f64::EPSILON),
        ("MAX_VALUE", f64::MAX),
        ("MIN_VALUE", 5e-324),
        ("POSITIVE_INFINITY", f64::INFINITY),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("NaN", f64::NAN),
    ] {
        it.constant(c, k, Value::Num(v));
    }
    it.method(c, "isInteger", 1, |_, _, mut a, _| Ok(Value::Bool(matches!(arg(&mut a, 0), Value::Num(n) if is_int(n)))));
    it.method(c, "isSafeInteger", 1, |_, _, mut a, _| Ok(Value::Bool(matches!(arg(&mut a, 0), Value::Num(n) if is_int(n) && n.abs() <= 9007199254740991.0))));
    it.method(c, "isFinite", 1, |_, _, mut a, _| Ok(Value::Bool(matches!(arg(&mut a, 0), Value::Num(n) if n.is_finite()))));
    it.method(c, "isNaN", 1, |_, _, mut a, _| Ok(Value::Bool(matches!(arg(&mut a, 0), Value::Num(n) if n.is_nan()))));
    let g = Value::Obj(it.global);
    for n in ["parseInt", "parseFloat"] {
        let f = it.get(&g, n).unwrap_or_default();
        it.define(c, n, f);
    }
    it.method(np, "toString", 1, |it, this, mut a, _| {
        let n = this_num(it, &this)?;
        let r = match arg(&mut a, 0) {
            Value::Undefined => 10.0,
            v => it.to_int(&v)?,
        };
        if !(2.0..=36.0).contains(&r) {
            return Err(it.range_error("toString() radix must be between 2 and 36"));
        }
        Ok(Value::str(&num_to_radix(n, r as u32)))
    });
    it.method(np, "valueOf", 0, |it, this, _, _| Ok(Value::Num(this_num(it, &this)?)));
    it.method(np, "toFixed", 1, |it, this, mut a, _| {
        let n = this_num(it, &this)?;
        let d = digits_arg(it, arg(&mut a, 0), 0.0, "toFixed() digits argument must be")?;
        Ok(Value::str(&if !n.is_finite() || n.abs() >= 1e21 { num_to_string(n) } else { to_fixed(n, d) }))
    });
    it.method(np, "toExponential", 1, |it, this, mut a, _| {
        let n = this_num(it, &this)?;
        let v = arg(&mut a, 0);
        let auto = matches!(v, Value::Undefined);
        let d = it.to_int(&v)?;
        if !n.is_finite() {
            return Ok(Value::str(&num_to_string(n)));
        }
        let d = digits_arg(it, Value::Num(d), 0.0, "toExponential() argument must be")?;
        let sign = if n < 0.0 { "-" } else { "" };
        let (t, e) = if n == 0.0 {
            ("0".repeat(d + 1), 0)
        } else if auto {
            let s = format!("{:e}", n.abs());
            let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
            (m.replace('.', ""), e.parse().unwrap_or(0))
        } else {
            digits(n.abs(), d + 1)
        };
        Ok(Value::str(&format!("{sign}{}", exponent(&t, e))))
    });
    it.method(np, "toPrecision", 1, |it, this, mut a, _| {
        let n = this_num(it, &this)?;
        let v = arg(&mut a, 0);
        if matches!(v, Value::Undefined) || !n.is_finite() {
            return Ok(Value::str(&num_to_string(n)));
        }
        let p = digits_arg(it, v, 1.0, "toPrecision() argument must be")?;
        let sign = if n < 0.0 { "-" } else { "" };
        let (t, e) = if n == 0.0 { ("0".repeat(p), 0) } else { digits(n.abs(), p) };
        let s = if e < -6 || e >= p as i32 {
            exponent(&t, e)
        } else if e < 0 {
            format!("0.{}{t}", "0".repeat((-1 - e) as usize))
        } else {
            let i = e as usize + 1;
            format!("{}{}{}", &t[..i], if i < p { "." } else { "" }, &t[i..])
        };
        Ok(Value::str(&format!("{sign}{s}")))
    });

    let bp = it.protos.boolean;
    it.class(
        "Boolean",
        1,
        |it, _, mut a, nc| {
            let b = Value::Bool(arg(&mut a, 0).truthy());
            if nc.is_new { it.instance(nc, Kind::Prim(b), it.protos.boolean) } else { Ok(b) }
        },
        bp,
    );
    fn this_bool(it: &mut Interp, this: &Value) -> R<bool> {
        match this {
            Value::Bool(b) => return Ok(*b),
            Value::Obj(o) => {
                if let Kind::Prim(Value::Bool(b)) = it.obj(*o).kind {
                    return Ok(b);
                }
            }
            _ => {}
        }
        Err(it.type_error("not a boolean"))
    }
    it.method(bp, "valueOf", 0, |it, this, _, _| Ok(Value::Bool(this_bool(it, &this)?)));
    it.method(bp, "toString", 0, |it, this, _, _| Ok(Value::str(if this_bool(it, &this)? { "true" } else { "false" })));
}

impl Interp {
    #[allow(clippy::wrong_self_convention)]
    pub(crate) fn to_bigint(&mut self, v: &Value) -> R<Rc<BigInt>> {
        match self.to_primitive(v, "number")? {
            Value::BigInt(b) => Ok(b),
            Value::Bool(b) => Ok(Rc::new(BigInt::from_u64(b as u64))),
            Value::Str(s) => match BigInt::from_text(&s) {
                Some(b) => Ok(Rc::new(b)),
                None => Err(self.syntax_error("cannot convert string to a BigInt")),
            },
            v => {
                let t = self.display_short(&v);
                Err(self.type_error(&format!("cannot convert {t} to a BigInt")))
            }
        }
    }
}

fn install_bigint(it: &mut Interp) {
    let bp = it.protos.bigint;
    let c = it.class(
        "BigInt",
        1,
        |it, _, mut a, nc| {
            if nc.is_new {
                return Err(it.type_error("BigInt is not a constructor"));
            }
            let v = it.to_primitive(&arg(&mut a, 0), "number")?;
            if let Value::Num(n) = v {
                return match BigInt::from_f64(n) {
                    Some(b) => Ok(Value::BigInt(Rc::new(b))),
                    None => Err(it.range_error("the number cannot be converted to a BigInt because it is not an integer")),
                };
            }
            Ok(Value::BigInt(it.to_bigint(&v)?))
        },
        bp,
    );
    let wrap: NativeFn = |it, _, mut a, nc| {
        let bits = it.to_length(&arg(&mut a, 0))?;
        let b = it.to_bigint(&arg(&mut a, 1))?;
        match b.wrap(bits, matches!(nc.data, Value::Bool(true))) {
            Ok(b) => Ok(Value::BigInt(Rc::new(b))),
            Err(_) => Err(it.range_error("maximum BigInt size exceeded")),
        }
    };
    for (n, s) in [("asIntN", true), ("asUintN", false)] {
        if let Ok(f) = it.native(n, 2, wrap, Value::Bool(s)) {
            it.define(c, n, Value::Obj(f));
        }
    }
    fn this_big(it: &mut Interp, this: &Value) -> R<Rc<BigInt>> {
        match this {
            Value::BigInt(b) => return Ok(b.clone()),
            Value::Obj(o) => {
                if let Kind::Prim(Value::BigInt(b)) = &it.obj(*o).kind {
                    return Ok(b.clone());
                }
            }
            _ => {}
        }
        Err(it.type_error("not a BigInt"))
    }
    it.method(bp, "valueOf", 0, |it, this, _, _| Ok(Value::BigInt(this_big(it, &this)?)));
    it.method(bp, "toString", 0, |it, this, mut a, _| {
        let b = this_big(it, &this)?;
        let r = match arg(&mut a, 0) {
            Value::Undefined => 10.0,
            v => it.to_int(&v)?,
        };
        if !(2.0..=36.0).contains(&r) {
            return Err(it.range_error("toString() radix must be between 2 and 36"));
        }
        Ok(Value::str(&b.to_text(r as u32)))
    });
    it.tag(bp, "BigInt");
}

fn install_math(it: &mut Interp) {
    let m = it.start_object();
    let g = it.global;
    it.define(g, "Math", Value::Obj(m));
    it.tag(m, "Math");
    for (k, v) in [
        ("PI", core::f64::consts::PI),
        ("E", core::f64::consts::E),
        ("LN2", core::f64::consts::LN_2),
        ("LN10", core::f64::consts::LN_10),
        ("LOG2E", core::f64::consts::LOG2_E),
        ("LOG10E", core::f64::consts::LOG10_E),
        ("SQRT2", core::f64::consts::SQRT_2),
        ("SQRT1_2", core::f64::consts::FRAC_1_SQRT_2),
    ] {
        it.constant(m, k, Value::Num(v));
    }
    macro_rules! f1 {
        ($($name:expr => $f:expr),* $(,)?) => {
            $(it.method(m, $name, 1, |it, _, mut a, _| {
                let x = it.to_number(&arg(&mut a, 0))?;
                let f: fn(f64) -> f64 = $f;
                Ok(Value::Num(f(x)))
            });)*
        };
    }
    f1!(
        "abs" => cmath::fabs,
        "floor" => cmath::floor,
        "ceil" => cmath::ceil,
        "trunc" => cmath::trunc,
        // Halves go up; above 2^52 there are none.
        "round" => |x| if x.abs() < 4503599627370496.0 {
            let f = cmath::floor(x);
            cmath::copysign(if x - f >= 0.5 { f + 1.0 } else { f }, x)
        } else {
            x
        },
        "sign" => |x| if x.is_nan() || x == 0.0 { x } else { cmath::copysign(1.0, x) },
        "sqrt" => cmath::sqrt,
        "cbrt" => cmath::cbrt,
        "exp" => cmath::exp,
        "expm1" => cmath::expm1,
        "log" => cmath::log,
        "log2" => cmath::log2,
        "log10" => cmath::log10,
        "log1p" => cmath::log1p,
        "sin" => cmath::sin,
        "cos" => cmath::cos,
        "tan" => cmath::tan,
        "asin" => cmath::asin,
        "acos" => cmath::acos,
        "atan" => cmath::atan,
        "sinh" => cmath::sinh,
        "cosh" => cmath::cosh,
        "tanh" => cmath::tanh,
        "asinh" => cmath::asinh,
        "acosh" => cmath::acosh,
        "atanh" => cmath::atanh,
        "fround" => |x| x as f32 as f64,
        "clz32" => |x| to_uint32(x).leading_zeros() as f64,
    );
    it.method(m, "atan2", 2, |it, _, mut a, _| {
        let y = it.to_number(&arg(&mut a, 0))?;
        let x = it.to_number(&arg(&mut a, 1))?;
        Ok(Value::Num(cmath::atan2(y, x)))
    });
    it.method(m, "pow", 2, |it, _, mut a, _| {
        let x = it.to_number(&arg(&mut a, 0))?;
        let y = it.to_number(&arg(&mut a, 1))?;
        Ok(Value::Num(pow(x, y)))
    });
    it.method(m, "hypot", 2, |it, _, a, _| {
        let mut r = 0.0;
        let mut inf = false;
        for x in &a {
            let x = it.to_number(x)?;
            inf |= x.is_infinite();
            r = cmath::hypot(r, x);
        }
        Ok(Value::Num(if inf { f64::INFINITY } else { r }))
    });
    it.method(m, "imul", 2, |it, _, mut a, _| {
        let x = to_int32(it.to_number(&arg(&mut a, 0))?);
        let y = to_int32(it.to_number(&arg(&mut a, 1))?);
        Ok(Value::Num(x.wrapping_mul(y) as f64))
    });
    let minmax: NativeFn = |it, _, a, nc| {
        let max = matches!(nc.data, Value::Bool(true));
        let mut r = if max { f64::NEG_INFINITY } else { f64::INFINITY };
        for x in &a {
            let x = it.to_number(x)?;
            if x.is_nan() || r.is_nan() {
                r = f64::NAN;
            } else if x == 0.0 && r == 0.0 {
                // -0 is less than 0.
                if x.is_sign_negative() != max {
                    r = x;
                }
            } else if (x > r) == max && x != r {
                r = x;
            }
        }
        Ok(Value::Num(r))
    };
    for (n, max) in [("max", true), ("min", false)] {
        if let Ok(f) = it.native(n, 2, minmax, Value::Bool(max)) {
            it.define(m, n, Value::Obj(f));
        }
    }
    it.method(m, "random", 0, |it, _, _, _| {
        // xorshift64*, stirred by the embedding program's clock.
        let mut x = it.rng ^ (it.now_ms as u64);
        if x == 0 {
            x = 0x9e37_79b9_7f4a_7c15;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        it.rng = x;
        let v = x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11;
        Ok(Value::Num(v as f64 / (1u64 << 53) as f64))
    });
}

pub fn install(it: &mut Interp) {
    install_number(it);
    install_bigint(it);
    install_math(it);
}
