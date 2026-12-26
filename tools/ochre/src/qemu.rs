//! Running Ochre in QEMU, and the boot test every suite case is built on.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::image::data_disk_path;
use crate::qmp::{self, Qmp, ScriptEnv};
use crate::{Arch, Opts, build_dir};

// ---- locating QEMU and the UEFI firmware ------------------------------------------

/// Folders a Windows QEMU installer uses (QEMU is usually not on PATH there).
const WINDOWS_QEMU_DIRS: [&str; 2] = [r"C:\Program Files\qemu", r"C:\msys64\ucrt64\bin"];

/// QEMU's own folder: `$OCHRE_QEMU_DIR`, or on Windows the first standard
/// install folder that exists. `None` means "use PATH".
fn qemu_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("OCHRE_QEMU_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    if cfg!(windows) {
        return WINDOWS_QEMU_DIRS.iter().map(PathBuf::from).find(|d| d.join("qemu-system-x86_64.exe").exists());
    }
    None
}

/// The QEMU executable for `name` (e.g. `qemu-system-aarch64`).
pub fn qemu_bin(name: &str) -> PathBuf {
    match qemu_dir() {
        Some(d) => d.join(if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }),
        None => PathBuf::from(name),
    }
}

/// Where firmware images may be: the paths of distributions, and QEMU's
/// own `share` folder (the Windows and Homebrew builds ship edk2 there).
fn firmware_candidates(names: &[&str]) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = names.iter().filter(|n| n.starts_with('/')).map(PathBuf::from).collect();
    let shares: Vec<PathBuf> = qemu_dir().into_iter().flat_map(|d| [d.join("share"), d.join("../share/qemu")]).collect();
    for s in shares {
        for n in names.iter().filter(|n| !n.starts_with('/')) {
            v.push(s.join(n));
        }
    }
    v
}

fn find_first(c: &[PathBuf]) -> PathBuf {
    if let Some(p) = c.iter().find(|p| p.exists()) {
        return p.clone();
    }
    eprintln!("UEFI firmware not found (install ovmf / qemu-efi-aarch64, or QEMU for Windows). Tried: {c:?}");
    std::process::exit(1)
}

/// (code, vars) pflash images for `arch`; the vars image is a private copy
/// in build/ so the guest can write it.
fn firmware(arch: Arch) -> (PathBuf, PathBuf) {
    let b = build_dir();
    match arch {
        Arch::X86_64 => {
            let code = find_first(&firmware_candidates(&[
                "/usr/share/OVMF/OVMF_CODE_4M.fd",
                "/usr/share/OVMF/OVMF_CODE.fd",
                "/usr/share/edk2/ovmf/OVMF_CODE.fd",
                "/usr/share/qemu/edk2-x86_64-code.fd",
                "edk2-x86_64-code.fd",
            ]));
            let vars = crate::image_path("ovmf-vars.fd");
            if !vars.exists() {
                let src = find_first(&firmware_candidates(&[
                    "/usr/share/OVMF/OVMF_VARS_4M.fd",
                    "/usr/share/OVMF/OVMF_VARS.fd",
                    "/usr/share/edk2/ovmf/OVMF_VARS.fd",
                    "/usr/share/qemu/edk2-i386-vars.fd",
                    "edk2-i386-vars.fd",
                ]));
                fs::copy(&src, &vars).unwrap();
            }
            (code, vars)
        }
        Arch::Aarch64 => {
            let code = find_first(&firmware_candidates(&[
                "/usr/share/AAVMF/AAVMF_CODE.fd",
                "/usr/share/qemu-efi-aarch64/QEMU_EFI.fd",
                "/usr/share/edk2/aarch64/QEMU_EFI-pflash.raw",
                "/usr/share/qemu/edk2-aarch64-code.fd",
                "edk2-aarch64-code.fd",
            ]));
            let vars = crate::image_path("aavmf-vars.fd");
            if !vars.exists() {
                let src = find_first(&firmware_candidates(&[
                    "/usr/share/AAVMF/AAVMF_VARS.fd",
                    "/usr/share/edk2/aarch64/vars-template-pflash.raw",
                    "/usr/share/qemu/edk2-arm-vars.fd",
                    "edk2-arm-vars.fd",
                ]));
                let mut d = fs::read(&src).unwrap();
                d.resize(PFLASH_SIZE, 0);
                fs::write(&vars, d).unwrap();
            }
            // pflash images of the virt machine must be exactly 64 MiB.
            let code64 = b.join("aavmf-code.fd");
            if !code64.exists() {
                let mut d = fs::read(&code).unwrap();
                d.resize(PFLASH_SIZE, 0);
                fs::write(&code64, d).unwrap();
            }
            (code64, vars)
        }
    }
}

/// Size of each flash device of QEMU's AArch64 virt machine.
const PFLASH_SIZE: usize = 64 << 20;

// ---- the emulated machine ------------------------------------------------------------

