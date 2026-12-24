//! `pthread.h`, `semaphore.h` and what `threads.h` is made of: threads with
//! their own `errno`, keys and `_Thread_local` variables, and locks that
//! sleep in the kernel (`FUTEX_WAIT`).
//!
//! The kernel keeps no per-thread pointer for programs. A thread is found by
//! its stack instead: every stack belongs to a [`Slot`] that is never freed,
//! only used again by a later thread, so the list of them can be read
//! without a lock.

use alloc::alloc::{Layout, alloc_zeroed, dealloc};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::ffi::{c_int, c_uint, c_void};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering};

use crate::unistd::timespec;
use crate::{EINVAL, errno, set_errno};
use rt::sys::{self, call2, call3};

const EPERM: c_int = abi::err::EPERM as c_int;
const EBUSY: c_int = abi::err::EBUSY as c_int;
const EAGAIN: c_int = abi::err::EAGAIN as c_int;
const ETIMEDOUT: c_int = abi::err::ETIMEDOUT as c_int;
const ESRCH: c_int = abi::err::ESRCH as c_int;
const EDEADLK: c_int = 35;
const EOVERFLOW: c_int = 75;

// ---- threads ---------------------------------------------------------------------------

const KEYS: usize = 128;
/// Memory for a stack is used only where the thread touches it.
const STACK: usize = 1 << 20;
const MIN_STACK: usize = 64 * 1024;

/// States of a [`Slot`].
const FREE: u32 = 0;
const JOINABLE: u32 = 1;
const DETACHED: u32 = 2;
const EXITED: u32 = 3;

type Start = extern "C" fn(*mut c_void) -> *mut c_void;

/// One thread. `pthread_t` is a pointer to it.
pub struct Slot {
    base: usize,
    len: usize,
    next: AtomicPtr<Slot>,
    state: AtomicU32,
    /// 1 once the thread no longer touches its stack.
    done: AtomicU32,
    /// Only the thread itself uses what is in here (and who joins it, after `done`).
    own: UnsafeCell<Own>,
    keys: [AtomicPtr<c_void>; KEYS],
}

struct Own {
    errno: c_int,
    start: Option<Start>,
    arg: *mut c_void,
    result: *mut c_void,
    cleanup: *mut Cleanup,
    /// This thread's copies of the `_Thread_local` variables.
    locals: Vec<Option<(*mut u8, Layout)>>,
}

unsafe impl Sync for Slot {}

impl Slot {
    const fn new(base: usize, len: usize) -> Slot {
        Slot {
            base,
            len,
            next: AtomicPtr::new(null_mut()),
            state: AtomicU32::new(JOINABLE),
            done: AtomicU32::new(0),
            own: UnsafeCell::new(Own { errno: 0, start: None, arg: null_mut(), result: null_mut(), cleanup: null_mut(), locals: Vec::new() }),
            keys: [const { AtomicPtr::new(null_mut()) }; KEYS],
        }
    }

    #[allow(clippy::mut_from_ref)]
    unsafe fn own(&self) -> &mut Own {
        unsafe { &mut *self.own.get() }
    }
}

/// The thread `main` runs in.
static MAIN: Slot = Slot::new(0, 0);
/// The others, newest first.
static SLOTS: AtomicPtr<Slot> = AtomicPtr::new(null_mut());
/// Threads that have not ended.
static LIVE: AtomicU32 = AtomicU32::new(1);

fn slots() -> impl Iterator<Item = &'static Slot> {
    let mut p = SLOTS.load(Ordering::Acquire);
    core::iter::from_fn(move || {
        let s: &'static Slot = unsafe { p.as_ref()? };
        p = s.next.load(Ordering::Acquire);
        Some(s)
    })
}

/// The calling thread.
fn me() -> &'static Slot {
    let here = 0u8;
    let sp = &raw const here as usize;
    slots().find(|s| sp.wrapping_sub(s.base) < s.len).unwrap_or(&MAIN)
}

