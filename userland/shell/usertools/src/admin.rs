//! `admin PROGRAM [ARGS]`: run a program as root after asking for your
//! password (your account must be an administrator). The program gets this
//! terminal and its signals (Ctrl+C) while it runs.
#![no_std]
#![no_main]

extern crate alloc;

mod common;

use alloc::vec::Vec;

use rt::abi::err;
use rt::{fs, proc, pty, user};

rt::entry!(main);

fn main() -> i32 {
    let args = rt::args();
    let Some(prog) = args.first() else {
        rt::println!("usage: admin <program> [arguments]");
        return 2;
    };
    if user::uid() != user::ROOT {
        let name = user::name_of(user::uid()).unwrap_or_default();
        let Some(pw) = common::read_password(&alloc::format!("Password of {}: ", name)) else {
            rt::println!("admin: a terminal is needed to ask for the password");
            return 1;
        };
        if let Err(e) = user::elevate(&pw) {
            if e == -err::EACCES {
                rt::println!("admin: wrong password, no password set yet (set one with passwd), or not an administrator");
            } else {
                rt::println!("admin: {}", common::why(e));
            }
            return 1;
        }
    }
    let rest: Vec<&str> = args[1..].iter().map(|s| s.as_str()).collect();
    let cwd = fs::getcwd().unwrap_or_default();
    let started = proc::spawn_ex(prog, &rest, &cwd, [0, 1, 2]).or_else(|e| {
        if e != -err::ENOENT || prog.contains('/') {
            return Err(e);
        }
        // The terminal does the rest itself, such as `copy` and `delete`.
        let own: Vec<&str> = ["--do", prog].into_iter().chain(rest.iter().copied()).collect();
        proc::spawn_ex("terminal", &own, &cwd, [0, 1, 2])
    });
    match started {
        Ok(pid) => {
            // Ctrl+C and resizes go to the program while it runs.
            let _ = pty::set_foreground(0, pid);
            let code = proc::wait(pid).unwrap_or(1);
            let _ = pty::set_foreground(0, proc::getpid());
            code
        }
        Err(e) => {
            rt::println!("admin: {}: {}", prog, common::why(e));
            127
        }
    }
}
