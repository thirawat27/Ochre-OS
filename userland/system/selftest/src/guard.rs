//! What a program may hand to the kernel to start with (addresses of threads and programs), and
//! that two programs which do something at the same moment do not get at what is not theirs.

use alloc::format;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

use rt::abi::{err, layout, mmap, open, sig};
use rt::{fs, proc, sys, thread, user};

const PAGE: usize = 4096;
const ADDRESSES: [usize; 6] = [0, PAGE, layout::USER_MAX, 1 << 63, 0xffff_8000_0000_1000, usize::MAX];

/// Every check: (name, passed).
pub fn checks() -> [(&'static str, bool); 4] {
    [
        ("unmapped memory has no old writers", unmap_race(400)),
        ("a file made meanwhile keeps its rights", create_race()),
        ("thread start outside of the program", crate::run(&["guard-threads"]) == 0),
        ("program start outside of its code", entries()),
    ]
}

pub fn child(name: &str, arg: Option<&str>) -> i32 {
    let ms = arg.and_then(|a| a.parse().ok()).unwrap_or(400);
    match name {
        "guard-threads" => threads(),
        "guard-unmap" => unmap(ms),
        "guard-watch" => watch(ms),
        "guard-create" => create(ms),
        // For longer than at the start of the system.
        "guard-long" => {
            // With little memory left, what is given back is soon in use again.
            let most = rt::sysinfo().free_mem.saturating_sub(REST) as usize / PAGE;
            let filled = rt::heap::mmap(most * PAGE, mmap::READ | mmap::WRITE);
            if let Some(a) = filled {
                (0..most).for_each(|i| unsafe { ((a + i * PAGE) as *mut u8).write_volatile(1) });
            }
            let ok = filled.is_some() && unmap_race(ms);
            rt::println!("guard: {}", if ok { "PASS" } else { "FAIL" });
            !ok as i32
        }
        _ => 2,
    }
}

// ---- starting -----------------------------------------------------------------------------

fn threads() -> i32 {
    extern "C" fn end(_: usize) -> ! {
        loop {
            sys::call0(sys::THREAD_EXIT);
        }
    }
    let Some(stack) = rt::heap::mmap(4 * PAGE, mmap::READ | mmap::WRITE) else { return 2 };
    let top = stack + 4 * PAGE;
    let start = |entry, stack| sys::call3(sys::THREAD_CREATE, entry, stack, 0) == -err::EINVAL;
    let entry = end as *const () as usize;
    let mut ok: Vec<bool> = ADDRESSES.iter().map(|&a| start(a, top)).collect();
    // The end of what programs can have is an end of a stack too.
    ok.extend(ADDRESSES.iter().filter(|&&a| a != layout::USER_MAX).map(|&a| start(entry, a)));
    ok.push(sys::call3(sys::THREAD_CREATE, entry, top, 0) > 0);
    !crate::check_all("guard threads", &ok) as i32
}

/// Behind the headers.
const CODE: usize = 120;

/// A program with one segment of a page at `at`, for this processor. What it does is `EXIT(0)`.
fn program(at: usize, flags: u32, entry: usize) -> Vec<u8> {
    let machine: u16 = if cfg!(target_arch = "x86_64") { 62 } else { 183 };
    let mut b = Vec::from(*b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x02\0");
    b.extend(machine.to_le_bytes());
    b.extend(1u32.to_le_bytes());
    [entry as u64, 64, 0].iter().for_each(|v| b.extend(v.to_le_bytes()));
    b.extend(0u32.to_le_bytes());
    [64u16, 56, 1, 0, 0, 0].iter().for_each(|v| b.extend(v.to_le_bytes()));
    b.extend(1u32.to_le_bytes());
    b.extend(flags.to_le_bytes());
    [0, at as u64, at as u64, CODE as u64 + 12, PAGE as u64, PAGE as u64].iter().for_each(|v| b.extend(v.to_le_bytes()));
    let n = sys::EXIT as u32;
    if cfg!(target_arch = "x86_64") {
        b.push(0xb8); // mov eax, n; xor edi, edi; syscall
        b.extend(n.to_le_bytes());
        b.extend([0x31, 0xff, 0x0f, 0x05, 0, 0, 0]);
    } else {
        // mov x8, n; mov x0, 0; svc 0
        [0xd280_0008 | n << 5, 0xd280_0000, 0xd400_0001].iter().for_each(|v: &u32| b.extend(v.to_le_bytes()));
    }
    b
}

fn entries() -> bool {
    const FILE: &str = "/tmp/.guard-program";
    const AT: usize = layout::USER_MIN;
    let refused = |at, flags, entry| {
        let made = fs::write(FILE, &program(at, flags, entry)).is_ok() && user::chmod(FILE, 0o755).is_ok();
        made && proc::spawn(FILE, &[]).and_then(proc::wait) == Err(-err::ENOEXEC)
    };
    let mut ok = Vec::from([
        // In what it may only read, behind its end, and in the last page: what follows that is no address.
        refused(AT, 4, AT + CODE),
        refused(AT, 5, AT + PAGE),
        refused(layout::USER_MAX - PAGE, 5, layout::USER_MAX - PAGE + CODE),
    ]);
    ok.extend(ADDRESSES.iter().map(|&a| refused(AT, 5, a)));
    // The same file starts with an entry in its code.
    let whole = fs::write(FILE, &program(AT, 5, AT + CODE)).is_ok() && user::chmod(FILE, 0o755).is_ok();
    ok.push(whole && proc::spawn(FILE, &[]).and_then(proc::wait) == Ok(0));
    let _ = fs::remove(FILE);
    crate::check_all("guard entries", &ok)
}

// ---- at the same moment ---------------------------------------------------------------------

/// One program gives memory back while its threads still write there. Others take memory
/// meanwhile, and nothing may change in theirs.
fn unmap_race(ms: u64) -> bool {
    let ms = format!("{ms}");
    let run = |what: &str| proc::spawn("/sys/apps/selftest", &[what, &ms]);
    let all = [run("guard-watch"), run("guard-watch"), run("guard-unmap")];
    let ended = all.map(|p| p.and_then(proc::wait) == Ok(0));
    crate::check_all("guard unmap", &ended)
}

/// Bytes that the long test leaves: the reserve of the kernel and a little for programs.
const REST: u64 = 128 << 20;
/// Where in each page the writers write.
const SPOT: usize = 0x800;
const WRITTEN: u64 = 0x5752_4954_5445_4e21;
static STARTED: AtomicU32 = AtomicU32::new(0);
static ENDED: AtomicU32 = AtomicU32::new(0);

/// The writers end here, when their memory is gone.
extern "C" fn gone(_: u32) {
    ENDED.fetch_add(1, Ordering::SeqCst);
    sys::call0(sys::THREAD_EXIT);
}

fn unmap(ms: u64) -> i32 {
    const WRITERS: u32 = 2;
    // The more there is to give back, the longer it takes.
    let pages = if ms > 1000 { 4096 } else { 512 };
    if rt::signal::handle(sig::SEGV, gone).is_err() {
        return 2;
    }
    let end = rt::time::uptime_ms() + ms;
    let mut rounds = 0;
    while rt::time::uptime_ms() < end {
        let Some(a) = rt::heap::mmap(pages * PAGE, mmap::READ | mmap::WRITE) else { return 3 };
        let write = move |i: usize| unsafe { ((a + i * PAGE + SPOT) as *mut u64).write_volatile(WRITTEN) };
        (0..pages).for_each(write);
        STARTED.store(0, Ordering::SeqCst);
        ENDED.store(0, Ordering::SeqCst);
        for _ in 0..WRITERS {
            let writer = move || {
                STARTED.fetch_add(1, Ordering::SeqCst);
                loop {
                    (0..pages).for_each(write);
                }
            };
            if thread::spawn_with_stack(64 << 10, writer).is_err() {
                return 4;
            }
        }
        while STARTED.load(Ordering::SeqCst) < WRITERS {
            rt::time::sleep_ms(1);
        }
        rt::heap::munmap(a, pages * PAGE);
        while ENDED.load(Ordering::SeqCst) < WRITERS {
            rt::time::sleep_ms(1);
        }
        rounds += 1;
    }
    if ms > 1000 {
        rt::log(&format!("guard: {rounds} rounds of unmapping"));
    }
    0
}

fn watch(ms: u64) -> i32 {
    const LEN: usize = 64;
    let own = 0x4d45_4d4f_0000_0000 | proc::getpid() as u64;
    let end = rt::time::uptime_ms() + ms;
    while rt::time::uptime_ms() < end {
        let Some(a) = rt::heap::mmap(LEN * PAGE, mmap::READ | mmap::WRITE) else { return 3 };
        let spot = |i: usize| (a + i * PAGE + SPOT) as *mut u64;
        for i in 0..LEN {
            let fresh = unsafe { spot(i).read_volatile() };
            if fresh != 0 {
                rt::log(&format!("selftest: guard: a new page holds {fresh:#x}"));
                return 1;
            }
            unsafe { spot(i).write_volatile(own) };
        }
        for i in (0..LEN).cycle().take(8 * LEN) {
            let now = unsafe { spot(i).read_volatile() };
            if now != own {
                rt::log(&format!("selftest: guard: a page of this program changed to {now:#x}"));
                return 1;
            }
        }
        rt::heap::munmap(a, LEN * PAGE);
    }
    0
}

const RACE: &str = "/tmp/.guard-race";

/// Root and another user make the same file again and again. What root made is not open for
/// writing to the other one, however close that was.
fn create_race() -> bool {
    use open::{CREATE, WRITE};
    let link = "/tmp/.guard-link";
    let _ = fs::remove(link);
    // A link to nothing is not a file to write to either.
    let dangling = fs::symlink("/tmp/.guard-nothing", link).is_ok() && fs::File::open(link, CREATE | WRITE).err() == Some(-err::ENOENT);
    let _ = fs::remove(link);
    let Ok(other) = proc::spawn("/sys/apps/selftest", &["guard-create", "300"]) else { return false };
    let code = loop {
        match proc::wait_timeout(other, 0) {
            Err(e) if e == -err::ETIMEDOUT || e == -err::EINTR => {}
            code => break code,
        }
        drop(fs::File::open(RACE, CREATE | WRITE));
        let _ = fs::remove(RACE);
    };
    let _ = fs::remove(RACE);
    crate::check_all("guard create", &[dangling, code == Ok(0)])
}

fn create(ms: u64) -> i32 {
    const OTHER: u32 = 2000;
    if user::set_gid(OTHER).is_err() || user::set_uid(OTHER).is_err() {
        return 2;
    }
    let end = rt::time::uptime_ms() + ms;
    while rt::time::uptime_ms() < end {
        if let Ok(f) = fs::File::open(RACE, open::CREATE | open::WRITE)
            && f.stat().is_ok_and(|s| s.uid != OTHER)
        {
            rt::println!("selftest: guard: root's file was opened for writing");
            return 1;
        }
        let _ = fs::remove(RACE);
    }
    0
}