pub(crate) fn errno_place() -> *mut c_int {
    unsafe { &raw mut me().own().errno }
}

/// Set `*done = 1`, wake who joins, end the thread: in registers only, since
/// the stack may be another thread's as soon as `done` is set.
unsafe fn finish(done: *const u32) -> ! {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!(
            "mov dword ptr [rdi], 1",
            "mov rax, {wake}",
            "mov rsi, -1",
            "syscall",
            "mov rax, {exit}",
            "syscall",
            "ud2",
            wake = const sys::FUTEX_WAKE,
            exit = const sys::THREAD_EXIT,
            in("rdi") done,
            options(noreturn)
        );
    }
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!(
            "mov w9, #1",
            "stlr w9, [x0]",
            "mov x8, #{wake}",
            "mov x1, #-1",
            "svc #0",
            "mov x8, #{exit}",
            "svc #0",
            "brk #0",
            wake = const sys::FUTEX_WAKE,
            exit = const sys::THREAD_EXIT,
            in("x0") done,
            options(noreturn)
        );
    }
}

extern "C" fn thread_start(arg: usize) -> ! {
    let slot = unsafe { &*(arg as *const Slot) };
    let own = unsafe { slot.own() };
    let result = own.start.map_or(null_mut(), |f| f(own.arg));
    unsafe { pthread_exit(result) }
}

#[repr(C)]
pub struct pthread_attr_t {
    stack: usize,
    detached: c_int,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_create(out: *mut *const Slot, attr: *const pthread_attr_t, f: Option<Start>, arg: *mut c_void) -> c_int {
    let (stack, detached) = unsafe { attr.as_ref() }.map_or((STACK, false), |a| (a.stack, a.detached != 0));
    let Some(len) = stack.max(MIN_STACK).checked_next_multiple_of(4096) else { return EINVAL };
    if f.is_none() {
        return EINVAL;
    }
    let _g = LIB.hold();
    let used = slots().find(|s| s.len >= len && s.state.load(Ordering::Acquire) == FREE && s.done.load(Ordering::Acquire) == 1);
    let slot = match used {
        Some(s) => s,
        None => {
            let Some(base) = rt::heap::mmap(len, abi::mmap::READ | abi::mmap::WRITE) else { return EAGAIN };
            let s = Box::leak(Box::new(Slot::new(base, len)));
            s.next = AtomicPtr::new(SLOTS.load(Ordering::Relaxed));
            SLOTS.store(s, Ordering::Release);
            s
        }
    };
    let own = unsafe { slot.own() };
    *own = Own { errno: 0, start: f, arg, result: null_mut(), cleanup: null_mut(), locals: Vec::new() };
    slot.keys.iter().for_each(|k| k.store(null_mut(), Ordering::Relaxed));
    slot.done.store(0, Ordering::Relaxed);
    slot.state.store(if detached { DETACHED } else { JOINABLE }, Ordering::Release);
    LIVE.fetch_add(1, Ordering::AcqRel);
    if !out.is_null() {
        unsafe { *out = slot };
    }
    if call3(sys::THREAD_CREATE, thread_start as *const () as usize, slot.base + slot.len, slot as *const Slot as usize) < 0 {
        LIVE.fetch_sub(1, Ordering::AcqRel);
        slot.state.store(FREE, Ordering::Relaxed);
        slot.done.store(1, Ordering::Release);
        return EAGAIN;
    }
    0
}

/// End the calling thread. The program ends with the last of them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_exit(result: *mut c_void) -> ! {
    let slot = me();
    let own = unsafe { slot.own() };
    while let Some(c) = unsafe { own.cleanup.as_ref() } {
        own.cleanup = c.next;
        (c.f)(c.arg);
    }
    // A destructor may set a value again: a few rounds, as POSIX says.
    for _ in 0..4 {
        let mut again = false;
        for (value, key) in slot.keys.iter().zip(&DESTRUCTORS) {
            let v = value.swap(null_mut(), Ordering::Relaxed);
            let f = key.load(Ordering::Acquire);
            if !v.is_null() && f > NO_DESTRUCTOR {
                again = true;
                let f: extern "C" fn(*mut c_void) = unsafe { core::mem::transmute(f) };
                f(v);
            }
        }
        if !again {
            break;
        }
    }
    for (p, l) in core::mem::take(&mut own.locals).into_iter().flatten() {
        unsafe { dealloc(p, l) };
    }
    own.result = result;
    if LIVE.fetch_sub(1, Ordering::AcqRel) == 1 {
        crate::stdlib::exit(0);
    }
    if slot.state.compare_exchange(JOINABLE, EXITED, Ordering::AcqRel, Ordering::Acquire).is_err() {
        slot.state.store(FREE, Ordering::Release);
    }
    unsafe { finish(slot.done.as_ptr()) }
}