/// Devices and options of the emulated machine beyond [`Opts`]. The CLI fills
/// it from `OCHRE_*` environment variables ([`Machine::from_env`]); the test
/// suite sets it per case.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    /// USB keyboard and tablet on the xHCI controller.
    pub usb_hid: bool,
    /// USB keyboard, tablet and stick behind two nested hubs (the only input devices).
    pub usb_hub: bool,
    /// x86_64: an IOMMU of AMD, and QEMU's device for lessons, which copies memory.
    pub iommu: bool,
    /// `-netdev` options replacing user networking (a raw-frame test peer).
    pub netdev: Option<String>,
    /// Host ports forwarded into the guest by user networking, as QEMU's
    /// `hostfwd` values (`tcp:127.0.0.1:HOST-:GUEST`).
    pub hostfwd: Vec<String>,
    /// Sound card: `hda`, `ac97`, `sb16`, `virtio` or `none` (default: hda on x86_64, virtio on AArch64).
    pub audio_dev: Option<String>,
    /// Record the guest's sound output to this WAV file.
    pub audio_wav: Option<PathBuf>,
    /// QEMU audio backend for interactive runs.
    pub audio_backend: Option<String>,
    /// AArch64: GIC version (default 3), firmware ACPI on/off, CPU model.
    pub gic: Option<String>,
    pub acpi: Option<String>,
    pub cpu: Option<String>,
    /// Accelerator (`kvm`, `whpx`, `hvf`, `tcg`); default: QEMU's choice (TCG).
    pub accel: Option<String>,
    /// A second, extra disk (virtio-blk), e.g. a blank one to install on.
    pub extra_disk: Option<PathBuf>,
    /// Start from this disk instead of the boot medium, without the /home
    /// data disk (an installed system).
    pub boot_from: Option<PathBuf>,
    /// Extra kernel command line words (the suite's `cmdline=`; the boot
    /// image is rebuilt with them for the case).
    pub cmdline: Option<String>,
    /// An entropy device (virtio-rng-pci): `on`, or `slow` (8 bytes per 2 s).
    pub rng: Option<String>,
    /// An SD host controller (sdhci-pci), with the suite's card image in its
    /// slot when that exists. (QEMU refuses read-only SD cards, so a
    /// write-protected card cannot be emulated.)
    pub sdcard: bool,
    /// Another machine like this one, on the same network and on no other: neither has a way out.
    /// It has its own copy of the `/home` data disk.
    pub second: bool,
    /// The outputs of a virtio-gpu with several of them: for each a VNC server on this port of
    /// 127.0.0.1. Only that tells QEMU, without a window, that a monitor is plugged in
    /// ([`qmp::plug_monitor`]). At the start only the first output has one.
    pub monitors: Vec<u16>,
}

impl Machine {
    /// [`Machine::from_env`] with the command line's `--audio` on top.
    pub fn from_opts(o: &Opts) -> Machine {
        let mut m = Machine::from_env();
        if !o.audio.is_empty() {
            m.audio_dev = Some(o.audio.clone());
        }
        m
    }

    pub fn from_env() -> Machine {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Machine {
            usb_hid: var("OCHRE_USB_HID").is_some(),
            usb_hub: var("OCHRE_USB_HUB").is_some_and(|v| v != "0"),
            iommu: false,
            netdev: var("OCHRE_NETDEV"),
            // e.g. `tcp:127.0.0.1:8080-:80`; several separated by `;`.
            hostfwd: var("OCHRE_HOSTFWD").map(|v| v.split(';').map(str::trim).filter(|f| !f.is_empty()).map(String::from).collect()).unwrap_or_default(),
            audio_dev: var("OCHRE_AUDIO_DEV"),
            audio_wav: var("OCHRE_AUDIO_WAV").map(PathBuf::from),
            audio_backend: var("OCHRE_AUDIO"),
            gic: var("OCHRE_GIC"),
            acpi: var("OCHRE_ACPI"),
            cpu: var("OCHRE_CPU"),
            accel: var("OCHRE_ACCEL"),
            extra_disk: None,
            boot_from: None,
            cmdline: None,
            rng: var("OCHRE_RNG"),
            sdcard: var("OCHRE_SDCARD").is_some(),
            second: false,
            monitors: Vec::new(),
        }
    }

    fn audio_backend(&self, headless: bool) -> String {
        if let Some(p) = &self.audio_wav {
            return format!("wav,path={}", p.display());
        }
        if headless {
            return "none".into();
        }
        if let Some(b) = &self.audio_backend {
            return b.clone();
        }
        if cfg!(target_os = "macos") {
            "coreaudio".into()
        } else if cfg!(windows) {
            // Not dsound: QEMU exits at start-up when DirectSound finds no
            // recording device (no microphone). SDL needs none.
            "sdl".into()
        } else {
            "pa".into()
        }
    }
}

/// `--board rpi4`: boot the Raspberry Pi 4 SD-card image (MBR + FAT32, Limine
/// at the firmware's GOP resolution) on a QEMU virt machine made to look like
/// the Pi where it matters to the kernel: Cortex-A72, GICv2 (the RPi4 has a
/// GIC-400), a device tree instead of ACPI, and only a firmware framebuffer
/// (ramfb). The image sits on a virtio-blk disk because QEMU has no UEFI-capable
/// Raspberry Pi machine.
fn rpi4_args(o: &Opts, m: &Machine, headless: bool) -> (PathBuf, Vec<String>) {
    let b = build_dir();
    let (code, vars) = firmware(Arch::Aarch64);
    let acpi = m.acpi.clone().unwrap_or_else(|| "off".into());
    let gic = m.gic.clone().unwrap_or_else(|| "2".into());
    let cpu = m.cpu.clone().unwrap_or_else(|| "cortex-a72".into());
    let mut a: Vec<String> = vec![
        "-machine".into(),
        format!("virt,gic-version={gic},acpi={acpi}"),
        "-cpu".into(),
        cpu,
        "-smp".into(),
        o.smp.to_string(),
        "-m".into(),
        o.mem.clone(),
        "-drive".into(),
        format!("if=pflash,format=raw,unit=0,file={},readonly=on", code.display()),
        "-drive".into(),
        format!("if=pflash,format=raw,unit=1,file={}", vars.display()),
        "-drive".into(),
        format!("file={},format=raw,if=none,id=rpi4sd", b.join("ochre-rpi4.img").display()),
        "-device".into(),
        "virtio-blk-pci,drive=rpi4sd,bootindex=0".into(),
        "-device".into(),
        "ramfb".into(),
        "-rtc".into(),
        "base=utc".into(),
    ];
    if headless {
        a.extend(["-display".into(), "none".into()]);
    }
    a.extend(o.extra.iter().cloned());
    (qemu_bin("qemu-system-aarch64"), a)
}

/// The hardware accelerators to try, in order, for a guest of `arch` on this
/// host (QEMU falls back to the next `-accel` when one cannot start, so the
/// last is always software emulation). `OCHRE_ACCEL` overrides the choice.
pub fn default_accels(arch: Arch) -> Vec<String> {
    let same = (arch == Arch::X86_64 && cfg!(target_arch = "x86_64")) || (arch == Arch::Aarch64 && cfg!(target_arch = "aarch64"));
    if !same {
        return vec![];
    }
    let first = if cfg!(target_os = "linux") {
        // KVM only if this user can open it (QEMU would print an error first).
        std::fs::OpenOptions::new().read(true).write(true).open("/dev/kvm").ok().map(|_| "kvm")
    } else if cfg!(windows) {
        // Not WHPX: QEMU's WHPX cannot run the UEFI firmware (edk2 stops at
        // its first emulated MMIO access, "Failed to emulate MMIO access"),
        // and `-accel tcg` only catches an accelerator that fails to start,
        // not one that fails mid-run. `OCHRE_ACCEL=whpx` still names it.
        None
    } else if cfg!(target_os = "macos") {
        Some("hvf")
    } else {
        None
    };
    first.map(|f| vec![f.to_string(), "tcg".to_string()]).unwrap_or_default()
}

