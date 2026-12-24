//! Complex functions for `complex.h`, over the real ones. The branch cuts and the sides of them
//! that a zero with a sign chooses are those of C11 7.3, after W. Kahan, "Branch cuts for complex
//! elementary functions" (1987). Infinities follow Annex G where a caller can see the difference;
//! a NaN in either part may make both parts NaN.

use crate::*;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

const fn c(re: f64, im: f64) -> Complex {
    Complex { re, im }
}

impl Complex {
    fn is_finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }
    fn is_infinite(self) -> bool {
        self.re.is_infinite() || self.im.is_infinite()
    }
    fn conj(self) -> Complex {
        c(self.re, -self.im)
    }
    /// i * self and -i * self.
    fn up(self) -> Complex {
        c(-self.im, self.re)
    }
    fn down(self) -> Complex {
        c(self.im, -self.re)
    }
}

/// A product as C11 Annex G has it: one with an infinite factor is infinite, not NaN.
pub fn mul(a: Complex, b: Complex) -> Complex {
    let r = c(a.re * b.re - a.im * b.im, a.re * b.im + a.im * b.re);
    if !(r.re.is_nan() && r.im.is_nan()) {
        return r;
    }
    let unit = |z: Complex| c(copysign(z.re.is_infinite() as u8 as f64, z.re), copysign(z.im.is_infinite() as u8 as f64, z.im));
    let known = |z: Complex| c(if z.re.is_nan() { copysign(0.0, z.re) } else { z.re }, if z.im.is_nan() { copysign(0.0, z.im) } else { z.im });
    let (a, b) = match (a.is_infinite(), b.is_infinite()) {
        (true, true) => (unit(a), unit(b)),
        (true, false) => (unit(a), known(b)),
        (false, true) => (known(a), unit(b)),
        // Finite factors whose products are too large.
        _ if [a.re * b.re, a.im * b.im, a.re * b.im, a.im * b.re].iter().any(|p| p.is_infinite()) => (known(a), known(b)),
        _ => return r,
    };
    c(INF * (a.re * b.re - a.im * b.im), INF * (a.re * b.im + a.im * b.re))
}

pub fn div(a: Complex, b: Complex) -> Complex {
    let size = fabs(b.re).max(fabs(b.im));
    // The divisor near 1, so that its square is not too large or too small.
    let n = if size > 0.0 && size.is_finite() { ilogb(size) } else { 0 };
    let d = c(scalbn(b.re, -n), scalbn(b.im, -n));
    let den = d.re * d.re + d.im * d.im;
    let r = c(scalbn((a.re * d.re + a.im * d.im) / den, -n), scalbn((a.im * d.re - a.re * d.im) / den, -n));
    if !(r.re.is_nan() && r.im.is_nan()) {
        return r;
    }
    if den == 0.0 && !(a.re.is_nan() && a.im.is_nan()) {
        return c(copysign(INF, b.re) * a.re, copysign(INF, b.re) * a.im);
    }
    let unit = |x: f64| copysign(x.is_infinite() as u8 as f64, x);
    if a.is_infinite() && b.is_finite() {
        let u = c(unit(a.re), unit(a.im));
        return c(INF * (u.re * b.re + u.im * b.im), INF * (u.im * b.re - u.re * b.im));
    }
    if b.is_infinite() && a.is_finite() {
        let u = c(unit(b.re), unit(b.im));
        return c(0.0 * (a.re * u.re + a.im * u.im), 0.0 * (a.im * u.re - a.re * u.im));
    }
    r
}

pub fn abs(z: Complex) -> f64 {
    hypot(z.re, z.im)
}

pub fn arg(z: Complex) -> f64 {
    atan2(z.im, z.re)
}

/// All infinities as one.
pub fn proj(z: Complex) -> Complex {
    if z.is_infinite() { c(INF, copysign(0.0, z.im)) } else { z }
}

