//! The complex functions: against each other (a function of its inverse gives the argument back),
//! against the real ones on the axes, and on both sides of the branch cuts.

use cmath::complex::*;

const INF: f64 = f64::INFINITY;
const PI: f64 = std::f64::consts::PI;

fn c(re: f64, im: f64) -> Complex {
    Complex { re, im }
}

/// How far apart, by the size of the larger one.
fn off(a: Complex, b: Complex) -> f64 {
    if a == b {
        return 0.0;
    }
    (a.re - b.re).hypot(a.im - b.im) / a.re.hypot(a.im).max(b.re.hypot(b.im))
}

fn near(what: &str, z: Complex, got: Complex, want: Complex, by: f64) {
    let e = off(got, want);
    assert!(e <= by, "{what} at {z:?}: {got:?}, not {want:?} ({e:e})");
}

struct Rng(u64);
impl Rng {
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        lo + (hi - lo) * ((self.0 >> 11) as f64 / (1u64 << 53) as f64)
    }
    fn z(&mut self, size: f64) -> Complex {
        c(self.range(-size, size), self.range(-size, size))
    }
}

#[test]
fn inverses_and_identities() {
    let mut r = Rng(0x1234_5678_9abc_def1);
    for _ in 0..20_000 {
        let z = r.z(5.0);
        near("exp(log)", z, cexp(clog(z)), z, 1e-14);
        let s = csqrt(z);
        assert!(s.re >= 0.0);
        near("sqrt", z, mul(s, s), z, 1e-15);
        // An error of the inverse grows by |z f'/f|, which is large close to the zeros and poles.
        near("sin(asin)", z, csin(casin(z)), z, 1e-12);
        near("cos(acos)", z, ccos(cacos(z)), z, 1e-12);
        near("tan(atan)", z, ctan(catan(z)), z, 1e-10);
        near("sinh(asinh)", z, csinh(casinh(z)), z, 1e-12);
        near("cosh(acosh)", z, ccosh(cacosh(z)), z, 1e-12);
        near("tanh(atanh)", z, ctanh(catanh(z)), z, 1e-10);
        let (s, k) = (csin(z), ccos(z));
        near("tan", z, ctan(z), div(s, k), 1e-13);
        near("tanh", z, ctanh(z), div(csinh(z), ccosh(z)), 1e-13);
        let e = cexp(z);
        near("cosh + sinh", z, c(ccosh(z).re + csinh(z).re, ccosh(z).im + csinh(z).im), e, 1e-13 * (2.0 * z.re.abs()).exp());
        let w = r.z(3.0);
        near("a * b / b", z, div(mul(z, w), w), z, 1e-14);
        near("pow", z, cpow(z, c(2.0, 0.0)), mul(z, z), 1e-13);
        // asin + acos = pi / 2.
        let (a, b) = (casin(z), cacos(z));
        near("asin + acos", z, c(a.re + b.re, a.im + b.im), c(PI / 2.0, 0.0), 1e-14 * (1.0 + a.im.abs()));
    }
}

#[test]
fn on_the_real_axis() {
    for x in [-3.0, -0.7, -1e-9, 0.3, 0.999, 2.5, 30.0] {
        let z = c(x, 0.0);
        assert_eq!(cexp(z), c(x.exp(), 0.0));
        near("sin", z, csin(z), c(x.sin(), 0.0), 1e-15);
        near("cos", z, ccos(z), c(x.cos(), 0.0), 1e-15);
        near("sinh", z, csinh(z), c(x.sinh(), 0.0), 1e-15);
        near("tanh", z, ctanh(z), c(x.tanh(), 0.0), 1e-15);
        near("atan", z, catan(z), c(x.atan(), 0.0), 1e-15);
        if x.abs() < 1.0 {
            near("asin", z, casin(z), c(x.asin(), 0.0), 1e-15);
            near("atanh", z, catanh(z), c(x.atanh(), 0.0), 1e-14);
        }
    }
    // Small and near 1, where a simple formula loses digits.
    near("log", c(1.0, 1e-9), clog(c(1.0, 1e-9)), c(5e-19, 1e-9), 1e-15);
    assert_eq!(clog(c(1.0, 1e-9)).re, 5e-19);
    // 0.6 and 0.8 as numbers are 2.22e-17 less and 4.44e-17 more than that.
    assert!((clog(c(0.6, 0.8)).re / 2.2204460492503132e-17 - 1.0).abs() < 1e-3);
}

