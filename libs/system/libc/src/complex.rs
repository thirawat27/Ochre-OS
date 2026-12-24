//! `complex.h` (C11 7.3): the functions of [`cmath::complex`], `float` through `double`. The
//! `long double` ones are inline wrappers in the header. `errno` is not set.
//!
//! On both architectures a `_Complex` travels like a structure of two numbers.

use cmath::complex::{self as cx, Complex};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Small {
    re: f32,
    im: f32,
}

fn large(z: Small) -> Complex {
    Complex { re: z.re as f64, im: z.im as f64 }
}

fn small(z: Complex) -> Small {
    Small { re: z.re as f32, im: z.im as f32 }
}

macro_rules! functions {
    ($($name:ident / $fname:ident => $f:path;)*) => {
        $(
            #[unsafe(no_mangle)]
            pub extern "C" fn $name(z: Complex) -> Complex {
                $f(z)
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn $fname(z: Small) -> Small {
                small($f(large(z)))
            }
        )*
    };
}

functions! {
    cexp / cexpf => cx::cexp;
    clog / clogf => cx::clog;
    csqrt / csqrtf => cx::csqrt;
    csin / csinf => cx::csin;
    ccos / ccosf => cx::ccos;
    ctan / ctanf => cx::ctan;
    csinh / csinhf => cx::csinh;
    ccosh / ccoshf => cx::ccosh;
    ctanh / ctanhf => cx::ctanh;
    casin / casinf => cx::casin;
    cacos / cacosf => cx::cacos;
    catan / catanf => cx::catan;
    casinh / casinhf => cx::casinh;
    cacosh / cacoshf => cx::cacosh;
    catanh / catanhf => cx::catanh;
    cproj / cprojf => cx::proj;
    conj / conjf => cx::conj;
}

macro_rules! parts {
    ($($name:ident / $fname:ident => $f:expr;)*) => {
        $(
            #[unsafe(no_mangle)]
            pub extern "C" fn $name(z: Complex) -> f64 {
                $f(z)
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn $fname(z: Small) -> f32 {
                $f(large(z)) as f32
            }
        )*
    };
}

parts! {
    cabs / cabsf => cx::abs;
    carg / cargf => cx::arg;
    creal / crealf => |z: Complex| z.re;
    cimag / cimagf => |z: Complex| z.im;
}

#[unsafe(no_mangle)]
pub extern "C" fn cpow(z: Complex, w: Complex) -> Complex {
    cx::cpow(z, w)
}
#[unsafe(no_mangle)]
pub extern "C" fn cpowf(z: Small, w: Small) -> Small {
    small(cx::cpow(large(z), large(w)))
}

// What the compiler calls for `*` and `/`.

#[unsafe(no_mangle)]
pub extern "C" fn __muldc3(a: f64, b: f64, c: f64, d: f64) -> Complex {
    cx::mul(Complex { re: a, im: b }, Complex { re: c, im: d })
}
#[unsafe(no_mangle)]
pub extern "C" fn __divdc3(a: f64, b: f64, c: f64, d: f64) -> Complex {
    cx::div(Complex { re: a, im: b }, Complex { re: c, im: d })
}
#[unsafe(no_mangle)]
pub extern "C" fn __mulsc3(a: f32, b: f32, c: f32, d: f32) -> Small {
    small(cx::mul(large(Small { re: a, im: b }), large(Small { re: c, im: d })))
}
#[unsafe(no_mangle)]
pub extern "C" fn __divsc3(a: f32, b: f32, c: f32, d: f32) -> Small {
    small(cx::div(large(Small { re: a, im: b }), large(Small { re: c, im: d })))
}