/// e^x * (a, b), also where only e^x is too large for a number.
fn grow(x: f64, a: f64, b: f64) -> Complex {
    if x > 709.0 && x < 2000.0 {
        let half = exp(x / 2.0);
        c(a * half * half, b * half * half)
    } else {
        let e = exp(x);
        c(a * e, b * e)
    }
}

pub fn cexp(z: Complex) -> Complex {
    let Complex { re: x, im: y } = z;
    if y == 0.0 {
        return c(exp(x), y);
    }
    if !y.is_finite() {
        return match x {
            f64::NEG_INFINITY => c(0.0, 0.0),
            INF => c(INF, NAN),
            _ => c(NAN, NAN),
        };
    }
    grow(x, cos(y), sin(y))
}

pub fn clog(z: Complex) -> Complex {
    let (x, y) = (fabs(z.re), fabs(z.im));
    let (big, small) = if x > y { (x, y) } else { (y, x) };
    let re = if !z.is_finite() || big == 0.0 {
        log(hypot(x, y))
    } else if (0.5..=2.0).contains(&big) && small <= 2.0 {
        // Near 1 the logarithm is what the size is more than 1.
        let (s, e) = two_prod(big, big);
        let (t, f) = two_prod(small, small);
        let (sum, g) = two_sum(s - 1.0, t);
        0.5 * log1p(sum + (e + f + g))
    } else {
        // Neither the square nor the size itself is out of range.
        let n = ilogb(big);
        log(hypot(scalbn(x, -n), scalbn(y, -n))) + n as f64 * LN2
    };
    c(re, arg(z))
}

pub fn csqrt(z: Complex) -> Complex {
    let Complex { re: a, im: b } = z;
    if a == 0.0 && b == 0.0 {
        return c(0.0, b);
    }
    if b.is_infinite() {
        return c(INF, b);
    }
    if a.is_infinite() {
        let rest = if b.is_nan() { NAN } else { 0.0 };
        return if a > 0.0 { c(a, copysign(rest, b)) } else { c(rest, copysign(INF, b)) };
    }
    if a.is_nan() || b.is_nan() {
        return c(NAN, NAN);
    }
    // An even power of two, whose root is exact.
    let n = ilogb(fabs(a).max(fabs(b))) & !1;
    let (x, y) = (scalbn(a, -n), scalbn(b, -n));
    let t = sqrt((fabs(x) + hypot(x, y)) * 0.5);
    let other = fabs(y) / (2.0 * t);
    let (re, im) = if x >= 0.0 { (t, other) } else { (other, t) };
    c(scalbn(re, n / 2), copysign(scalbn(im, n / 2), b))
}

pub fn cpow(z: Complex, w: Complex) -> Complex {
    if w.re == 0.0 && w.im == 0.0 {
        return c(1.0, 0.0);
    }
    if z.re == 0.0 && z.im == 0.0 && w.re > 0.0 {
        return c(0.0, 0.0);
    }
    cexp(mul(w, clog(z)))
}

pub fn csinh(z: Complex) -> Complex {
    let Complex { re: x, im: y } = z;
    if y == 0.0 {
        return c(sinh(x), y);
    }
    if x == 0.0 {
        return c(x, sin(y));
    }
    if !y.is_finite() {
        return if x.is_infinite() { c(x, NAN) } else { c(NAN, NAN) };
    }
    if fabs(x) > 40.0 {
        return grow(fabs(x), copysign(0.5, x) * cos(y), 0.5 * sin(y));
    }
    c(sinh(x) * cos(y), cosh(x) * sin(y))
}

pub fn ccosh(z: Complex) -> Complex {
    let Complex { re: x, im: y } = z;
    if y == 0.0 {
        return c(cosh(x), copysign(0.0, x) * y);
    }
    if x == 0.0 {
        return c(cos(y), x * copysign(1.0, sin(y)));
    }
    if !y.is_finite() {
        return if x.is_infinite() { c(INF, NAN) } else { c(NAN, NAN) };
    }
    if fabs(x) > 40.0 {
        return grow(fabs(x), 0.5 * cos(y), copysign(0.5, x) * sin(y));
    }
    c(cosh(x) * cos(y), sinh(x) * sin(y))
}

