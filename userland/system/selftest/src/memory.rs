//! Programs that take all the memory (`selftest memory`): each ends or is refused, and the system
//! goes on.

use alloc::vec::Vec;

use rt::abi::mmap;
use rt::{fs, proc, shm};

const PIECE: usize = 8 << 20;
const PAGE: usize = 4096;

/// A child that takes memory of this kind for as long as it gets some. 0 when it was refused.
pub fn eat(kind: &str) -> i32 {
    match kind {
        // Nothing refuses it: it is ended at the first page that there is no memory for.
        "pages" => loop {
            let Some(a) = rt::heap::mmap(PIECE, mmap::READ | mmap::WRITE) else { return 2 };
            (0..PIECE).step_by(PAGE).for_each(|i| unsafe { ((a + i) as *mut u8).write_volatile(1) });
        },
        "shared" => {
            let mut len = PIECE;
            while len >= PAGE {
                if shm::create(len).is_err() {
                    len /= 2;
                }
            }
            // The desktop is used meanwhile (`tests/cases/memory-full.test`).
            rt::log("memory: full");
            rt::time::sleep_ms(6000);
            0
        }
        "files" => {
            let data = alloc::vec![7u8; PIECE];
            let mut made = Vec::new();
            loop {
                let path = alloc::format!("/tmp/eat-{}", made.len());
                let full = fs::write(&path, &data).is_err();
                made.push(path);
                if full {
                    break;
                }
            }
            made.iter().for_each(|p| _ = fs::remove(p));
            0
        }
        _ => 1,
    }
}

/// Runs one of each kind, and after each a program that needs memory itself.
pub fn fill() -> i32 {
    let mut failed = 0;
    for kind in ["pages", "shared", "files", "pages"] {
        let code = proc::spawn("/sys/apps/selftest", &["eat", kind]).and_then(proc::wait);
        let right = if kind == "pages" { matches!(code, Ok(c) if c < 0) } else { code == Ok(0) };
        let after = proc::spawn("/sys/apps/selftest", &["float"]).and_then(proc::wait) == Ok(0);
        rt::log(&alloc::format!("memory: {kind} ended with {code:?}, the next program {}", if after { "works" } else { "fails" }));
        failed += i32::from(!right || !after);
    }
    rt::log(if failed == 0 { "memory: PASS" } else { "memory: FAIL" });
    failed
}