#[test]
fn branch_cuts() {
    let up = |f: fn(Complex) -> Complex, x: f64, y: f64| f(c(x, y));
    assert_eq!(csqrt(c(-4.0, 0.0)), c(0.0, 2.0));
    assert_eq!(csqrt(c(-4.0, -0.0)), c(0.0, -2.0));
    assert_eq!(clog(c(-1.0, 0.0)), c(0.0, PI));
    assert_eq!(clog(c(-1.0, -0.0)), c(0.0, -PI));
    let l = (2.0 + 3f64.sqrt()).ln();
    near("asin 2", c(2.0, 0.0), up(casin, 2.0, 0.0), c(PI / 2.0, l), 1e-15);
    near("asin 2-", c(2.0, -0.0), up(casin, 2.0, -0.0), c(PI / 2.0, -l), 1e-15);
    near("acos 2", c(2.0, 0.0), up(cacos, 2.0, 0.0), c(0.0, -l), 1e-15);
    near("acos -2", c(-2.0, 0.0), up(cacos, -2.0, 0.0), c(PI, -l), 1e-15);
    near("acosh -2", c(-2.0, 0.0), up(cacosh, -2.0, 0.0), c(l, PI), 1e-15);
    near("acosh -2-", c(-2.0, -0.0), up(cacosh, -2.0, -0.0), c(l, -PI), 1e-15);
    near("asinh 2i", c(0.0, 2.0), up(casinh, 0.0, 2.0), c(l, PI / 2.0), 1e-15);
    near("asinh -0+2i", c(-0.0, 2.0), up(casinh, -0.0, 2.0), c(-l, PI / 2.0), 1e-15);
    let h = 3f64.ln() / 2.0;
    near("atanh 2", c(2.0, 0.0), up(catanh, 2.0, 0.0), c(h, PI / 2.0), 1e-15);
    near("atanh 2-", c(2.0, -0.0), up(catanh, 2.0, -0.0), c(h, -PI / 2.0), 1e-15);
    near("atanh -2", c(-2.0, 0.0), up(catanh, -2.0, 0.0), c(-h, PI / 2.0), 1e-15);
    near("atan 2i", c(0.0, 2.0), up(catan, 0.0, 2.0), c(PI / 2.0, h), 1e-15);
    near("atan -0+2i", c(-0.0, 2.0), up(catan, -0.0, 2.0), c(-PI / 2.0, h), 1e-15);
}

#[test]
fn large_small_and_infinite() {
    // The result fits although a step on the way would not.
    near("sqrt", c(1e308, 1e308), csqrt(c(1e308, 1e308)), c(1.09868411346781e154, 4.55089860562227e153), 1e-14);
    near("sqrt", c(3e-320, -4e-320), csqrt(c(3e-320, -4e-320)), c(2e-160, -1e-160), 1e-3);
    near("log", c(1.5e308, 1.5e308), clog(c(1.5e308, 1.5e308)), c(1.5f64.ln() + 308.0 * 10f64.ln() + 0.5 * 2f64.ln(), PI / 4.0), 1e-15);
    let e = cexp(c(710.0, 1.5));
    assert!((e.re / (709f64.exp() * (1f64.exp() * 1.5f64.cos())) - 1.0).abs() < 1e-14 && e.im == INF);
    near("div", c(1e300, 1e300), div(c(1e300, 1e300), c(1e300, 1e300)), c(1.0, 0.0), 1e-15);
    near("div", c(1e-300, 0.0), div(c(1e-300, 0.0), c(0.0, 1e-300)), c(0.0, -1.0), 1e-15);
    near("tanh", c(400.0, 1.0), ctanh(c(400.0, 1.0)), c(1.0, 0.0), 1e-300);
    near("atanh", c(1e200, 1e200), catanh(c(1e200, 1e200)), c(5e-201, PI / 2.0), 1e-15);
    // Annex G.
    assert_eq!(csqrt(c(-INF, 3.0)), c(0.0, INF));
    assert_eq!(csqrt(c(f64::NAN, -INF)), c(INF, -INF));
    assert_eq!(cexp(c(-INF, 1.0)), c(0.0, 0.0));
    assert_eq!(clog(c(0.0, 0.0)), c(-INF, 0.0));
    assert_eq!(cacosh(c(INF, INF)), c(INF, PI / 4.0));
    assert_eq!(ctanh(c(INF, 1.0)), c(1.0, 0.0));
    assert_eq!(proj(c(-INF, -1.0)), c(INF, -0.0));
    let p = mul(c(INF, f64::NAN), c(2.0, 0.0));
    assert!(p.re.is_infinite() || p.im.is_infinite(), "{p:?}");
    let q = div(c(1.0, 1.0), c(0.0, 0.0));
    assert!(q.re.is_infinite() || q.im.is_infinite(), "{q:?}");
    assert_eq!(div(c(1.0, 1.0), c(INF, INF)), c(0.0, 0.0));
    assert_eq!(cpow(c(0.0, 0.0), c(0.0, 0.0)), c(1.0, 0.0));
}
