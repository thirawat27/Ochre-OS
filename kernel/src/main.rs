//! Ochre kernel.
#![no_std]
#![no_main]

extern crate alloc;

#[macro_use]
mod log;

mod acpi;
mod acpi_ns;
mod arch;
mod audio;
mod boot;
mod config;
mod console;
mod drivers;
#[cfg(target_arch = "aarch64")]
mod dtb;
mod elf;
mod filelock;
mod fs;
mod futex;
mod hal;
mod input;
mod irq;
mod itimer;
mod kept;
mod local;
mod mm;
mod net;
mod panic;
mod percpu;
mod permission;
mod pipe;
mod poll;
mod power;
mod proc;
mod pty;
mod random;
mod recovery;
mod sandbox;
mod sched;
mod services;
mod shm;
mod signal;
mod smp;
mod splash;
mod sync;
mod syscall;
mod textmode;
mod time;
mod users;
mod wm;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;

static CMDLINE: sync::SpinLock<String> = sync::SpinLock::new(String::new());

/// What the boot loader said.
fn cmdline() -> String {
    CMDLINE.lock().clone()
}

#[unsafe(no_mangle)]
extern "C" fn kmain() -> ! {
    arch::early_init();
    let boot = boot::init();
    arch::post_mm_init(&boot);
    CMDLINE.lock().push_str(boot.cmdline);
    splash::configure(boot.cmdline);
    recovery::configure(boot.cmdline);
    panic::configure(boot.cmdline);
    drivers::usb::net::configure(boot.cmdline);
    wm::configure(boot.cmdline);
    drivers::block::set_boot_files(boot.kernel_file, boot.initrd);
    if let Some(fb) = &boot.fb {
        console::init(fb.virt as *mut u32, fb.width, fb.height, fb.pitch / 4);
        // Quiet boot: the splash image replaces the scrolling log (`verbose` keeps it).
        splash::early(fb, boot.initrd, boot.cmdline);
    }
    time::init(boot.boot_unix);
    config::init();
    klog!("{} ({}) starting, cmdline '{}'", abi::VERSION, arch::NAME, boot.cmdline);
    if let Some(r) = boot.rsdp {
        acpi::init(r);
    }
    arch::init_bsp();
    let (total, free) = mm::frame::stats();
    klog!("memory: {} MiB total, {} MiB free, heap {} MiB", total >> 20, free >> 20, mm::heap::total_bytes() >> 20);
    klog!("security: {}", arch::security_features());
    if let Some(fb) = &boot.fb {
        klog!("display: {}x{} {}bpp (pitch {})", fb.width, fb.height, fb.bpp, fb.pitch);
    }
    kprintln!("Ochre boot OK");

    // Filesystems
    if let Some(data) = boot.initrd {
        fs::mount("/sys", Arc::new(fs::initrd::parse(data)), "initrd");
    } else {
        klog!("warning: no initrd module");
    }
    fs::mount("/tmp", Arc::new(fs::ramfs::RamFs::new()), "ramfs");
    fs::mount("/proc", Arc::new(fs::procfs::ProcFs), "proc");
    fs::mount("/dev", Arc::new(fs::devfs::DevFs), "devfs");

    #[cfg(target_arch = "x86_64")]
    arch::vm::reserve(boot.cmdline);
    drivers::init();
    fs::fat::ensure_home();
    recovery::offer_install(boot.cmdline);
    fs::private::prepare();
    permission::load();
    smp::start(boot.cmdline);

    sched::spawn_kernel("reaper", proc::reaper_main);
    sched::spawn_kernel("flusher", fs::flusher_main);
    sched::spawn_kernel("timers", itimer::main);
    net::start();
    textmode::configure(boot.cmdline);
    match find_display(boot.fb.as_ref()) {
        Some(d) if !textmode::active() => wm::init(d),
        d => textmode::start(d),
    }
    sched::spawn_kernel("init", init_main);
    sched::run_cpu(0)
}

