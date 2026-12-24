//! No OpenGL (a runner without the `desktop` feature): `SUB _GL` is not run and the
//! `_gl*` statements raise error 270, as outside `SUB _GL`. Same public surface as `gl.rs`.

use std::ffi::c_void;

pub fn set_render(_mode: i32) {}

pub fn presenting() -> bool {
    false
}

pub fn begin_frame(_soft: Option<(&[u32], usize, usize)>) -> Result<(u32, u32), String> {
    Err("no OpenGL in this build".into())
}

pub fn end_frame() {}

pub fn close() {}

pub fn offscreen() -> bool {
    false
}

pub fn in_frame() -> bool {
    false
}

pub fn proc_address(_name: &str) -> *const c_void {
    std::ptr::null()
}

pub fn read_pixels() -> Option<(Vec<u32>, usize, usize)> {
    None
}