/// A `pthread_t` from C, if it is one of a thread that can still be waited for.
fn thread(t: *const Slot) -> Result<&'static Slot, c_int> {
    let s = if core::ptr::eq(t, &MAIN) { Some(&MAIN) } else { slots().find(|s| core::ptr::eq(*s, t)) };
    match s.map(|s| (s, s.state.load(Ordering::Acquire))) {
        None | Some((_, FREE)) => Err(ESRCH),
        Some((_, DETACHED)) => Err(EINVAL),
        Some((s, _)) => Ok(s),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_join(t: *const Slot, result: *mut *mut c_void) -> c_int {
    let s = match thread(t) {
        Ok(s) if core::ptr::eq(s, me()) => return EDEADLK,
        Ok(s) => s,
        Err(e) => return e,
    };
    while s.done.load(Ordering::Acquire) == 0 {
        futex_wait(&s.done, 0, usize::MAX);
    }
    let value = unsafe { s.own() }.result;
    // Two threads must not join the same one; if they do, one of them is told.
    if s.state.compare_exchange(EXITED, FREE, Ordering::AcqRel, Ordering::Acquire).is_err() {
        return EINVAL;
    }
    if !result.is_null() {
        unsafe { *result = value };
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_detach(t: *const Slot) -> c_int {
    let s = match thread(t) {
        Ok(s) => s,
        Err(e) => return e,
    };
    if s.state.compare_exchange(JOINABLE, DETACHED, Ordering::AcqRel, Ordering::Acquire).is_err() {
        s.state.store(FREE, Ordering::Release);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_self() -> *const Slot {
    me()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_init(a: *mut pthread_attr_t) -> c_int {
    unsafe { *a = pthread_attr_t { stack: STACK, detached: 0 } };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_attr_setstacksize(a: *mut pthread_attr_t, n: usize) -> c_int {
    if !(16384..=1 << 30).contains(&n) {
        return EINVAL;
    }
    unsafe { (*a).stack = n };
    0
}

#[repr(C)]
pub struct Cleanup {
    f: extern "C" fn(*mut c_void),
    arg: *mut c_void,
    next: *mut Cleanup,
}

/// `pthread_cleanup_push`: the entry is on the caller's stack.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _ochre_cleanup_push(c: *mut Cleanup) {
    unsafe {
        let own = me().own();
        (*c).next = own.cleanup;
        own.cleanup = c;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn _ochre_cleanup_pop(c: *mut Cleanup, run: c_int) {
    unsafe {
        me().own().cleanup = (*c).next;
        if run != 0 {
            ((*c).f)((*c).arg);
        }
    }
}

// ---- values of a thread ------------------------------------------------------------------

/// What a key is used with: 0 nothing, 1 no destructor, or the destructor.
static DESTRUCTORS: [AtomicUsize; KEYS] = [const { AtomicUsize::new(0) }; KEYS];
const NO_DESTRUCTOR: usize = 1;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_key_create(key: *mut c_uint, f: Option<extern "C" fn(*mut c_void)>) -> c_int {
    let f = f.map_or(NO_DESTRUCTOR, |f| f as usize);
    let Some(k) = DESTRUCTORS.iter().position(|d| d.compare_exchange(0, f, Ordering::AcqRel, Ordering::Relaxed).is_ok()) else {
        return EAGAIN;
    };
    // The key may have been another one before.
    slots().chain([&MAIN]).for_each(|s| s.keys[k].store(null_mut(), Ordering::Relaxed));
    unsafe { *key = k as c_uint };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_key_delete(key: c_uint) -> c_int {
    match DESTRUCTORS.get(key as usize) {
        Some(d) if d.swap(0, Ordering::AcqRel) != 0 => 0,
        _ => EINVAL,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_getspecific(key: c_uint) -> *mut c_void {
    me().keys.get(key as usize).map_or(null_mut(), |v| v.load(Ordering::Relaxed))
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_setspecific(key: c_uint, value: *const c_void) -> c_int {
    if DESTRUCTORS.get(key as usize).is_none_or(|d| d.load(Ordering::Acquire) == 0) {
        return EINVAL;
    }
    me().keys[key as usize].store(value as *mut c_void, Ordering::Relaxed);
    0
}

/// What the compiler makes of a `_Thread_local` variable (`-femulated-tls`).
#[repr(C)]
pub struct Local {
    size: usize,
    align: usize,
    /// Its number, from 1; 0 until it is first used.
    number: AtomicUsize,
    initial: *const u8,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __emutls_get_address(v: *const Local) -> *mut c_void {
    static LAST: AtomicUsize = AtomicUsize::new(0);
    let v = unsafe { &*v };
    let mut n = v.number.load(Ordering::Acquire);
    if n == 0 {
        let _g = LIB.hold();
        n = v.number.load(Ordering::Acquire);
        if n == 0 {
            n = LAST.fetch_add(1, Ordering::Relaxed) + 1;
            v.number.store(n, Ordering::Release);
        }
    }
    let locals = unsafe { &mut me().own().locals };
    if locals.len() < n {
        locals.resize(n, None);
    }
    let (p, _) = *locals[n - 1].get_or_insert_with(|| {
        let l = Layout::from_size_align(v.size.max(1), v.align.max(1)).expect("the layout of a variable");
        let p = unsafe { alloc_zeroed(l) };
        if p.is_null() {
            crate::stdlib::abort();
        }
        if !v.initial.is_null() {
            unsafe { core::ptr::copy_nonoverlapping(v.initial, p, v.size) };
        }
        (p, l)
    });
    p as *mut c_void
}

// ---- waiting --------------------------------------------------------------------------------

/// Sleep while `*word == seen`; false when `ms` have passed.
fn futex_wait(word: &AtomicU32, seen: u32, ms: usize) -> bool {
    call3(sys::FUTEX_WAIT, word.as_ptr() as usize, seen as usize, ms) != -abi::err::ETIMEDOUT
}

fn futex_wake(word: *const AtomicU32, n: usize) {
    call2(sys::FUTEX_WAKE, word as usize, n);
}

/// The time to wait until `t` on a clock: `None` when it has passed, and an error for no time at all.
fn until(t: *const timespec, clock: c_int) -> Result<Option<usize>, c_int> {
    let Some(t) = (unsafe { t.as_ref() }) else { return Ok(Some(usize::MAX)) };
    if !(0..1_000_000_000).contains(&t.tv_nsec) {
        return Err(EINVAL);
    }
    let mut now = timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { crate::time::clock_gettime(clock, &mut now) };
    let ns = (t.tv_sec as i128 - now.tv_sec as i128) * 1_000_000_000 + (t.tv_nsec - now.tv_nsec) as i128;
    Ok((ns > 0).then(|| ((ns + 999_999) / 1_000_000).min(1 << 40) as usize))
}

/// Take the lock in `word` (0 free, 1 held, 2 held and wanted).
fn lock_word(word: &AtomicU32, t: *const timespec) -> Result<(), c_int> {
    if word.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() {
        return Ok(());
    }
    while word.swap(2, Ordering::Acquire) != 0 {
        let ms = until(t, 0)?.ok_or(ETIMEDOUT)?;
        futex_wait(word, 2, ms);
    }
    Ok(())
}

fn unlock_word(word: &AtomicU32) {
    let at = &raw const *word;
    if word.swap(0, Ordering::Release) == 2 {
        // Whoever got the lock may have freed it by now: only its address is used.
        futex_wake(at, 1);
    }
}

// ---- locks of the library itself ----------------------------------------------------------

/// A lock its owner can take again.
pub(crate) struct Lock {
    word: AtomicU32,
    owner: AtomicUsize,
    times: AtomicU32,
}

/// For the state of the library that is not a stream's.
pub(crate) static LIB: Lock = Lock::new();

pub(crate) struct Held<'a>(&'a Lock);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.unlock();
    }
}

impl Lock {
    pub(crate) const fn new() -> Lock {
        Lock { word: AtomicU32::new(0), owner: AtomicUsize::new(0), times: AtomicU32::new(0) }
    }

    pub(crate) fn hold(&self) -> Held<'_> {
        self.lock();
        Held(self)
    }

    /// Whether the caller had it already, and so has it once more.
    fn again(&self, who: usize) -> bool {
        let mine = self.owner.load(Ordering::Relaxed) == who;
        if mine {
            self.times.fetch_add(1, Ordering::Relaxed);
        }
        mine
    }

    pub(crate) fn lock(&self) {
        let who = me() as *const Slot as usize;
        if !self.again(who) {
            let _ = lock_word(&self.word, core::ptr::null());
            self.owner.store(who, Ordering::Relaxed);
        }
    }

    pub(crate) fn try_lock(&self) -> bool {
        let who = me() as *const Slot as usize;
        if self.again(who) {
            return true;
        }
        let got = self.word.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok();
        if got {
            self.owner.store(who, Ordering::Relaxed);
        }
        got
    }

    pub(crate) fn unlock(&self) {
        if self.times.load(Ordering::Relaxed) > 0 {
            self.times.fetch_sub(1, Ordering::Relaxed);
            return;
        }
        self.owner.store(0, Ordering::Relaxed);
        unlock_word(&self.word);
    }
}

// ---- mutexes ---------------------------------------------------------------------------------

const NORMAL: c_int = 0;
const RECURSIVE: c_int = 1;

#[repr(C)]
pub struct pthread_mutex_t {
    word: AtomicU32,
    kind: c_int,
    times: AtomicU32,
    owner: AtomicUsize,
}

impl pthread_mutex_t {
    /// What the kinds that know their owner do when the caller is it.
    fn owned(&self, busy: c_int) -> Option<c_int> {
        if self.kind == NORMAL || self.owner.load(Ordering::Relaxed) != me() as *const Slot as usize {
            return None;
        }
        if self.kind == RECURSIVE {
            self.times.fetch_add(1, Ordering::Relaxed);
            return Some(0);
        }
        Some(busy)
    }

    fn own(&self) -> c_int {
        if self.kind != NORMAL {
            self.owner.store(me() as *const Slot as usize, Ordering::Relaxed);
        }
        0
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_init(m: *mut pthread_mutex_t, kind: *const c_int) -> c_int {
    let kind = unsafe { kind.as_ref() }.copied().unwrap_or(NORMAL);
    unsafe { m.write(pthread_mutex_t { word: AtomicU32::new(0), kind, times: AtomicU32::new(0), owner: AtomicUsize::new(0) }) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_destroy(m: *mut pthread_mutex_t) -> c_int {
    if unsafe { &*m }.word.load(Ordering::Relaxed) == 0 { 0 } else { EBUSY }
}

/// `t` NULL waits as long as it takes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_timedlock(m: *mut pthread_mutex_t, t: *const timespec) -> c_int {
    let m = unsafe { &*m };
    if let Some(r) = m.owned(EDEADLK) {
        return r;
    }
    match lock_word(&m.word, t) {
        Ok(()) => m.own(),
        Err(e) => e,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_lock(m: *mut pthread_mutex_t) -> c_int {
    unsafe { pthread_mutex_timedlock(m, core::ptr::null()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_trylock(m: *mut pthread_mutex_t) -> c_int {
    let m = unsafe { &*m };
    if let Some(r) = m.owned(EBUSY) {
        return r;
    }
    if m.word.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() { m.own() } else { EBUSY }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_unlock(m: *mut pthread_mutex_t) -> c_int {
    let m = unsafe { &*m };
    if m.kind != NORMAL {
        if m.owner.load(Ordering::Relaxed) != me() as *const Slot as usize {
            return EPERM;
        }
        if m.times.load(Ordering::Relaxed) > 0 {
            m.times.fetch_sub(1, Ordering::Relaxed);
            return 0;
        }
        m.owner.store(0, Ordering::Relaxed);
    }
    unlock_word(&m.word);
    0
}

// ---- conditions ---------------------------------------------------------------------------------

#[repr(C)]
pub struct pthread_cond_t {
    seq: AtomicU32,
    clock: c_int,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_init(c: *mut pthread_cond_t, clock: *const c_int) -> c_int {
    unsafe { c.write(pthread_cond_t { seq: AtomicU32::new(0), clock: clock.as_ref().copied().unwrap_or(0) }) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_timedwait(c: *mut pthread_cond_t, m: *mut pthread_mutex_t, t: *const timespec) -> c_int {
    let c = unsafe { &*c };
    let seen = c.seq.load(Ordering::Acquire);
    let ms = match until(t, c.clock) {
        Ok(Some(ms)) => ms,
        Ok(None) => return ETIMEDOUT,
        Err(e) => return e,
    };
    let r = unsafe { pthread_mutex_unlock(m) };
    if r != 0 {
        return r;
    }
    let woken = futex_wait(&c.seq, seen, ms);
    unsafe { pthread_mutex_lock(m) };
    if woken || c.seq.load(Ordering::Acquire) != seen { 0 } else { ETIMEDOUT }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_wait(c: *mut pthread_cond_t, m: *mut pthread_mutex_t) -> c_int {
    unsafe { pthread_cond_timedwait(c, m, core::ptr::null()) }
}

fn wake(c: *mut pthread_cond_t, n: usize) -> c_int {
    let c = unsafe { &*c };
    c.seq.fetch_add(1, Ordering::Release);
    futex_wake(&c.seq, n);
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_signal(c: *mut pthread_cond_t) -> c_int {
    wake(c, 1)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_broadcast(c: *mut pthread_cond_t) -> c_int {
    wake(c, usize::MAX)
}

// ---- many readers or one writer --------------------------------------------------------------------

/// The value of a lock a writer has; otherwise it is the number of readers.
const WRITER: u32 = u32::MAX;

/// Wait until `next` gives a new value for the word, and store it.
fn change(word: &AtomicU32, wait: bool, next: impl Fn(u32) -> Option<u32>) -> c_int {
    loop {
        let v = word.load(Ordering::Relaxed);
        match next(v) {
            Some(n) if word.compare_exchange_weak(v, n, Ordering::AcqRel, Ordering::Relaxed).is_ok() => return 0,
            Some(_) => {}
            None if !wait => return EBUSY,
            None => {
                futex_wait(word, v, usize::MAX);
            }
        }
    }
}

fn read(v: u32) -> Option<u32> {
    (v < WRITER - 1).then(|| v + 1)
}

fn write(v: u32) -> Option<u32> {
    (v == 0).then_some(WRITER)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_rdlock(l: *const AtomicU32) -> c_int {
    change(unsafe { &*l }, true, read)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_tryrdlock(l: *const AtomicU32) -> c_int {
    change(unsafe { &*l }, false, read)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_wrlock(l: *const AtomicU32) -> c_int {
    change(unsafe { &*l }, true, write)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_trywrlock(l: *const AtomicU32) -> c_int {
    change(unsafe { &*l }, false, write)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_unlock(l: *const AtomicU32) -> c_int {
    let word = unsafe { &*l };
    match word.try_update(Ordering::AcqRel, Ordering::Relaxed, |v| if v == WRITER { Some(0) } else { v.checked_sub(1) }) {
        Ok(WRITER | 1) => futex_wake(l, usize::MAX),
        Ok(_) => {}
        Err(_) => return EPERM,
    }
    0
}

// ---- once, barriers, semaphores -------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_once(once: *const AtomicU32, f: extern "C" fn()) -> c_int {
    let word = unsafe { &*once };
    loop {
        match word.compare_exchange(0, 1, Ordering::Acquire, Ordering::Acquire) {
            Ok(_) => {
                f();
                word.store(2, Ordering::Release);
                futex_wake(once, usize::MAX);
                return 0;
            }
            Err(2) => return 0,
            Err(_) => {
                futex_wait(word, 1, usize::MAX);
            }
        }
    }
}

#[repr(C)]
pub struct pthread_barrier_t {
    word: AtomicU32,
    round: AtomicU32,
    waiting: AtomicU32,
    count: c_uint,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_barrier_init(b: *mut pthread_barrier_t, _attr: *const c_void, count: c_uint) -> c_int {
    if count == 0 {
        return EINVAL;
    }
    unsafe { b.write(pthread_barrier_t { word: AtomicU32::new(0), round: AtomicU32::new(0), waiting: AtomicU32::new(0), count }) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_barrier_wait(b: *mut pthread_barrier_t) -> c_int {
    let b = unsafe { &*b };
    let _ = lock_word(&b.word, core::ptr::null());
    let round = b.round.load(Ordering::Relaxed);
    if b.waiting.fetch_add(1, Ordering::Relaxed) + 1 == b.count {
        b.waiting.store(0, Ordering::Relaxed);
        b.round.store(round.wrapping_add(1), Ordering::Release);
        unlock_word(&b.word);
        futex_wake(&b.round, usize::MAX);
        return -1; // PTHREAD_BARRIER_SERIAL_THREAD
    }
    unlock_word(&b.word);
    while b.round.load(Ordering::Acquire) == round {
        futex_wait(&b.round, round, usize::MAX);
    }
    0
}

const SEM_MAX: u32 = c_int::MAX as u32;

fn fail(e: c_int) -> c_int {
    set_errno(e);
    -1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_init(s: *mut AtomicU32, shared: c_int, value: c_uint) -> c_int {
    if value > SEM_MAX || shared != 0 {
        return fail(if shared != 0 { crate::ENOSYS } else { EINVAL });
    }
    unsafe { s.write(AtomicU32::new(value)) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_trywait(s: *const AtomicU32) -> c_int {
    match unsafe { &*s }.try_update(Ordering::AcqRel, Ordering::Relaxed, |v| v.checked_sub(1)) {
        Ok(_) => 0,
        Err(_) => fail(EAGAIN),
    }
}

/// `t` NULL waits as long as it takes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_timedwait(s: *const AtomicU32, t: *const timespec) -> c_int {
    let before = errno();
    while unsafe { sem_trywait(s) } != 0 {
        match until(t, 0) {
            Ok(Some(ms)) => futex_wait(unsafe { &*s }, 0, ms),
            Ok(None) => return fail(ETIMEDOUT),
            Err(e) => return fail(e),
        };
    }
    set_errno(before);
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_wait(s: *const AtomicU32) -> c_int {
    unsafe { sem_timedwait(s, core::ptr::null()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_post(s: *const AtomicU32) -> c_int {
    match unsafe { &*s }.try_update(Ordering::AcqRel, Ordering::Relaxed, |v| (v < SEM_MAX).then(|| v + 1)) {
        Ok(_) => {
            futex_wake(s, 1);
            0
        }
        Err(_) => fail(EOVERFLOW),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_getvalue(s: *const AtomicU32, out: *mut c_int) -> c_int {
    unsafe { *out = (*s).load(Ordering::Relaxed) as c_int };
    0
}