/// The screen, if there is one. A virtio-gpu found by `drivers::init` takes precedence over the
/// framebuffer of the firmware.
fn find_display(fb: Option<&boot::Framebuffer>) -> Option<Box<dyn wm::display::Display>> {
    if let Some(gpu) = drivers::virtio::gpu::take_display() {
        return Some(gpu);
    }
    let fb = fb?;
    if let Some(bga) = drivers::bga::wrap(fb) {
        return Some(Box::new(bga));
    }
    #[cfg(target_arch = "x86_64")]
    if let Some(vmware) = drivers::vmsvga::wrap(fb) {
        return Some(Box::new(vmware));
    }
    Some(Box::new(wm::display::LinearFb {
        base: fb.virt as *mut u32,
        width: fb.width as u32,
        height: fb.height as u32,
        stride: fb.pitch / 4,
        shifts: fb.shifts,
    }))
}

fn init_main() {
    klog!("init: scheduler running on {} CPUs", percpu::online_count());
    acpi_ns::init();
    if let Some(p) = kept::take() {
        recovery::panic_report(&p);
    }
    panic::test();
    #[cfg(target_arch = "x86_64")]
    {
        arch::vm::configure(&cmdline());
        arch::vm::start(&cmdline());
    }
    if fs::stat("/sys/apps/selftest").is_ok()
        // The boot self-test runs as root, so it can also check what a normal user is refused.
        && let Ok(pid) = proc::spawn_ex("/sys/apps/selftest", &[], 0, proc::SpawnOpts { cred: Some(users::Cred::ROOT), ..Default::default() })
    {
        let _ = proc::wait(pid, Some(60_000));
    }
    services::start();
    if textmode::active() {
        textmode::run();
        if textmode::active() {
            return;
        }
    }
    wm::wait_ready();
    // Recovery boot: the Repair & Recovery app instead of the desktop. It
    // is restarted if it crashes; closing it (exit code 0) continues to
    // the desktop.
    if recovery::active() {
        klog!("init: recovery mode, starting Repair & Recovery");
        let args = [alloc::string::String::from("--boot")];
        // Repairing disks needs root; this only runs from the boot menu.
        while let Ok(pid) = proc::spawn_ex("/sys/apps/recovery", &args, 0, proc::SpawnOpts { cred: Some(users::Cred::ROOT), ..Default::default() }) {
            let code = proc::wait(pid, None);
            klog!("init: recovery exited ({:?})", code);
            if code == Ok(0) {
                break;
            }
            sched::sleep_ms(500);
        }
    }
    // Install boot: the installer instead of the desktop (root: it writes
    // whole disks). Closing it continues to the live desktop.
    if recovery::install_mode() {
        klog!("init: install mode, starting the installer");
        let args = [alloc::string::String::from("--boot")];
        while let Ok(pid) = proc::spawn_ex("/sys/apps/installer", &args, 0, proc::SpawnOpts { cred: Some(users::Cred::ROOT), ..Default::default() }) {
            let code = proc::wait(pid, None);
            klog!("init: installer exited ({:?})", code);
            if code == Ok(0) {
                break;
            }
            sched::sleep_ms(500);
        }
    }
    if recovery::wants_setup() {
        klog!("init: first start, asking what the user wants");
        let opts = proc::SpawnOpts { who: Some(permission::Who::at_desktop()), ..Default::default() };
        if let Ok(pid) = proc::spawn_ex("/sys/apps/setup", &[], 0, opts) {
            klog!("init: setup exited ({:?})", proc::wait(pid, None));
        }
        recovery::setup_over();
    }
    // The desktop is restarted if it ever exits or crashes.
    while fs::stat("/sys/apps/desktop").is_ok() {
        let opts = proc::SpawnOpts { who: Some(permission::Who::at_desktop()), ..Default::default() };
        match proc::spawn_ex("/sys/apps/desktop", &[], 0, opts) {
            Ok(pid) => {
                let code = proc::wait(pid, None);
                klog!("init: desktop exited ({:?}), restarting", code);
                sched::sleep_ms(500);
            }
            Err(e) => {
                klog!("init: cannot start desktop: {}", abi::err::name(e));
                break;
            }
        }
    }
}