/// What `m` runs with: what it asks for, or the default.
fn accels(arch: Arch, m: &Machine) -> Vec<String> {
    let mut accels: Vec<String> = match m.accel.as_deref() {
        None | Some("auto") => default_accels(arch),
        Some("none") => vec![],
        Some(x) => vec![x.to_string()],
    };
    // With a thread for each processor QEMU (8.2 and 11.1) now and then loses its own state when a
    // machine inside of Ochre stops, and resets the computer (docs/TESTING.md).
    if m.cmdline.as_deref().is_some_and(|c| c.split(' ').any(|w| w.starts_with("vm="))) {
        if accels.is_empty() {
            accels.push("tcg".into());
        }
        accels.iter_mut().filter(|x| *x == "tcg").for_each(|x| x.push_str(",thread=single"));
    }
    accels
}

/// The QEMU command line for `arch`.
pub fn qemu_args(arch: Arch, o: &Opts, m: &Machine, headless: bool) -> (PathBuf, Vec<String>) {
    if o.board == "rpi4" {
        return rpi4_args(o, m, headless);
    }
    let b = build_dir();
    let (code, vars) = firmware(arch);
    let mut a: Vec<String> = Vec::new();
    // The host's accelerator when there is one (KVM, WHPX, HVF; QEMU falls
    // back to TCG if it cannot be used): the system boots under KVM in CI.
    // `OCHRE_ACCEL=tcg` (or `none`) forces software emulation, another name
    // picks that accelerator.
    let accels = accels(arch, m);
    let accelerated = accels.iter().any(|x| !x.starts_with("tcg"));
    let mut push = |s: &str| a.push(s.to_string());
    let bin = match arch {
        Arch::X86_64 => {
            push("-machine");
            push("q35");
            push("-cpu");
            push("max");
            qemu_bin("qemu-system-x86_64")
        }
        Arch::Aarch64 => {
            // GICv2 = the Raspberry Pi 4's GIC-400; acpi=off passes a device tree only.
            let mut machine = format!("virt,gic-version={}", m.gic.as_deref().unwrap_or("3"));
            if let Some(acpi) = &m.acpi {
                machine.push_str(&format!(",acpi={acpi}"));
            }
            push("-machine");
            push(&machine);
            push("-cpu");
            // A named core cannot run under KVM or HVF; `max` is the host's
            // there and a full emulated core under TCG.
            push(m.cpu.as_deref().unwrap_or(if accelerated { "max" } else { "cortex-a76" }));
            qemu_bin("qemu-system-aarch64")
        }
    };
    for accel in &accels {
        push("-accel");
        push(accel);
    }
    push("-smp");
    push(&o.smp.to_string());
    push("-m");
    push(&o.mem);
    push("-drive");
    push(&format!("if=pflash,format=raw,unit=0,file={},readonly=on", code.display()));
    push("-drive");
    push(&format!("if=pflash,format=raw,unit=1,file={}", vars.display()));
    // Boot medium.
    match arch {
        _ if m.boot_from.is_some() => {
            push("-drive");
            push(&format!("file={},format=raw,if=none,id=boot0", m.boot_from.as_ref().unwrap().display()));
            push("-device");
            push("virtio-blk-pci,drive=boot0,bootindex=0");
        }
        Arch::X86_64 => {
            push("-drive");
            push(&format!("file={},media=cdrom,if=none,id=cd0,format=raw", b.join("ochre-x86_64.iso").display()));
            push("-device");
            push("ide-cd,drive=cd0,bus=ide.2,bootindex=0");
        }
        Arch::Aarch64 => {
            push("-drive");
            push(&format!("file={},format=raw,if=none,id=boot0", b.join("ochre-aarch64.img").display()));
            push("-device");
            push("virtio-blk-pci,drive=boot0,bootindex=0");
        }
    }
    if let Some(p) = &m.extra_disk {
        push("-drive");
        push(&format!("file={},format=raw,if=none,id=hd1", p.display()));
        push("-device");
        push("virtio-blk-pci,drive=hd1");
    }
    // The /home data disk on the chosen bus (an installed system has /home
    // on its own disk).
    let disk = if m.boot_from.is_some() { "none" } else { o.disk.as_str() };
    if disk != "none" {
        push("-drive");
        push(&format!("file={},format=raw,if=none,id=hd0", data_disk_path(arch).display()));
    }
    match disk {
        "none" => {}
        "ahci" | "sata" if arch == Arch::Aarch64 => {
            push("-device");
            push("ich9-ahci,id=ahci0");
            push("-device");
            push("ide-hd,drive=hd0,bus=ahci0.0");
        }
        "ahci" | "sata" => {
            push("-device");
            push("ide-hd,drive=hd0,bus=ide.0");
        }
        "nvme" => {
            push("-device");
            push("nvme,drive=hd0,serial=ochre0");
        }
        // The disk is not the first unit, and there is an empty CD drive that is no disk.
        "scsi" => {
            for d in ["virtio-scsi-pci,id=scsi0", "scsi-cd,bus=scsi0.0,scsi-id=0", "scsi-hd,drive=hd0,bus=scsi0.0,scsi-id=3,lun=1"] {
                push("-device");
                push(d);
            }
        }
        // Parallel ATA on a PIIX3 IDE controller (x86_64; the driver uses I/O ports).
        "ide" => {
            push("-device");
            push("piix3-ide,id=pata0");
            push("-device");
            push("ide-hd,drive=hd0,bus=pata0.0");
        }
        _ => {
            push("-device");
            push("virtio-blk-pci,drive=hd0");
        }
    }
    // Display: the paravirtual GPU (virtio-gpu: driver mode setting, hardware
    // cursor, follows the window size) by default, 1600x900 (16:9).
    // `--gpu std` selects standard VGA on x86_64 and the firmware framebuffer
    // (ramfb) on AArch64.
    let gpu = if o.gpu.is_empty() { "virtio" } else { o.gpu.as_str() };
    match (gpu, arch) {
        ("virtio", _) => {
            if arch == Arch::X86_64 {
                push("-vga");
                push("none");
            }
            push("-device");
            if m.monitors.is_empty() {
                push("virtio-gpu-pci,xres=1600,yres=900");
            } else {
                push(&format!("virtio-gpu-pci,xres=1600,yres=900,id=gpu0,max_outputs={}", m.monitors.len()));
            }
            for (head, port) in m.monitors.iter().enumerate() {
                push("-vnc");
                push(&format!("127.0.0.1:{},id=monitor{head},display=gpu0,head={head}", port - qmp::VNC_PORT));
            }
        }
        (_, Arch::X86_64) => {
            push("-vga");
            push("std");
        }
        (_, Arch::Aarch64) => {
            push("-device");
            push("ramfb");
        }
    }
    // Input: PS/2 on x86_64, virtio on AArch64. Behind USB hubs the USB
    // keyboard and tablet are the only ones, so QEMU routes all input to them.
    if arch == Arch::Aarch64 && !m.usb_hub {
        push("-device");
        push("virtio-keyboard-pci");
        push("-device");
        push("virtio-tablet-pci");
    }
    if m.iommu && arch == Arch::X86_64 {
        for d in [amd_iommu(&bin), "edu,dma_mask=0xffffffffffffffff"] {
            push("-device");
            push(d);
        }
    }
    push("-device");
    push("qemu-xhci,id=xhci");
    if m.usb_hub {
        // A hub on root port 1 with the keyboard (1.1) and tablet (1.2), and a
        // second hub on its port 3 for the flash drive (1.3.1).
        for d in [
            "usb-hub,bus=xhci.0,port=1,id=hub1",
            "usb-kbd,bus=xhci.0,port=1.1,id=hubkbd",
            "usb-tablet,bus=xhci.0,port=1.2,id=hubtablet",
            "usb-hub,bus=xhci.0,port=1.3,id=hub2",
        ] {
            push("-device");
            push(d);
        }
    } else if m.usb_hid {
        push("-device");
        push("usb-kbd,bus=xhci.0");
        push("-device");
        push("usb-tablet,bus=xhci.0");
    }
    let usb = usb_stick_path(arch);
    // Two machines cannot have one stick.
    if usb.exists() && !m.second {
        push("-drive");
        push(&format!("file={},format=raw,if=none,id=usb0", usb.display()));
        push("-device");
        push(if m.usb_hub { "usb-storage,drive=usb0,bus=xhci.0,port=1.3.1,id=usbstick" } else { "usb-storage,drive=usb0,bus=xhci.0" });
    }
    // Network: dual-stack user networking (host 10.0.2.2 / fec0::2), or a raw
    // frame exchange with a test peer. Each card has its own network (net0,
    // net1, ...); the USB adapter hangs off the xHCI controller.
    let net = net_args(&o.net, m.netdev.as_deref(), &m.hostfwd, arch).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2)
    });
    a.extend(net);
    let mut push = |s: &str| a.push(s.to_string());
    // Entropy device; `slow` is rate-limited by QEMU (8 bytes every 2 s).
    match m.rng.as_deref() {
        None => {}
        Some("slow") => {
            push("-device");
            push("virtio-rng-pci,max-bytes=8,period=2000");
        }
        Some(_) => {
            push("-device");
            push("virtio-rng-pci");
        }
    }
    // SD card reader; the card (sd-card on the controller's SD bus) only
    // when the image exists, otherwise the slot is empty.
    if m.sdcard {
        push("-device");
        push("sdhci-pci,id=sdhci0");
        let img = sd_card_path(arch);
        if img.exists() {
            push("-drive");
            push(&format!("file={},format=raw,if=none,id=sdimg", img.display()));
            push("-device");
            push("sd-card,drive=sdimg,id=sdcard0");
        }
    }
    // Sound: HD Audio on x86_64, virtio-sound on AArch64.
    push("-audiodev");
    push(&format!("{},id=snd0", m.audio_backend(headless)));
    let default_dev = if arch == Arch::X86_64 { "hda" } else { "virtio" };
    match m.audio_dev.as_deref().unwrap_or(default_dev) {
        "none" => {}
        "virtio" => {
            push("-device");
            push("virtio-sound-pci,audiodev=snd0");
        }
        "ac97" => {
            push("-device");
            push("AC97,audiodev=snd0");
        }
        "sb16" => {
            push("-device");
            push("sb16,audiodev=snd0");
        }
        _ => {
            push("-device");
            push("intel-hda");
            push("-device");
            push("hda-output,audiodev=snd0");
        }
    }
    push("-rtc");
    push("base=utc");
    if headless {
        // No text consoles: QEMU aborts input-send-event with a "device"
        // target when one exists.
        for s in ["-display", "none", "-monitor", "none", "-parallel", "none"] {
            push(s);
        }
    }
    a.extend(o.extra.iter().cloned());
    (bin, a)
}

