//! What programs may do that concerns the whole computer ([`abi::permission`]).
//!
//! A program does not have to ask: the call that needs a permission waits for the user, and gives
//! `EPERM` if the answer is no. What is here is for the settings, for the desktop, which shows the
//! questions, and for programs that run scripts.

use alloc::string::String;
use alloc::vec::Vec;
use core::marker::PhantomData;

use abi::permission::{COUNT, TYPED, op};
use abi::sys;

use crate::sys::{call2, call3, call5, check};

pub use permit::{Asked, State};

/// As long as this exists, the thread that made it acts for a script, and so do the threads and
/// programs that it starts meanwhile.
pub struct ActsFor {
    /// It belongs to its thread.
    _thread: PhantomData<*const ()>,
}

/// Everything from now on is done for the script `path`, whose content is `text`: the user is asked
/// about the script, not about the program that runs it. `typed`: the user typed its name just now.
pub fn act_for(path: &str, text: &[u8], typed: bool) -> Result<ActsFor, isize> {
    let flags = if typed { TYPED } else { 0 };
    check(call5(sys::ACT_FOR, path.as_ptr() as usize, path.len(), text.as_ptr() as usize, text.len(), flags))?;
    Ok(ActsFor { _thread: PhantomData })
}

impl Drop for ActsFor {
    fn drop(&mut self) {
        call2(sys::ACT_FOR, 0, 0);
    }
}

/// Text that `op` gives.
fn text(op: usize) -> Result<String, isize> {
    let mut buf = alloc::vec![0u8; 4096];
    loop {
        let n = check(call3(sys::PERMISSION, op, buf.as_mut_ptr() as usize, buf.len()))?;
        if n <= buf.len() {
            buf.truncate(n);
            return Ok(String::from_utf8_lossy(&buf).into_owned());
        }
        buf.resize(n, 0);
    }
}

/// Whether the user is asked at all, and what they said about which program.
pub fn list() -> Result<(bool, Vec<(String, [State; COUNT])>), isize> {
    text(op::LIST).map(|t| permit::read_list(&t))
}

/// Changes an answer about a program of [`list`].
pub fn set(path: &str, kind: usize, state: State) -> Result<(), isize> {
    check(call5(sys::PERMISSION, op::SET, path.as_ptr() as usize, path.len(), kind, state.number())).map(|_| ())
}

/// The user is asked about this program again.
pub fn forget(path: &str) -> Result<(), isize> {
    check(call3(sys::PERMISSION, op::FORGET, path.as_ptr() as usize, path.len())).map(|_| ())
}

/// Asks the user from now on, or allows everything.
pub fn set_asking(on: bool) -> Result<(), isize> {
    check(call2(sys::PERMISSION, op::SWITCH, usize::from(on))).map(|_| ())
}

/// What the user is asked right now (desktop only).
pub fn asked() -> Option<Asked> {
    text(op::ASKED).ok().and_then(|t| Asked::read(&t))
}

/// What the user said to question `id` (desktop only).
pub fn answer(id: u32, state: State) -> Result<(), isize> {
    check(call3(sys::PERMISSION, op::ANSWER, id as usize, state.number())).map(|_| ())
}