pub fn ctanh(z: Complex) -> Complex {
    let Complex { re: x, im: y } = z;
    if x.is_infinite() {
        return c(copysign(1.0, x), if y.is_finite() { copysign(0.0, sin(2.0 * y)) } else { 0.0 });
    }
    if y == 0.0 {
        return c(tanh(x), y);
    }
    if x.is_nan() || !y.is_finite() {
        return c(NAN, NAN);
    }
    if fabs(x) > 40.0 {
        // 1 but for less than a rounding error.
        let e = exp(-fabs(x));
        return c(copysign(1.0, x), 4.0 * sin(y) * cos(y) * e * e);
    }
    let t = tan(y);
    let s = sinh(x);
    let rho = cosh(x);
    let beta = 1.0 + t * t;
    let den = 1.0 + beta * s * s;
    c(beta * rho * s / den, t / den)
}

pub fn csin(z: Complex) -> Complex {
    csinh(z.up()).down()
}

pub fn ccos(z: Complex) -> Complex {
    ccosh(z.up())
}

pub fn ctan(z: Complex) -> Complex {
    ctanh(z.up()).down()
}

/// sqrt(1 - z) and sqrt(1 + z).
fn roots(z: Complex) -> (Complex, Complex) {
    (csqrt(c(1.0 - z.re, -z.im)), csqrt(c(1.0 + z.re, z.im)))
}

pub fn casin(z: Complex) -> Complex {
    if z.is_infinite() {
        return c(atan2(z.re, fabs(z.im)), copysign(INF, z.im));
    }
    let (a, b) = roots(z);
    c(atan2(z.re, a.re * b.re - a.im * b.im), asinh(a.re * b.im - a.im * b.re))
}

pub fn cacos(z: Complex) -> Complex {
    if z.is_infinite() {
        return c(atan2(fabs(z.im), z.re), -copysign(INF, z.im));
    }
    let (a, b) = roots(z);
    c(2.0 * atan2(a.re, b.re), asinh(b.re * a.im - b.im * a.re))
}

pub fn casinh(z: Complex) -> Complex {
    casin(z.down()).up()
}

pub fn cacosh(z: Complex) -> Complex {
    if z.is_infinite() {
        return c(INF, arg(z));
    }
    let (a, b) = (csqrt(c(z.re - 1.0, z.im)), csqrt(c(z.re + 1.0, z.im)));
    c(asinh(a.re * b.re + a.im * b.im), 2.0 * atan2(a.im, b.re))
}

pub fn catanh(z: Complex) -> Complex {
    // Odd, and without cancellation for a positive real part.
    let (x, y) = (fabs(z.re), z.im);
    if z.is_infinite() {
        return c(copysign(0.0, z.re), copysign(PIO2, y));
    }
    if z.re.is_nan() || y.is_nan() {
        return c(NAN, NAN);
    }
    // The imaginary part goes along with the sign.
    let y = if z.re.is_sign_negative() { -y } else { y };
    let size = hypot(x, y);
    let r = if size > 1e150 {
        c(x / size / size, copysign(PIO2, y))
    } else {
        let left = 1.0 - x;
        c(0.25 * log1p(4.0 * x / (left * left + y * y)), 0.5 * atan2(2.0 * y, left * (1.0 + x) - y * y))
    };
    if z.re.is_sign_negative() { c(-r.re, -r.im) } else { r }
}

pub fn catan(z: Complex) -> Complex {
    catanh(z.up()).down()
}

/// The conjugate, for `conj`.
pub fn conj(z: Complex) -> Complex {
    z.conj()
}