/// The QEMU network devices for `--net` / the suite's `net=`: `none`, or
/// one or more of `e1000`, `virtio`, `rtl8139`, `igb`, `e1000e` and `usb` (QEMU's `usb-net`:
/// RNDIS and CDC-ECM) joined by `+`, the first one on `net0`. `user` (the
/// default) and `e1000` are the architecture's usual PCI card: an e1000 on
/// x86_64, virtio-net on AArch64.
pub fn nic_devices(net: &str, arch: Arch) -> Result<Vec<&'static str>, String> {
    if net == "none" {
        return Ok(vec![]);
    }
    let mut v = Vec::new();
    for part in net.split('+') {
        v.push(match part {
            "user" | "e1000" if arch == Arch::X86_64 => "e1000",
            "user" | "e1000" | "virtio" => "virtio-net-pci",
            "rtl8139" => "rtl8139",
            "igb" => "igb",
            "e1000e" => "e1000e",
            "usb" => "usb-net",
            _ => return Err(format!("bad network card '{part}' in '{net}' (none, or e1000, virtio, rtl8139, igb, e1000e, usb joined by +)")),
        });
    }
    if v.len() > 4 {
        return Err(format!("too many network cards in '{net}'"));
    }
    Ok(v)
}

/// AMD's IOMMU. Newer versions of QEMU let every device past it unless they are told not to; the
/// older ones do not know that option.
fn amd_iommu(qemu: &Path) -> &'static str {
    let help = Command::new(qemu).args(["-device", "amd-iommu,help"]).stdin(Stdio::null()).output();
    if help.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("dma-remap=")) { "amd-iommu,dma-remap=on" } else { "amd-iommu" }
}

