//! `fenv.h` (C11 7.6): rounding and the flags that arithmetic leaves behind, per thread (the
//! kernel keeps these registers for each).
//!
//! x86_64 has two units: SSE, which computes `float` and `double`, and x87 for `long double`.
//! Both get the same rounding, and a flag is set if it is in either.

use core::ffi::{c_int, c_uint};

/// `fenv_t`: as the processor has it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Env {
    /// x86_64: x87's control word. AArch64: FPCR.
    control: u32,
    /// x86_64: MXCSR. AArch64: FPSR.
    status: u32,
}

/// `FE_DFL_ENV`.
const DEFAULT: *const Env = usize::MAX as *const Env;

#[cfg(target_arch = "x86_64")]
mod cpu {
    use super::Env;
    use core::arch::asm;

    pub const ALL: u32 = 0x3d;
    pub const DOWN: u32 = 0x400;
    pub const UP: u32 = 0x800;
    pub const ZERO: u32 = 0xc00;
    pub const START: Env = Env { control: 0x37f, status: 0x1f80 };

    /// The flags of x87 are moved to those of SSE, where they can be changed one by one.
    pub fn get() -> Env {
        let (mut control, mut x87, mut sse) = (0u16, 0u16, 0u32);
        unsafe {
            asm!("fnstcw [{}]", "fnstsw [{}]", "stmxcsr [{}]", in(reg) &raw mut control, in(reg) &raw mut x87, in(reg) &raw mut sse, options(nostack));
        }
        Env { control: control as u32, status: sse | (x87 as u32 & ALL) }
    }
    pub fn set(e: Env) {
        let (control, sse) = (e.control as u16, e.status);
        unsafe {
            asm!("fnclex", "fldcw [{}]", "ldmxcsr [{}]", in(reg) &raw const control, in(reg) &raw const sse, options(nostack));
        }
    }
    pub fn rounding(e: &Env) -> u32 {
        e.control & ZERO
    }
    pub fn round(e: Env, how: u32) -> Env {
        Env { control: e.control & !ZERO | how, status: e.status & !(ZERO << 3) | how << 3 }
    }
}

#[cfg(target_arch = "aarch64")]
mod cpu {
    use super::Env;
    use core::arch::asm;

    pub const ALL: u32 = 0x1f;
    pub const UP: u32 = 0x40_0000;
    pub const DOWN: u32 = 0x80_0000;
    pub const ZERO: u32 = 0xc0_0000;
    pub const START: Env = Env { control: 0, status: 0 };

    pub fn get() -> Env {
        let (control, status): (u64, u64);
        unsafe { asm!("mrs {}, fpcr", "mrs {}, fpsr", out(reg) control, out(reg) status, options(nomem, nostack)) };
        Env { control: control as u32, status: status as u32 }
    }
    pub fn set(e: Env) {
        unsafe { asm!("msr fpcr, {}", "msr fpsr, {}", in(reg) e.control as u64, in(reg) e.status as u64, options(nostack)) };
    }
    pub fn rounding(e: &Env) -> u32 {
        e.control & ZERO
    }
    pub fn round(e: Env, how: u32) -> Env {
        Env { control: e.control & !ZERO | how, ..e }
    }
}

fn flags(which: c_int) -> u32 {
    which as u32 & cpu::ALL
}

#[unsafe(no_mangle)]
pub extern "C" fn feclearexcept(which: c_int) -> c_int {
    let e = cpu::get();
    cpu::set(Env { status: e.status & !flags(which), ..e });
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn fetestexcept(which: c_int) -> c_int {
    (cpu::get().status & flags(which)) as c_int
}

/// Sets the flags. No exception stops the program: there is no call to ask for that.
#[unsafe(no_mangle)]
pub extern "C" fn feraiseexcept(which: c_int) -> c_int {
    let e = cpu::get();
    cpu::set(Env { status: e.status | flags(which), ..e });
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fegetexceptflag(out: *mut c_uint, which: c_int) -> c_int {
    unsafe { *out = cpu::get().status & flags(which) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fesetexceptflag(from: *const c_uint, which: c_int) -> c_int {
    let e = cpu::get();
    let which = flags(which);
    cpu::set(Env { status: e.status & !which | unsafe { *from } & which, ..e });
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn fegetround() -> c_int {
    cpu::rounding(&cpu::get()) as c_int
}

#[unsafe(no_mangle)]
pub extern "C" fn fesetround(how: c_int) -> c_int {
    if how as u32 & !cpu::ZERO != 0 {
        return -1;
    }
    cpu::set(cpu::round(cpu::get(), how as u32));
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fegetenv(out: *mut Env) -> c_int {
    unsafe { *out = cpu::get() };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fesetenv(e: *const Env) -> c_int {
    let e = if e == DEFAULT { cpu::START } else { unsafe { *e } };
    // Only rounding and flags: other bits could make arithmetic stop the program.
    let clean = Env { status: cpu::START.status | e.status & cpu::ALL, ..cpu::START };
    cpu::set(cpu::round(clean, cpu::rounding(&e)));
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn feholdexcept(out: *mut Env) -> c_int {
    unsafe { fegetenv(out) };
    feclearexcept(cpu::ALL as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn feupdateenv(e: *const Env) -> c_int {
    let raised = fetestexcept(cpu::ALL as c_int);
    unsafe { fesetenv(e) };
    feraiseexcept(raised)
}

/// `x` as an integer, rounded as the thread rounds now (`rint`, `lrint`, ...).
pub(crate) fn to_integer(x: f64) -> f64 {
    let r = match cpu::rounding(&cpu::get()) {
        cpu::UP => cmath::ceil(x),
        cpu::DOWN => cmath::floor(x),
        cpu::ZERO => cmath::trunc(x),
        _ => return cmath::rint(x),
    };
    // 0 keeps the sign of what it was.
    if r == 0.0 { cmath::copysign(r, x) } else { r }
}