/// `-netdev` / `-device` pairs for the cards of `net` (see [`nic_devices`]);
/// `netdev` replaces the first card's user networking; `hostfwd` forwards
/// host ports to the first card. Without cards QEMU is told `-nic none` (it
/// would otherwise add the machine's default card, an e1000e on q35).
fn net_args(net: &str, netdev: Option<&str>, hostfwd: &[String], arch: Arch) -> Result<Vec<String>, String> {
    let mut a = Vec::new();
    let cards = nic_devices(net, arch)?;
    if cards.is_empty() {
        return Ok(vec!["-nic".to_string(), "none".to_string()]);
    }
    for (i, model) in cards.iter().enumerate() {
        a.push("-netdev".to_string());
        a.push(match netdev {
            Some(nd) if i == 0 => format!("{nd},id=net{i}"),
            _ => {
                let mut u = format!("user,id=net{i},ipv4=on,ipv6=on");
                if i == 0 {
                    for f in hostfwd {
                        u.push_str(",hostfwd=");
                        u.push_str(f);
                    }
                }
                u
            }
        });
        a.push("-device".to_string());
        a.push(if *model == "usb-net" { format!("usb-net,netdev=net{i},bus=xhci.0,id=usbnet{i}") } else { format!("{model},netdev=net{i},id=nic{i}") });
    }
    Ok(a)
}

/// The network cards of two machines are joined by a connection on this port of 127.0.0.1.
fn link_arg(port: u16) -> String {
    format!("socket,listen=127.0.0.1:{port}")
}

/// The second machine: the arguments of the first with files of its own, the other end of the network,
/// and another hardware address.
fn second_args(arch: Arch, first: &[String]) -> Vec<String> {
    let own = |p: PathBuf| (p.display().to_string(), p.with_extension("second").display().to_string());
    let files = [own(data_disk_path(arch)), own(firmware(arch).1)];
    for (from, to) in &files {
        fs::copy(from, to).unwrap_or_else(|e| panic!("{from}: {e}"));
    }
    let change = |a: &String| {
        let a = files.iter().fold(a.replace("socket,listen=", "socket,connect="), |a, (from, to)| a.replace(from, to));
        if a.ends_with(",id=nic0") { format!("{a},mac=52:54:00:12:34:57") } else { a }
    };
    first.iter().map(change).collect()
}

/// The SD card image used with `sdcard` when it exists.
pub fn sd_card_path(arch: Arch) -> PathBuf {
    crate::image_path(&format!("sd-{}.img", arch.name()))
}

/// The suite's extra disk (`disk2=<MiB>`).
pub fn extra_disk_path(arch: Arch) -> PathBuf {
    crate::image_path(&format!("disk2-{}.img", arch.name()))
}

pub fn usb_stick_path(arch: Arch) -> PathBuf {
    crate::image_path(&format!("usb-{}.img", arch.name()))
}

/// `ochre run` / `debug`: QEMU with a window and the serial port on stdio.
pub fn run(arch: Arch, o: &Opts, debug: bool) {
    let (bin, mut args) = qemu_args(arch, o, &Machine::from_opts(o), o.headless);
    args.push("-serial".into());
    args.push("mon:stdio".into());
    if debug {
        args.push("-s".into());
        args.push("-S".into());
        let k = build_dir().join(format!("kernel-{}", arch.name()));
        println!("QEMU is waiting for GDB on localhost:1234. In another terminal run:");
        println!("  gdb {} -ex 'target remote :1234'", k.display());
    }
    println!("{} {}", bin.display(), args.join(" "));
    let st = Command::new(&bin).args(&args).status().unwrap_or_else(|e| {
        eprintln!("cannot start {}: {e} (install QEMU or set OCHRE_QEMU_DIR)", bin.display());
        std::process::exit(1)
    });
    std::process::exit(st.code().unwrap_or(1));
}

// ---- boot tests ----------------------------------------------------------------------

/// What a boot test checks.
#[derive(Clone, Debug, Default)]
pub struct Check {
    /// Serial text that must appear before the script starts (besides the
    /// boot and desktop markers).
    pub markers: Vec<String>,
    /// Serial text that must appear after the script ran.
    pub markers_after: Vec<String>,
    /// Serial text that must never appear.
    pub forbidden: Vec<String>,
    /// How many times the kernel panics, with a restart in between. Any other number is a failure.
    pub panics: usize,
    /// UI script (see [`qmp::run_script`]).
    pub script: Option<String>,
    /// Expect the Repair & Recovery app instead of the desktop.
    pub recovery_boot: bool,
    /// Expect the consoles of the text mode instead of the desktop.
    pub text_mode: bool,
    /// Expect this program instead of the desktop.
    pub starts: Option<String>,
    /// Expect the installer instead of the desktop.
    pub install_boot: bool,
    /// Screenshots during boot: milliseconds after start, `serial text@delay`,
    /// or `key=<qcode>` to press a key.
    pub boot_shots: Vec<String>,
    /// Save every CPU's registers even when the test passes.
    pub hang_dump: bool,
}

impl Check {
    pub fn from_env(text_only: bool) -> Check {
        let list = |k: &str| -> Vec<String> {
            std::env::var(k).map(|s| s.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()).unwrap_or_default()
        };
        Check {
            markers: list("OCHRE_TEST_MARKERS"),
            markers_after: list("OCHRE_TEST_MARKERS_AFTER"),
            forbidden: Vec::new(),
            panics: 0,
            script: std::env::var("OCHRE_TEST_SCRIPT").ok().map(|p| fs::read_to_string(&p).unwrap_or_else(|_| p.replace(';', "\n"))),
            recovery_boot: std::env::var("OCHRE_BOOT_ENTRY").is_ok_and(|e| e == "recovery"),
            text_mode: text_only || std::env::var("OCHRE_BOOT_ENTRY").is_ok_and(|e| e == "text"),
            starts: None,
            install_boot: std::env::var("OCHRE_BOOT_ENTRY").is_ok_and(|e| e == "install"),
            boot_shots: list("OCHRE_BOOT_SHOTS"),
            hang_dump: std::env::var("OCHRE_HANG_DUMP").is_ok(),
        }
    }
}

/// The result of a boot test.
pub struct Outcome {
    pub pass: bool,
    /// Why it failed (empty when it passed).
    pub failures: Vec<String>,
    /// The serial log.
    pub log: String,
    /// QEMU itself stopped answering, which says nothing about the system in it.
    pub frozen: bool,
}

/// What a QEMU that no longer answers is doing, for the hang report: the output of the command in
/// OCHRE_STACKS with the process id after it (CI: a debugger that prints every thread's calls).
fn stacks_of(pid: u32) -> Option<String> {
    let command = std::env::var("OCHRE_STACKS").ok()?;
    let mut words = command.split_whitespace();
    let out = Command::new(words.next()?).args(words).arg(pid.to_string()).stdin(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
}

/// Text on the serial log when the kernel panics.
const PANIC_TEXT: &str = "KERNEL PANIC";
/// After so many in a row the kernel stays halted.
const STOP_AFTER: usize = 3;
/// Marker of a finished kernel boot.
const BOOT_MARKER: &str = "Ochre boot OK";

fn wait_markers(log: &Path, markers: &[String], panics: usize, child: &mut Child, timeout: Duration) -> bool {
    let start = Instant::now();
    loop {
        let s = fs::read_to_string(log).unwrap_or_default();
        if s.matches(PANIC_TEXT).count() > panics {
            return false;
        }
        if markers.iter().all(|m| s.contains(m.as_str())) {
            return true;
        }
        if matches!(child.try_wait(), Ok(Some(_))) || start.elapsed() > timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// What both machines wrote.
fn read_logs(log: &Path, twin: &Option<(Child, PathBuf, u16)>) -> String {
    let read = |p: &Path| fs::read_to_string(p).unwrap_or_default();
    read(log) + &twin.as_ref().map(|t| read(&t.1)).unwrap_or_default()
}

/// Analyse a PPM screenshot: (width, height, distinct colour count).
pub fn analyse_ppm(p: &Path) -> Option<(usize, usize, usize)> {
    let mut d = Vec::new();
    fs::File::open(p).ok()?.read_to_end(&mut d).ok()?;
    // Header: P6 <w> <h> <max>, whitespace separated, then one byte of whitespace.
    let mut fields = Vec::new();
    let mut i = 0;
    while fields.len() < 4 && i < d.len() {
        while i < d.len() && d[i].is_ascii_whitespace() {
            i += 1;
        }
        let s = i;
        while i < d.len() && !d[i].is_ascii_whitespace() {
            i += 1;
        }
        fields.push(String::from_utf8_lossy(&d[s..i]).to_string());
    }
    if fields.first().map(String::as_str) != Some("P6") {
        return None;
    }
    let w: usize = fields.get(1)?.parse().ok()?;
    let h: usize = fields.get(2)?.parse().ok()?;
    let px = d.get(i + 1..)?;
    let mut colors = std::collections::HashSet::new();
    // Every 7th pixel is plenty to tell a drawn screen from a blank one.
    for c in px.as_chunks::<3>().0.iter().step_by(7) {
        colors.insert((c[0], c[1], c[2]));
    }
    Some((w, h, colors.len()))
}

/// Boot headless, wait for the markers, run the script, check the serial log
/// and take a screenshot (`build/screen-<arch>.ppm`).
pub fn boot_test(arch: Arch, o: &Opts, m: &Machine, check: &Check) -> Outcome {
    let b = build_dir();
    let name = arch.name();
    let log = b.join(format!("serial-{name}.log"));
    let shot = b.join(format!("screen-{name}.ppm"));
    let _ = fs::remove_file(&log);
    let _ = fs::remove_file(&shot);
    let port = qmp::free_port();
    let joined = Machine { netdev: Some(link_arg(qmp::free_port())), ..m.clone() };
    let (bin, mut args) = qemu_args(arch, o, if m.second { &joined } else { m }, true);
    let mut second = m.second.then(|| (second_args(arch, &args), b.join(format!("serial-{name}-2.log")), qmp::free_port()));
    args.extend(["-serial".into(), format!("file:{}", log.display()), "-qmp".into(), qmp::qemu_arg(port)]);
    let mut child = match Command::new(&bin).args(&args).stdin(Stdio::null()).spawn() {
        Ok(c) => c,
        Err(e) => {
            return Outcome {
                pass: false,
                failures: vec![format!("cannot start {}: {e} (install QEMU or set OCHRE_QEMU_DIR)", bin.display())],
                log: String::new(),
                frozen: false,
            };
        }
    };
    let mut twin = second.take().map(|(mut args, log, port)| {
        let _ = fs::remove_file(&log);
        args.extend(["-serial".into(), format!("file:{}", log.display()), "-qmp".into(), qmp::qemu_arg(port)]);
        // It connects to the first one, which has to listen by then.
        std::thread::sleep(Duration::from_secs(1));
        (Command::new(&bin).args(&args).stdin(Stdio::null()).spawn().expect("QEMU started once already"), log, port)
    });
    let timeout = Duration::from_secs(o.timeout);
    let mut markers = vec![BOOT_MARKER.to_string()];
    if check.recovery_boot {
        markers.push("recovery: ready".into());
    } else if check.text_mode {
        markers.push("console: ready".into());
    } else if let Some(program) = &check.starts {
        markers.push(format!("{program}: ready"));
    } else if check.install_boot {
        markers.push("installer: ready".into());
    } else if check.panics < STOP_AFTER && crate::stdport::links_to(crate::stdport::SYSTEM).iter().any(|a| a == "desktop") {
        markers.push("desktop: ready".into());
    }
    markers.extend(check.markers.iter().cloned());

    let boot_shots = (!check.boot_shots.is_empty()).then(|| {
        let items = check.boot_shots.clone();
        let log = log.clone();
        std::thread::spawn(move || boot_shots(port, &items, &log))
    });
    let mut booted = wait_markers(&log, &markers, check.panics, &mut child, timeout);
    if let Some((child, log, _)) = &mut twin {
        booted &= wait_markers(log, &markers, check.panics, child, timeout);
    }
    if let Some(h) = boot_shots {
        let _ = h.join();
    }
    let mut failures = Vec::new();
    let mut frozen = false;
    let qmp = Qmp::connect(port);
    if let Some(mut q) = qmp {
        if booted {
            if let Some(script) = &check.script {
                let env = ScriptEnv { log: &log, home: &data_disk_path(arch), shots: &b, monitors: &m.monitors };
                let failed = match &twin {
                    None => qmp::run_script(&mut q, script, &env),
                    Some((_, log, port)) => match Qmp::connect(*port) {
                        Some(mut other) => {
                            let home = data_disk_path(arch).with_extension("second");
                            qmp::run_script_on_two([&mut q, &mut other], script, [&env, &ScriptEnv { log, home: &home, shots: &b, monitors: &[] }])
                        }
                        None => vec!["the second machine does not answer".into()],
                    },
                };
                failures.extend(failed.into_iter().map(|f| format!("script step failed: {f}")));
                // Give jobs started by the script time to report.
                let after_deadline = Instant::now() + timeout;
                while Instant::now() < after_deadline && !q.is_frozen() {
                    let t = read_logs(&log, &twin);
                    if check.markers_after.iter().all(|m| t.contains(m.as_str())) || t.matches(PANIC_TEXT).count() > check.panics {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            std::thread::sleep(Duration::from_millis(1500));
        }
        let after_ok = {
            let t = read_logs(&log, &twin);
            check.markers_after.iter().all(|m| t.contains(m.as_str()))
        };
        // A failed boot: record every CPU's registers twice, a second apart
        // (are they spinning in one place?), for tracking down hangs.
        if !booted || !after_ok || check.hang_dump {
            let mut dump = String::new();
            for round in 0..2 {
                dump.push_str(&format!("---- round {round}\n{}\n", q.registers()));
                std::thread::sleep(Duration::from_secs(1));
            }
            // It may have stopped before the first command.
            while dump.trim().lines().all(|l| l.is_empty() || l.starts_with("----")) && !q.is_frozen() {
                dump.push_str(&q.registers());
            }
            frozen = q.is_frozen();
            if frozen {
                println!("[{name}] QEMU itself does not answer any more");
                let stacks = stacks_of(child.id()).unwrap_or_default();
                for l in stacks.lines().filter(|l| l.starts_with('#') || l.starts_with("Thread")) {
                    println!("    {}", l.chars().take(160).collect::<String>());
                }
                dump.push_str(&stacks);
            }
            let p = b.join(format!("hang-{name}.txt"));
            let _ = fs::write(&p, dump);
            println!("[{name}] CPU registers saved to {}", p.display());
        }
        q.screendump(&shot);
        std::thread::sleep(Duration::from_millis(500));
        q.quit();
    } else {
        failures.push("could not connect to QEMU's QMP server".into());
    }
    // QEMU exits on `quit`; make sure it never outlives the test.
    let quit_deadline = Instant::now() + Duration::from_secs(10);
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < quit_deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();

    let mut text = fs::read_to_string(&log).unwrap_or_default();
    if let Some((mut child, log, port)) = twin {
        if let Some(mut q) = Qmp::connect(port) {
            q.screendump(&b.join(format!("screen-{name}-2.ppm")));
            std::thread::sleep(Duration::from_millis(500));
            q.quit();
            std::thread::sleep(Duration::from_secs(2));
        }
        let _ = child.kill();
        let _ = child.wait();
        text += &format!("\n---- the second machine ----\n{}", fs::read_to_string(&log).unwrap_or_default());
        for p in [data_disk_path(arch), firmware(arch).1] {
            let _ = fs::remove_file(p.with_extension("second"));
        }
    }
    let panics = text.matches(PANIC_TEXT).count();
    if panics > check.panics {
        failures.push("kernel panic".into());
    } else if panics < check.panics {
        failures.push(format!("{panics} kernel panics instead of {}", check.panics));
    }
    for m in &markers {
        let found = text.contains(m.as_str());
        println!("[{name}] {} '{m}'", if found { "found  " } else { "MISSING" });
        if !found {
            failures.push(format!("missing '{m}'"));
        }
    }
    for m in &check.markers_after {
        let found = text.contains(m.as_str());
        println!("[{name}] {} '{m}' (after script)", if found { "found  " } else { "MISSING" });
        if !found {
            failures.push(format!("missing '{m}' after the script"));
        }
    }
    for m in &check.forbidden {
        if text.contains(m.as_str()) {
            println!("[{name}] UNEXPECTED '{m}'");
            failures.push(format!("unexpected '{m}'"));
        }
    }
    match analyse_ppm(&shot) {
        Some((w, h, colors)) => {
            println!("[{name}] screenshot {w}x{h}, {colors} colours -> {}", shot.display());
            if colors < 2 {
                failures.push("screen is blank".into());
            }
        }
        None => println!("[{name}] no screenshot"),
    }
    let pass = failures.is_empty();
    if !pass {
        println!("---- serial log ({}) ----", log.display());
        let lines: Vec<&str> = text.lines().collect();
        for l in &lines[lines.len().saturating_sub(60)..] {
            println!("{l}");
        }
    }
    Outcome { pass, failures, log: text, frozen }
}

/// Screenshots (and key presses) during boot, see [`Check::boot_shots`].
fn boot_shots(port: u16, items: &[String], log: &Path) {
    let t0 = Instant::now();
    let Some(mut q) = Qmp::connect(port) else { return };
    for (i, item) in items.iter().enumerate() {
        if let Some(k) = item.strip_prefix("key=") {
            q.send_key(&[k]);
            continue;
        }
        if let Some((text, delay)) = item.rsplit_once('@') {
            qmp::wait_for_text(log, text, Duration::from_secs(120));
            std::thread::sleep(Duration::from_millis(delay.parse().unwrap_or(0)));
        } else if let Ok(t) = item.parse::<u64>()
            && let Some(wait) = Duration::from_millis(t).checked_sub(t0.elapsed())
        {
            std::thread::sleep(wait);
        }
        q.screendump(&build_dir().join(format!("boot-{i}.ppm")));
    }
}

/// `ochre test`: one boot test configured from the environment.
pub fn smoke_test(arch: Arch, o: &Opts) -> bool {
    let out = boot_test(arch, o, &Machine::from_opts(o), &Check::from_env(o.text));
    println!("[{}] smoke test {}", arch.name(), if out.pass { "PASSED" } else { "FAILED" });
    for f in &out.failures {
        println!("[{}]   {f}", arch.name());
    }
    out.pass
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_ppm(name: &str, w: usize, h: usize, f: impl Fn(usize) -> [u8; 3]) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ochre-test-{}-{name}.ppm", std::process::id()));
        let mut d = format!("P6\n{w} {h}\n255\n").into_bytes();
        for i in 0..w * h {
            d.extend_from_slice(&f(i));
        }
        fs::write(&p, d).unwrap();
        p
    }

    #[test]
    fn ppm_blank_and_drawn() {
        let blank = write_ppm("blank", 64, 48, |_| [0, 0, 0]);
        assert_eq!(analyse_ppm(&blank), Some((64, 48, 1)));
        let drawn = write_ppm("drawn", 64, 48, |i| [(i % 256) as u8, (i / 7 % 256) as u8, 9]);
        let (w, h, c) = analyse_ppm(&drawn).unwrap();
        assert_eq!((w, h), (64, 48));
        assert!(c > 10);
        let _ = fs::remove_file(blank);
        let _ = fs::remove_file(drawn);
    }

    #[test]
    fn ppm_rejects_garbage() {
        let p = std::env::temp_dir().join(format!("ochre-test-{}-bad.ppm", std::process::id()));
        fs::write(&p, b"P5\n1 1\n255\n\0").unwrap();
        assert_eq!(analyse_ppm(&p), None);
        fs::write(&p, b"P6\n").unwrap();
        assert_eq!(analyse_ppm(&p), None);
        let _ = fs::remove_file(p);
        assert_eq!(analyse_ppm(Path::new("/definitely/not/here.ppm")), None);
    }

    #[test]
    fn machine_defaults() {
        let o = Opts::default();
        let m = Machine::default();
        assert_eq!(m.audio_backend(true), "none");
        let with_wav = Machine { audio_wav: Some(PathBuf::from("out.wav")), ..Machine::default() };
        assert_eq!(with_wav.audio_backend(true), "wav,path=out.wav");
        assert_eq!(o.smp, 4);
    }

    #[test]
    fn one_thread_with_a_machine_inside() {
        let of = |accel: &str, cmdline: Option<&str>| {
            accels(Arch::X86_64, &Machine { accel: Some(accel.into()), cmdline: cmdline.map(Into::into), ..Machine::default() })
        };
        assert_eq!(of("tcg", Some("verbose vm=linux")), ["tcg,thread=single"]);
        assert_eq!(of("none", Some("vm=check")), ["tcg,thread=single"]);
        assert_eq!(of("kvm", Some("vm=check")), ["kvm"]);
        assert_eq!(of("tcg", Some("verbose")), ["tcg"]);
        assert_eq!(of("none", None), Vec::<String>::new());
    }

    #[test]
    fn two_machines_on_one_network() {
        let j = net_args("user", Some(&link_arg(7)), &[], Arch::X86_64).unwrap().join(" ");
        assert_eq!(j, "-netdev socket,listen=127.0.0.1:7,id=net0 -device e1000,netdev=net0,id=nic0");
    }

    #[test]
    fn network_cards() {
        assert_eq!(nic_devices("user", Arch::X86_64).unwrap(), ["e1000"]);
        assert_eq!(nic_devices("user", Arch::Aarch64).unwrap(), ["virtio-net-pci"]);
        assert_eq!(nic_devices("none", Arch::X86_64).unwrap(), Vec::<&str>::new());
        assert_eq!(nic_devices("usb", Arch::Aarch64).unwrap(), ["usb-net"]);
        assert_eq!(nic_devices("e1000+usb", Arch::X86_64).unwrap(), ["e1000", "usb-net"]);
        assert_eq!(nic_devices("rtl8139+usb", Arch::Aarch64).unwrap(), ["rtl8139", "usb-net"]);
        assert_eq!(nic_devices("igb", Arch::X86_64).unwrap(), ["igb"]);
        for bad in ["", "usb+", "+usb", "wifi", "usb+none", "none+usb", "USB", "e1000+e1000+e1000+e1000+usb"] {
            assert!(nic_devices(bad, Arch::X86_64).is_err(), "{bad}");
        }
    }

    #[test]
    fn network_card_arguments() {
        let j = net_args("e1000+usb", None, &[], Arch::X86_64).unwrap().join(" ");
        assert_eq!(
            j,
            "-netdev user,id=net0,ipv4=on,ipv6=on -device e1000,netdev=net0,id=nic0 -netdev user,id=net1,ipv4=on,ipv6=on -device usb-net,netdev=net1,bus=xhci.0,id=usbnet1"
        );
        let j = net_args("usb", Some("socket,udp=127.0.0.1:9"), &[], Arch::Aarch64).unwrap().join(" ");
        assert_eq!(j, "-netdev socket,udp=127.0.0.1:9,id=net0 -device usb-net,netdev=net0,bus=xhci.0,id=usbnet0");
        assert_eq!(net_args("none", None, &[], Arch::X86_64).unwrap(), ["-nic", "none"]);
        let f = net_args("e1000+usb", None, &["tcp:127.0.0.1:5000-:80".to_string()], Arch::X86_64).unwrap().join(" ");
        assert!(f.contains("id=net0,ipv4=on,ipv6=on,hostfwd=tcp:127.0.0.1:5000-:80") && !f.contains("net1,ipv4=on,ipv6=on,hostfwd"), "{f}");
        assert!(net_args("usb+wifi", None, &[], Arch::X86_64).is_err());
    }
}
