//! Building the kernel, applications, initrd and disk images.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use pkg::image::{DESKTOP_LIST, SHELL, Tar};

use crate::stdport::SYSTEM;
use crate::{Arch, Opts, build_dir, root, run_cmd, target_dir, userland};

pub fn profile(release: bool) -> &'static str {
    if release { "release" } else { "debug" }
}

pub fn build_kernel(arch: Arch, release: bool) -> PathBuf {
    let mut c = Command::new("cargo");
    c.current_dir(root()).args(["build", "-p", "kernel", "--target", arch.kernel_target()]);
    if release {
        c.arg("--release");
    } else {
        c.args(["--features", "kernel/debug-checks"]);
    }
    run_cmd(&mut c);
    kernel_elf(arch, release)
}

/// Where the kernel is built, with its debug information.
pub fn kernel_elf(arch: Arch, release: bool) -> PathBuf {
    target_dir().join(arch.kernel_target()).join(profile(release)).join("kernel")
}

/// RUSTFLAGS for everything built for the application target (the same for
/// every build, so Cargo's cache is shared).
pub fn user_rustflags(arch: Arch) -> String {
    let ld = root().join(format!("libs/system/rt/link-{}.ld", arch.name()));
    let mut flags = format!("-C link-arg=-T{} -C relocation-model=static -C force-frame-pointers=yes", ld.display());
    match arch {
        Arch::X86_64 => {
            flags.push_str(" -C target-feature=+crt-static -C linker=rust-lld -C linker-flavor=ld.lld -C link-arg=-nostdlib -C link-self-contained=no")
        }
        Arch::Aarch64 => flags.push_str(" -C target-feature=+neon"),
    }
    flags
}

pub fn build_apps(arch: Arch, release: bool) -> Vec<(String, PathBuf)> {
    let out = build_crates(arch, release, &userland::BARE);
    userland::BARE.iter().flat_map(|n| bin_names(&userland::folder(n).unwrap_or_default(), n)).map(|b| (b.clone(), out.join(&b))).collect()
}

/// Build one program of a crate of [`userland::BARE`].
pub fn build_app(arch: Arch, release: bool, krate: &str, program: &str) -> PathBuf {
    build_crates(arch, release, &[krate]).join(program)
}

/// Build crates of [`userland::BARE`]; returns the folder with the programs.
fn build_crates(arch: Arch, release: bool, names: &[&str]) -> PathBuf {
    let r = root();
    let target = arch.user_target();
    let mut c = Command::new("cargo");
    c.current_dir(&r).arg("build").arg("--target").arg(target);
    if release {
        c.arg("--release");
    }
    for n in names {
        c.arg("-p").arg(n);
    }
    // The C library (libc.a) for the C programs.
    c.arg("-p").arg("clib");
    c.env("RUSTFLAGS", user_rustflags(arch));
    run_cmd(&mut c);
    target_dir().join(target).join(profile(release))
}

/// Programs a crate in `apps/` builds: its `[[bin]]` targets, or one named
/// after the crate. (One crate can hold several small command-line tools.)
pub fn bin_names(dir: &Path, krate: &str) -> Vec<String> {
    let toml = fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default();
    let mut bins = Vec::new();
    let mut in_bin = false;
    for line in toml.lines().map(str::trim) {
        if line.starts_with('[') {
            in_bin = line == "[[bin]]";
        } else if in_bin && let Some(v) = line.strip_prefix("name").map(str::trim).and_then(|v| v.strip_prefix('=')).map(|v| v.trim().trim_matches('"')) {
            bins.push(v.to_string());
        }
    }
    if bins.is_empty() {
        bins.push(krate.to_string());
    }
    bins
}

/// The compiler of BASIC in the system. It is a BASIC program itself.
pub const BASIC_COMPILER: &str = "basic/qbnex.qir.gz";

pub fn basic_compiler() -> Vec<u8> {
    archive::gzip(&fs::read(root().join("userland/vendor/qbnex/bootstrap/qbnex.qir")).unwrap())
}

/// What it needs, and the modules of the language: where they are, and where they are in the system.
pub fn basic_folders() -> [(PathBuf, &'static str); 3] {
    let qbnex = root().join("userland/vendor/qbnex/compiler");
    [(qbnex.join("support"), "basic/support"), (qbnex.join("stdlib"), "basic/stdlib"), (root().join("userland/shell/qb/stdlib/ochre"), "basic/stdlib/ochre")]
}

fn add_tree(tar: &mut Tar, src: &Path, prefix: &str) {
    let mut entries: Vec<_> = fs::read_dir(src).map(|r| r.flatten().collect()).unwrap_or_default();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        // `assets/source` is what the pictures are made from.
        if name.starts_with('.') || (prefix.is_empty() && name == "source") {
            continue;
        }
        let path = format!("{}/{}", prefix, name);
        if e.path().is_dir() {
            tar.add_dir(&path);
            add_tree(tar, &e.path(), &path);
        } else {
            tar.add_file(&path, &fs::read(e.path()).unwrap());
        }
    }
}

/// The toolchain's llvm-objcopy (rustup component `llvm-tools`, pinned in
/// rust-toolchain.toml), found through `rustc --print sysroot`.
fn llvm_objcopy() -> Option<PathBuf> {
    let out = Command::new("rustc").args(["--print", "sysroot"]).current_dir(root()).output().ok()?;
    let sysroot = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
    let exe = if cfg!(windows) { "llvm-objcopy.exe" } else { "llvm-objcopy" };
    fs::read_dir(sysroot.join("lib/rustlib")).ok()?.flatten().map(|e| e.path().join("bin").join(exe)).find(|p| p.is_file())
}

/// Strip debug info and symbols from a program (~10x smaller without them); None if
/// no objcopy works.
pub fn strip(path: &Path) -> Option<Vec<u8>> {
    let out = path.with_extension("stripped");
    let tools: Vec<PathBuf> = llvm_objcopy().into_iter().chain(["llvm-objcopy", "objcopy"].map(PathBuf::from)).collect();
    tools.iter().find_map(|tool| {
        let ok = Command::new(tool).arg("--strip-all").arg(path).arg(&out).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
        if ok { fs::read(&out).ok() } else { None }
    })
}

/// The kernel without what only a debugger reads, which is most of the file: the boot loader leaves
/// all of it in memory for the installer. `ochre trace` and gdb use the one that was built.
pub fn kernel_for_image(built: &Path) -> PathBuf {
    if strip(built).is_some() { built.with_extension("stripped") } else { built.into() }
}

pub fn build_initrd(arch: Arch, apps: &[(String, PathBuf)]) -> PathBuf {
    let mut tar = Tar::new();
    tar.add_dir("apps");
    let mut store = Vec::new();
    for (name, path) in apps {
        let data = strip(path).unwrap_or_else(|| fs::read(path).unwrap_or_else(|e| panic!("missing app binary {}: {e}", path.display())));
        if crate::repo::store_meta(name).is_some() {
            // Offered by the App Store instead of being part of the system.
            store.push((name.clone(), path.clone(), data));
        } else {
            let is_linked = [SYSTEM, SHELL].contains(&name.as_str());
            let part = if is_linked { name.clone() } else { format!("apps/{name}") };
            tar.add_file(&part, &data);
            if is_linked {
                for linked in crate::stdport::links_to(name) {
                    tar.add_link(&format!("apps/{linked}"), name);
                }
            }
        }
    }
    // The built-in package repository and the key that signs it.
    let seed = crate::repo::signing_seed();
    let repo_dir = crate::repo::builtin_repo_dir(arch);
    crate::repo::write_repo(&repo_dir, "Ochre (built in)", &crate::repo::store_packages(arch, &store), &seed);
    tar.add_dir("pkg");
    tar.add_dir("pkg/repo");
    add_tree(&mut tar, &repo_dir, "pkg/repo");
    tar.add_dir("pkg/keys");
    tar.add_file("pkg/keys/ochre-build.pub", pkg::key_text(&pkg::public_key(&seed)).as_bytes());
    // Who may sign a new version of the system: those of `assets/update`, and here also this computer.
    let key = crate::release::development_key(&seed).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    // Static assets (fonts, icons, sounds, dictionaries, translations).
    add_tree(&mut tar, &root().join("assets"), "");
    tar.add_file(BASIC_COMPILER, &basic_compiler());
    add_driver_machine(&mut tar, arch);
    for (from, to) in basic_folders() {
        tar.add_dir(to);
        add_tree(&mut tar, &from, to);
    }
    if let Some(key) = key {
        if !root().join("assets/update").is_dir() {
            tar.add_dir("update");
        }
        tar.add_file("update/development.pub", key.as_bytes());
    }
    // What the installer copies to an installed disk's boot partition (the
    // kernel and this image come from what the boot loader loaded; menu.png
    // is under assets/boot).
    let loader = match arch {
        Arch::X86_64 => "BOOTX64.EFI",
        Arch::Aarch64 => "BOOTAA64.EFI",
    };
    tar.add_file(&format!("boot/{loader}"), &fs::read(limine_dir().join(loader)).unwrap());
    tar.add_file("boot/limine.conf", installed_menu(arch).as_bytes());
    tar.add_file("version.txt", format!("{} ({})\n", abi::VERSION, arch.name()).as_bytes());
    tar.add_file("licences.txt", crate::licences::text().as_bytes());
    let folders = DESKTOP_FOLDERS.map(|f| f.to_string());
    let list: Vec<String> =
        folders.into_iter().chain(tar.names().map(|n| n.trim_start_matches('/')).filter(|n| only_for_desktop(n)).map(String::from)).collect();
    tar.add_file(DESKTOP_LIST, format!("{}\n", list.join("\n")).as_bytes());
    // Integrity manifest of everything above (checked by the Repair & Recovery app).
    let manifest = tar.manifest(&format!("{} ({})", abi::VERSION, arch.name()));
    tar.add_file("manifest.txt", manifest.as_bytes());
    let out = build_dir().join(format!("initrd-{}.tar", arch.name()));
    let whole = tar.finish();
    fs::write(&out, &whole).unwrap();
    let text = pkg::image::text_only(&whole).unwrap_or_else(|e| panic!("the text-only system: {e}"));
    fs::write(text_initrd(arch), &text).unwrap();
    println!("system image: {} MiB, text only: {} MiB", whole.len() >> 20, text.len() >> 20);
    // Lets the command `desktop` of an installed system take this image from the medium. It compares
    // the kernel that runs, which is the one of the medium.
    let kernel = fs::read(kernel_for_image(&build_dir().join(format!("kernel-{}", arch.name())))).unwrap();
    let desktop = pkg::desktop::Desktop {
        version: format!("{} ({})", abi::VERSION, arch.name()),
        kernel: sha256::digest(&kernel),
        size: whole.len() as u64,
        sha256: sha256::digest(&whole),
    };
    write_desktop(&desktop_dir(arch), &desktop, &seed);
    out
}

/// What the machine with the drivers of Linux starts from.
fn add_driver_machine(tar: &mut Tar, arch: Arch) {
    let from = build_dir().join("guest");
    if !has_driver_machine(arch) {
        return;
    }
    tar.add_dir("drivers");
    for name in ["linux", "linux.files", "linux.licence"] {
        tar.add_file(&format!("drivers/{name}"), &fs::read(from.join(name)).unwrap());
    }
}

/// Folders of the image that only the desktop needs. The font is for Chinese, Japanese and Korean,
/// and larger than the whole text-only system.
const DESKTOP_FOLDERS: [&str; 4] = ["dict", "help", "sounds", "wallpapers"];

fn only_for_desktop(path: &str) -> bool {
    let folder = path.split('/').next().unwrap_or_default();
    match path {
        SYSTEM | "fonts/NotoSansCJK-Regular.otf" => true,
        // `info` shows it.
        "icons/logo-128.png" => false,
        _ => folder == "icons" || DESKTOP_FOLDERS.contains(&folder),
    }
}

pub fn text_initrd(arch: Arch) -> PathBuf {
    build_dir().join(format!("initrd-text-{}.tar", arch.name()))
}

/// Where the signed description of the image is.
fn desktop_dir(arch: Arch) -> PathBuf {
    build_dir().join(format!("desktop-{}", arch.name()))
}

/// The files that `desktop install` takes: their names on the medium, and where they are here.
pub fn desktop_files(arch: Arch) -> [(&'static str, PathBuf); 3] {
    use pkg::desktop::{IMAGE, SIGNATURE, TEXT};
    let signed = desktop_dir(arch);
    [(IMAGE, build_dir().join(format!("initrd-{}.tar", arch.name()))), (TEXT, signed.join(TEXT)), (SIGNATURE, signed.join(SIGNATURE))]
}

pub fn write_desktop(dir: &Path, desktop: &pkg::desktop::Desktop, seed: &[u8; 32]) {
    fs::create_dir_all(dir).unwrap();
    let text = desktop.to_text();
    fs::write(dir.join(pkg::desktop::TEXT), &text).unwrap();
    fs::write(dir.join(pkg::desktop::SIGNATURE), pkg::sign_index(seed, text.as_bytes())).unwrap();
}

// Quiet boot: no bootloader output; pressing a key within 2 s shows the
// menu (verbose / safe mode / recovery / text) over the splash image. The recovery
// entry passes `recovery`: init then starts the Repair & Recovery app
// instead of the desktop.
const LIMINE_CONF: &str = "timeout: 2
quiet: yes
wallpaper: boot():/boot/limine/menu.png
wallpaper_style: stretched
interface_branding: Ochre OS
interface_branding_colour: 3

/Ochre OS
    protocol: limine
    path: boot():/boot/kernel
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd
    resolution: 1600x900x32

/Ochre OS (verbose boot: show the kernel log)
    protocol: limine
    path: boot():/boot/kernel
    cmdline: verbose
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd
    resolution: 1600x900x32

/Ochre OS (safe mode: 1 CPU)
    protocol: limine
    path: boot():/boot/kernel
    cmdline: nosmp
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd
    resolution: 1600x900x32

/Ochre OS (recovery: repair disks and system files)
    protocol: limine
    path: boot():/boot/kernel
    cmdline: recovery
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd
    resolution: 1600x900x32

/Ochre OS (text mode: a terminal, no desktop)
    protocol: limine
    path: boot():/boot/kernel
    cmdline: mode=text
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd
    resolution: 1600x900x32
";

/// Added to the menu of the boot medium (not of an installed disk): init
/// starts the installer instead of the desktop. The first entry of the medium does so too where no
/// disk has a `/home`, for which it gets [`MEDIUM`].
const INSTALL_ENTRY: &str = "
/Install Ochre OS on a disk
    protocol: limine
    path: boot():/boot/kernel
    cmdline: install
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd
    resolution: 1600x900x32

/Try Ochre OS without installing it
    protocol: limine
    path: boot():/boot/kernel
    cmdline: try
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd
    resolution: 1600x900x32
";

/// Added to both menus if the system has the machine that this is about ([`has_driver_machine`]).
/// Only who chooses it gets that machine: `vm=linux` starts it.
const DRIVERS_ENTRY: &str = "
/Ochre OS (more network and sound cards: drivers of Linux in a virtual machine, AMD only)
    protocol: limine
    path: boot():/boot/kernel
    cmdline: vm=linux
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd
    resolution: 1600x900x32
";

/// The menu of an installed disk.
fn installed_menu(arch: Arch) -> String {
    LIMINE_CONF.to_string() + if has_driver_machine(arch) { DRIVERS_ENTRY } else { "" }
}

/// Whether `guest/build.sh` has built what the machine with the drivers of Linux starts from.
fn has_driver_machine(arch: Arch) -> bool {
    arch == Arch::X86_64 && build_dir().join("guest/linux.files").is_file()
}

/// The kernel of the first entry of the medium.
const MEDIUM: &str = "    path: boot():/boot/kernel\n    cmdline: medium\n";

/// Menu entries of the boot medium by name, in order (Limine numbers them from 1).
const BOOT_ENTRIES: [&str; 8] = ["normal", "verbose", "safe", "recovery", "text", "install", "try", "drivers"];

/// The default boot entry asked for with `OCHRE_BOOT_ENTRY=<name>` (one of
/// [`BOOT_ENTRIES`]), e.g. to test the recovery boot headlessly.
pub fn boot_entry_from_env() -> Option<String> {
    std::env::var("OCHRE_BOOT_ENTRY").ok().filter(|e| !e.is_empty())
}

/// The Limine configuration for the boot image, with `entry` (one of
/// [`BOOT_ENTRIES`]) as the default entry. The text-only medium has no installer with windows.
fn limine_conf(entry: Option<&str>, args: Option<&str>, text_only: bool, drivers: bool) -> String {
    let medium = LIMINE_CONF.replacen("    path: boot():/boot/kernel\n", MEDIUM, 1) + INSTALL_ENTRY;
    let menu = if text_only { LIMINE_CONF } else { &medium }.to_string() + if drivers { DRIVERS_ENTRY } else { "" };
    let mut conf = with_cmdline(&menu, args);
    let Some(want) = entry.filter(|e| *e != "normal") else { return conf };
    match BOOT_ENTRIES.iter().position(|e| *e == want) {
        Some(i) => {
            conf.insert_str(0, &format!("default_entry: {}\n", i + 1));
            println!("boot entry: {want} (default_entry {})", i + 1);
        }
        None => {
            eprintln!("boot entry '{want}' is not one of {}", BOOT_ENTRIES.join(", "));
            std::process::exit(2);
        }
    }
    conf
}

/// Add `args` to the kernel command line of every entry of a Limine
/// configuration (appended to an entry's `cmdline:`, or a new one after its
/// `path:`).
fn with_cmdline(conf: &str, args: Option<&str>) -> String {
    let Some(args) = args else { return conf.to_string() };
    let mut out = String::new();
    for entry in conf.split_inclusive("\n/") {
        if !entry.contains("    path: ") || entry.contains("    cmdline: ") {
            out.push_str(&entry.replace("    cmdline: ", &format!("    cmdline: {args} ")));
        } else {
            out.push_str(&entry.replacen("    path: boot():/boot/kernel\n", &format!("    path: boot():/boot/kernel\n    cmdline: {args}\n"), 1));
        }
    }
    out
}

fn limine_dir() -> PathBuf {
    root().join("tools/limine")
}

/// Limine's host utility (`bios-install`), compiled once with the host's C
/// compiler (in WSL on Windows, like the other image tools). Returns the
/// path as the host tools see it.
fn limine_tool() -> String {
    let out = build_dir().join("limine-tool");
    if !out.exists() {
        let mut c = hostcmd::command("cc");
        c.args(["-O2", "-std=c99", "-o"]).arg(hostcmd::path(&out)).arg(hostcmd::path(&limine_dir().join("limine.c")));
        run_cmd(&mut c);
    }
    hostcmd::path(&out)
}

/// The file that [`make_boot_image`] writes.
pub fn boot_image(arch: Arch) -> PathBuf {
    build_dir().join(match arch {
        Arch::X86_64 => "ochre-x86_64.iso",
        Arch::Aarch64 => "ochre-aarch64.img",
    })
}

pub fn make_boot_image(arch: Arch, entry: Option<String>) -> PathBuf {
    make_boot_image_with(arch, entry, None, false)
}

/// [`make_boot_image`] with extra kernel command line words in every entry, or with the system that
/// has no desktop. It is written to the same file.
pub fn make_boot_image_with(arch: Arch, entry: Option<String>, args: Option<&str>, text_only: bool) -> PathBuf {
    let entry = entry.as_deref();
    let b = build_dir();
    let kernel = kernel_for_image(&b.join(format!("kernel-{}", arch.name())));
    let initrd = if text_only { text_initrd(arch) } else { b.join(format!("initrd-{}.tar", arch.name())) };
    let signed = if text_only { vec![] } else { vec![pkg::desktop::TEXT, pkg::desktop::SIGNATURE] };
    match arch {
        Arch::X86_64 => {
            let iso_root = b.join("iso-x86_64");
            let _ = fs::remove_dir_all(&iso_root);
            fs::create_dir_all(iso_root.join("boot/limine")).unwrap();
            fs::create_dir_all(iso_root.join("EFI/BOOT")).unwrap();
            fs::copy(&kernel, iso_root.join("boot/kernel")).unwrap();
            fs::copy(&initrd, iso_root.join("boot/initrd.tar")).unwrap();
            for f in signed {
                fs::copy(desktop_dir(arch).join(f), iso_root.join("boot").join(f)).unwrap();
            }
            fs::write(iso_root.join("boot/limine/limine.conf"), limine_conf(entry, args, text_only, has_driver_machine(arch))).unwrap();
            fs::copy(root().join("assets/boot/menu.png"), iso_root.join("boot/limine/menu.png")).unwrap();
            for f in ["limine-bios.sys", "limine-bios-cd.bin", "limine-uefi-cd.bin"] {
                fs::copy(limine_dir().join(f), iso_root.join("boot/limine").join(f)).unwrap();
            }
            fs::copy(limine_dir().join("BOOTX64.EFI"), iso_root.join("EFI/BOOT/BOOTX64.EFI")).unwrap();
            let iso = boot_image(arch);
            run_cmd(
                hostcmd::command("xorriso")
                    .args(["-as", "mkisofs", "-quiet", "-R", "-r", "-J", "-b", "boot/limine/limine-bios-cd.bin"])
                    .args(["-no-emul-boot", "-boot-load-size", "4", "-boot-info-table", "-hfsplus"])
                    .args(["-apm-block-size", "2048", "--efi-boot", "boot/limine/limine-uefi-cd.bin"])
                    .args(["-efi-boot-part", "--efi-boot-image", "--protective-msdos-label"])
                    .arg(hostcmd::path(&iso_root))
                    .arg("-o")
                    .arg(hostcmd::path(&iso)),
            );
            run_cmd(hostcmd::command(&limine_tool()).arg("bios-install").arg(hostcmd::path(&iso)).stdout(std::process::Stdio::null()));
            iso
        }
        Arch::Aarch64 => {
            let img = boot_image(arch);
            let size_mb = 64 + (fs::metadata(&initrd).map(|m| m.len()).unwrap_or(0) / (1 << 20)) * 2;
            let size = size_mb << 20;
            gpt_image(&img, size, true);
            let spec = format!("{}@@{BOOT_PART_OFFSET}", hostcmd::path(&img));
            // The partition ends before the backup GPT (33 sectors) and its header.
            let sectors = (size - BOOT_PART_OFFSET - 34 * 512) / 512;
            mtools("mformat", &["-i", &spec, "-F", "-v", "OCHRE BOOT", "-T", &sectors.to_string(), "-h", "64", "-s", "32", "::"]);
            for d in ["::/EFI", "::/EFI/BOOT", "::/boot", "::/boot/limine"] {
                mtools("mmd", &["-i", &spec, d]);
            }
            mcopy(&spec, &limine_dir().join("BOOTAA64.EFI"), "::/EFI/BOOT/BOOTAA64.EFI");
            mcopy(&spec, &kernel, "::/boot/kernel");
            mcopy(&spec, &initrd, "::/boot/initrd.tar");
            for f in signed {
                mcopy(&spec, &desktop_dir(arch).join(f), &format!("::/boot/{f}"));
            }
            let conf = b.join("limine.conf");
            fs::write(&conf, limine_conf(entry, args, text_only, has_driver_machine(arch))).unwrap();
            mcopy(&spec, &conf, "::/boot/limine/limine.conf");
            mcopy(&spec, &root().join("assets/boot/menu.png"), "::/boot/limine/menu.png");
            img
        }
    }
}

// ---- Raspberry Pi 4 -------------------------------------------------------------

/// Limine menu for the RPi4: no fixed resolution (the UEFI firmware's GOP
/// mode is used as is; it is set in the firmware setup).
const LIMINE_CONF_RPI4: &str = "timeout: 3
interface_branding: Ochre OS for Raspberry Pi 4
interface_branding_colour: 6

/Ochre OS
    protocol: limine
    path: boot():/boot/kernel
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd

/Ochre OS (safe mode: 1 CPU)
    protocol: limine
    path: boot():/boot/kernel
    cmdline: nosmp
    module_path: boot():/boot/initrd.tar
    module_cmdline: initrd
";

const RPI4_README: &str = "Ochre OS - Raspberry Pi 4 SD card
=================================

This card holds Limine (EFI/BOOT/BOOTAA64.EFI), the Ochre kernel and its
initrd (boot/). The Raspberry Pi 4 cannot start a UEFI bootloader by itself:
you must add the community UEFI firmware to the same FAT32 partition.

1. Download the latest RPi4_UEFI_Firmware_vX.YY.zip from
       https://github.com/pftf/RPi4/releases
2. Extract ALL of its files into the root of this partition, next to this
   README (RPI_EFI.fd, config.txt, start4.elf, fixup4.dat,
   bcm2711-rpi-4-b.dtb, overlays/, firmware/ ...). Keep the EFI/ and boot/
   folders that are already here.
   (Or set OCHRE_RPI4_FIRMWARE=<extracted folder> when running
   `ochre image --board rpi4` and the files are copied for you.)
3. Write the image to the card (e.g. `dd if=ochre-rpi4.img of=/dev/sdX bs=4M`,
   or balenaEtcher / Raspberry Pi Imager \"Use custom\"), or copy the files
   from build/rpi4-sd/ onto any FAT32-formatted card.
4. Put the card in the Pi, connect HDMI 0 (next to the USB-C power socket)
   and power on. The UEFI firmware starts Limine from
   EFI/BOOT/BOOTAA64.EFI, which boots Ochre.

Firmware settings (press Esc at the Raspberry Pi logo):
- Device Manager > Raspberry Pi Configuration > ACPI / Device Tree:
  Ochre works with \"ACPI\", \"ACPI + Devicetree\" and \"Devicetree\".
- \"Limit RAM to 3 GB\" can stay enabled (the default).
- The display resolution is the firmware's GOP mode (Display settings).

Serial console: PL011 UART0 on GPIO 14 (TX) / 15 (RX), 115200 8N1 (the
firmware's config.txt uses dtoverlay=miniuart-bt, which puts UART0 on the
header). The kernel finds it through ACPI SPCR or the device tree
stdout-path; the BCM2835 mini UART is supported too.

What works: booting to the desktop on the UEFI GOP framebuffer, all 4 cores
(GIC-400 = GICv2, PSCI through SMC), the generic timer, the serial console.
Not supported yet: the BCM2711 PCIe root complex is not ECAM-compatible, so
the VL805 USB 3 controller (USB keyboard, mouse and storage) cannot be used,
nor Ethernet (GENET), Wi-Fi or the SD card itself (no /home on disk).
";

/// Build the Raspberry Pi 4 SD-card image (`build/ochre-rpi4.img`): an MBR
/// disk with one FAT32 partition holding Limine, the kernel, the initrd and a
/// README; the UEFI firmware files from pftf/RPi4 are added by the user (or
/// copied from `OCHRE_RPI4_FIRMWARE`). The same tree is left in
/// `build/rpi4-sd/` for copying onto an existing FAT32 card.
pub fn make_rpi4_image(o: &Opts) -> PathBuf {
    let b = build_dir();
    let kernel = b.join("kernel-aarch64");
    let initrd = b.join("initrd-aarch64.tar");
    if !kernel.exists() || !initrd.exists() {
        build_all(Arch::Aarch64, o);
    }
    let sd = b.join("rpi4-sd");
    let _ = fs::remove_dir_all(&sd);
    fs::create_dir_all(sd.join("EFI/BOOT")).unwrap();
    fs::create_dir_all(sd.join("boot/limine")).unwrap();
    fs::copy(limine_dir().join("BOOTAA64.EFI"), sd.join("EFI/BOOT/BOOTAA64.EFI")).unwrap();
    fs::copy(kernel_for_image(&kernel), sd.join("boot/kernel")).unwrap();
    fs::copy(&initrd, sd.join("boot/initrd.tar")).unwrap();
    fs::write(sd.join("boot/limine/limine.conf"), LIMINE_CONF_RPI4).unwrap();
    fs::write(sd.join("README-RPI4.txt"), RPI4_README.replace('\n', "\r\n")).unwrap();
    let firmware = std::env::var("OCHRE_RPI4_FIRMWARE").ok();
    if let Some(fw) = &firmware {
        let fw = PathBuf::from(fw);
        if !fw.join("RPI_EFI.fd").exists() {
            eprintln!("OCHRE_RPI4_FIRMWARE={} does not contain RPI_EFI.fd", fw.display());
            std::process::exit(1);
        }
        copy_tree(&fw, &sd);
        println!("added RPi4 UEFI firmware from {}", fw.display());
    }
    let img = b.join("ochre-rpi4.img");
    let size_mb = 64 + tree_size(&sd) / (1 << 20) * 2;
    let size = size_mb << 20;
    let _ = fs::remove_file(&img);
    mbr_image(&img, size, 0x0c);
    let spec = format!("{}@@{BOOT_PART_OFFSET}", hostcmd::path(&img));
    let sectors = (size - BOOT_PART_OFFSET) / 512;
    mtools("mformat", &["-i", &spec, "-F", "-v", "OCHRE RPI4", "-T", &sectors.to_string(), "-h", "64", "-s", "32", "-H", "2048", "::"]);
    mcopy_tree(&spec, &sd, "::");
    println!("built {} ({} MiB, FAT32) and {}/", img.display(), size_mb, sd.display());
    if firmware.is_none() {
        println!("next: add the RPi4 UEFI firmware (https://github.com/pftf/RPi4/releases), see README-RPI4.txt");
    }
    img
}

fn copy_tree(src: &Path, dst: &Path) {
    for e in fs::read_dir(src).unwrap().flatten() {
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            fs::create_dir_all(&to).unwrap();
            copy_tree(&e.path(), &to);
        } else {
            fs::copy(e.path(), &to).unwrap();
        }
    }
}

fn tree_size(p: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(p) else { return 0 };
    rd.flatten().map(|e| if e.path().is_dir() { tree_size(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }).sum()
}

fn mcopy_tree(spec: &str, src: &Path, dst: &str) {
    let mut entries: Vec<_> = fs::read_dir(src).unwrap().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        let to = format!("{dst}/{name}");
        if e.path().is_dir() {
            mtools("mmd", &["-i", spec, &to]);
            mcopy_tree(spec, &e.path(), &to);
        } else {
            mcopy(spec, &e.path(), &to);
        }
    }
}

/// Byte offset of the FAT partition on the boot images (1 MiB).
const BOOT_PART_OFFSET: u64 = 1 << 20;

fn mtools(tool: &str, args: &[&str]) {
    let mut c = hostcmd::command(tool);
    c.args(args);
    hostcmd::env(&mut c, "MTOOLS_SKIP_CHECK", "1");
    run_cmd(&mut c);
}

fn mcopy(spec: &str, src: &Path, dst: &str) {
    mtools("mcopy", &["-o", "-i", spec, &hostcmd::path(src), dst]);
}

/// Stop before the long build when the host lacks a tool that the images need, and say
/// which package has it.
fn need_image_tools(arch: Arch) {
    let of_arch: &[(&str, &str)] = match arch {
        Arch::X86_64 => &[("xorriso", "xorriso"), ("cc", "gcc")],
        Arch::Aarch64 => &[("mformat", "mtools")],
    };
    let missing: Vec<&str> =
        of_arch.iter().chain(&[("mkfs.ext4", "e2fsprogs")]).filter(|(tool, _)| !hostcmd::available(tool)).map(|(_, package)| *package).collect();
    if let Some(message) = missing_packages(&missing, hostcmd::via_wsl()) {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

fn missing_packages(missing: &[&str], in_wsl: bool) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    let (place, start) = if in_wsl { (" in WSL", "wsl -u root -e ") } else { ("", "sudo ") };
    let list = missing.join(" ");
    Some(format!("the disk images need programs that are missing{place}. With Debian or Ubuntu, install them with:\n  {start}apt-get install -y {list}"))
}

pub fn build_all(arch: Arch, o: &Opts) {
    need_image_tools(arch);
    let k = build_kernel(arch, o.release);
    let mut apps = build_apps(arch, o.release);
    apps.extend(crate::cc::build_programs(arch, o.release));
    // Programs using Rust's standard library (userland/, target <arch>-unknown-ochre).
    apps.extend(crate::stdport::build(arch, o.release));
    let b = build_dir();
    fs::copy(&k, b.join(format!("kernel-{}", arch.name()))).unwrap();
    build_initrd(arch, &apps);
    let img = make_boot_image_with(arch, boot_entry_from_env(), None, o.text);
    println!("built {} ({} apps)", img.display(), apps.len());
}

// ---- partition tables ------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn guid(s: &str) -> [u8; 16] {
    // "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx" in mixed-endian GPT order
    let h: Vec<u8> = s.split('-').flat_map(|p| (0..p.len()).step_by(2).map(move |i| u8::from_str_radix(&p[i..i + 2], 16).unwrap())).collect();
    let mut g = [0u8; 16];
    g[0..4].copy_from_slice(&[h[3], h[2], h[1], h[0]]);
    g[4..6].copy_from_slice(&[h[5], h[4]]);
    g[6..8].copy_from_slice(&[h[7], h[6]]);
    g[8..16].copy_from_slice(&h[8..16]);
    g
}

/// Write a GPT disk with one partition starting at 1 MiB filling the disk.
fn gpt_image(path: &Path, size: u64, esp: bool) {
    let sectors = size / 512;
    let mut d = vec![0u8; size as usize];
    // Protective MBR
    d[446 + 4] = 0xee;
    d[446 + 1] = 0;
    d[446 + 2] = 2;
    d[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
    d[446 + 12..446 + 16].copy_from_slice(&((sectors - 1).min(0xffff_ffff) as u32).to_le_bytes());
    d[510] = 0x55;
    d[511] = 0xaa;
    let first = 2048u64;
    let last = sectors - 34;
    // Partition entry array (128 entries * 128 bytes)
    let mut entries = vec![0u8; 128 * 128];
    let ptype = if esp { guid("C12A7328-F81F-11D2-BA4B-00A0C93EC93B") } else { guid("EBD0A0A2-B9E5-4433-87C0-68B6B72699C7") };
    entries[0..16].copy_from_slice(&ptype);
    entries[16..32].copy_from_slice(&guid("4F434852-4520-4F53-8042-4F4F54303031"));
    entries[32..40].copy_from_slice(&first.to_le_bytes());
    entries[40..48].copy_from_slice(&last.to_le_bytes());
    let name: Vec<u16> = (if esp { "EFI System" } else { "Ochre Data" }).encode_utf16().collect();
    for (i, c) in name.iter().enumerate() {
        entries[56 + i * 2..58 + i * 2].copy_from_slice(&c.to_le_bytes());
    }
    let ecrc = crc32(&entries);
    let mk_header = |my: u64, alt: u64, ent_lba: u64| {
        let mut h = vec![0u8; 92];
        h[0..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        h[12..16].copy_from_slice(&92u32.to_le_bytes());
        h[24..32].copy_from_slice(&my.to_le_bytes());
        h[32..40].copy_from_slice(&alt.to_le_bytes());
        h[40..48].copy_from_slice(&first.to_le_bytes());
        h[48..56].copy_from_slice(&last.to_le_bytes());
        h[56..72].copy_from_slice(&guid("0C4E5245-0000-4000-8000-4F4348524530"));
        h[72..80].copy_from_slice(&ent_lba.to_le_bytes());
        h[80..84].copy_from_slice(&128u32.to_le_bytes());
        h[84..88].copy_from_slice(&128u32.to_le_bytes());
        h[88..92].copy_from_slice(&ecrc.to_le_bytes());
        let c = crc32(&h);
        h[16..20].copy_from_slice(&c.to_le_bytes());
        h
    };
    let primary = mk_header(1, sectors - 1, 2);
    let backup = mk_header(sectors - 1, 1, sectors - 33);
    d[512..512 + 92].copy_from_slice(&primary);
    d[1024..1024 + entries.len()].copy_from_slice(&entries);
    let be = ((sectors - 33) * 512) as usize;
    d[be..be + entries.len()].copy_from_slice(&entries);
    let bh = ((sectors - 1) * 512) as usize;
    d[bh..bh + 92].copy_from_slice(&backup);
    fs::write(path, d).unwrap();
}

/// Disk with an MBR and one partition of type `kind` (0x0C FAT32, 0x83
/// ext4) at 1 MiB.
fn mbr_image(path: &Path, size: u64, kind: u8) {
    let sectors = size / 512;
    let mut f = fs::File::create(path).unwrap();
    use std::io::{Seek, SeekFrom, Write};
    let mut mbr = [0u8; 512];
    let e = 446;
    mbr[e + 4] = kind;
    mbr[e + 1] = 0xfe;
    mbr[e + 2] = 0xff;
    mbr[e + 3] = 0xff;
    mbr[e + 5] = 0xfe;
    mbr[e + 6] = 0xff;
    mbr[e + 7] = 0xff;
    mbr[e + 8..e + 12].copy_from_slice(&2048u32.to_le_bytes());
    mbr[e + 12..e + 16].copy_from_slice(&((sectors - 2048) as u32).to_le_bytes());
    mbr[440..444].copy_from_slice(&0x4f43_4852u32.to_le_bytes());
    mbr[510] = 0x55;
    mbr[511] = 0xaa;
    f.write_all(&mbr).unwrap();
    f.seek(SeekFrom::Start(size - 1)).unwrap();
    f.write_all(&[0]).unwrap();
}

pub fn data_disk_path(arch: Arch) -> PathBuf {
    crate::image_path(&format!("home-{}.img", arch.name()))
}

/// Byte offset of the /home partition on the data disk.
const DATA_PART_OFFSET: u64 = 1 << 20;

/// Whether the data disk's partition holds an ext4 superblock.
fn data_disk_is_ext4(p: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let mut m = [0u8; 2];
    fs::File::open(p)
        .and_then(|mut f| {
            f.seek(SeekFrom::Start(DATA_PART_OFFSET + 1080))?;
            f.read_exact(&mut m)
        })
        .is_ok()
        && m == [0x53, 0xef]
}

/// The data disk's /home partition as e2fsprogs tools (debugfs, e2fsck)
/// take it: `image?offset=1048576` (a WSL path on Windows).
pub fn ext4_spec(p: &Path) -> String {
    format!("{}?offset={}", hostcmd::path(p), DATA_PART_OFFSET)
}

/// Run one debugfs request (`-R`) on the data disk `disk`; `write` opens it
/// read-write.
fn debugfs(disk: &Path, write: bool, request: &str) -> Option<std::process::Output> {
    let mut c = hostcmd::command("debugfs");
    if write {
        c.arg("-w");
    }
    c.arg("-R").arg(request).arg(ext4_spec(disk)).output().ok()
}

/// Whether `path` exists in the ext4 file system of `disk`.
fn ext4_exists(disk: &Path, path: &str) -> bool {
    debugfs(disk, false, &format!("stat \"{path}\"")).is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains("Inode:"))
}

/// Create the /home data disk: an MBR with one ext4 partition at 1 MiB
/// holding an ext4 file system made by the host's mkfs.ext4, populated from
/// a staging directory (initial folders, welcome text, a song).
pub fn make_data_disk(arch: Arch, force: bool) {
    let p = data_disk_path(arch);
    if p.exists() && !force {
        if data_disk_is_ext4(&p) {
            return;
        }
        // A FAT32 data disk from an older build: keep it aside.
        let old = p.with_extension("fat32.img");
        let _ = fs::rename(&p, &old);
        println!("data disk {} is not ext4; moved it to {}", p.display(), old.display());
    }
    let size: u64 = 256 << 20;
    mbr_image(&p, size, 0x83);
    let stage = build_dir().join(format!("home-staging-{}", arch.name()));
    let _ = fs::remove_dir_all(&stage);
    for d in ["Documents", "Pictures", "apps", "Music"] {
        fs::create_dir_all(stage.join(d)).unwrap();
    }
    fs::write(
        stage.join("Documents/welcome.txt"),
        "Welcome to Ochre OS!\r\n\r\nFiles in /home are stored on disk and survive a reboot.\r\nยินดีต้อนรับสู่ Ochre OS\r\n",
    )
    .unwrap();
    let wav = root().join("assets/sounds/startup.wav");
    if wav.exists() {
        fs::copy(&wav, stage.join("Music/Ochre.wav")).unwrap();
    }
    let kib = (size - DATA_PART_OFFSET) / 1024;
    run_cmd(
        hostcmd::command("mkfs.ext4")
            .args(["-q", "-F", "-L", "OCHRE HOME", "-E", &format!("offset={DATA_PART_OFFSET}"), "-d"])
            .arg(hostcmd::path(&stage))
            .arg(hostcmd::path(&p))
            .arg(format!("{kib}k")),
    );
    let _ = fs::remove_dir_all(&stage);
    println!("created data disk {} (ext4)", p.display());
}

/// `ochre put`: copy host files into the ext4 /home data disk with
/// debugfs. `dst` is a path in /home (e.g. `/certs/testca.pem`); with several
/// sources, or a `dst` ending in `/`, it is a directory. Missing parent
/// directories are created and existing files replaced.
pub fn put_files(arch: Arch, srcs: &[PathBuf], dst: &str) {
    let disk = data_disk_path(arch);
    let as_dir = srcs.len() > 1 || dst.ends_with('/');
    let mut cmds = String::new();
    let exists = |path: &str| ext4_exists(&disk, path);
    // debugfs's mkdir of an existing name leaks an inode: only create
    // directories that are missing.
    let mut made: Vec<String> = Vec::new();
    let mut mkdirs = |dir: &str, cmds: &mut String| {
        let mut cur = String::new();
        for c in dir.split('/').filter(|c| !c.is_empty()) {
            cur.push('/');
            cur.push_str(c);
            if !made.contains(&cur) && !exists(&cur) {
                cmds.push_str(&format!("mkdir \"{cur}\"\n"));
            }
            made.push(cur.clone());
        }
    };
    for src in srcs {
        if !src.is_file() {
            eprintln!("{} is not a file", src.display());
            std::process::exit(2);
        }
        let target = if as_dir { format!("{}/{}", dst.trim_end_matches('/'), src.file_name().unwrap().to_string_lossy()) } else { dst.to_string() };
        let target = if target.starts_with('/') { target } else { format!("/{target}") };
        let parent = &target[..target.rfind('/').unwrap_or(0)];
        mkdirs(parent, &mut cmds);
        if exists(&target) {
            cmds.push_str(&format!("rm \"{target}\"\n"));
        }
        cmds.push_str(&format!("write \"{}\" \"{target}\"\n", hostcmd::path(src)));
        if parent == "/apps" {
            // Programs have to be allowed to run, whatever the file system here thinks of them.
            cmds.push_str(&format!("set_inode_field \"{target}\" mode 0100755\n"));
        }
    }
    let script = build_dir().join(format!("put-{}.debugfs", arch.name()));
    fs::write(&script, cmds).unwrap();
    let out =
        hostcmd::command("debugfs").arg("-w").arg("-f").arg(hostcmd::path(&script)).arg(ext4_spec(&disk)).output().expect("debugfs (e2fsprogs) is required");
    let _ = fs::remove_file(&script);
    if !out.status.success() {
        eprintln!("debugfs failed: {}", String::from_utf8_lossy(&out.stderr));
        std::process::exit(1);
    }
    for src in srcs {
        println!(
            "copied {} to /home{}{}",
            src.display(),
            if dst.starts_with('/') { "" } else { "/" },
            if as_dir { format!("{}/{}", dst.trim_end_matches('/'), src.file_name().unwrap().to_string_lossy()) } else { dst.to_string() }
        );
    }
}

/// `ochre cat`: print a file of the ext4 /home data disk (debugfs).
pub fn cat_file(arch: Arch, path: &str) -> bool {
    let disk = data_disk_path(arch);
    let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    let out = debugfs(&disk, false, &format!("cat \"{path}\"")).expect("debugfs (e2fsprogs) is required");
    use std::io::Write;
    let _ = std::io::stdout().write_all(&out.stdout);
    out.status.success() && !String::from_utf8_lossy(&out.stderr).contains("not found")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_program_is_named_with_the_command_that_installs_it() {
        assert_eq!(missing_packages(&[], true), None);
        assert!(missing_packages(&["xorriso", "gcc"], true).unwrap().ends_with("wsl -u root -e apt-get install -y xorriso gcc"));
        assert!(missing_packages(&["mtools"], false).unwrap().ends_with("sudo apt-get install -y mtools"));
    }

    #[test]
    fn bin_names_lists_bin_targets_or_the_crate() {
        let d = std::env::temp_dir().join(format!("ochre-bins-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let toml =
            "[package]\nname = \"tools\"\n\n[[bin]]\nname = \"sudo\"\npath = \"src/sudo.rs\"\n\n[[bin]]\nname=\"id\"\n\n[dependencies]\nname = \"not-a-bin\"\n";
        fs::write(d.join("Cargo.toml"), toml).unwrap();
        assert_eq!(bin_names(&d, "tools"), ["sudo", "id"]);
        fs::write(d.join("Cargo.toml"), "[package]\nname = \"calc\"\n").unwrap();
        assert_eq!(bin_names(&d, "calc"), ["calc"]);
        // No Cargo.toml at all: the crate name.
        fs::remove_file(d.join("Cargo.toml")).unwrap();
        assert_eq!(bin_names(&d, "x"), ["x"]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn extra_kernel_arguments_reach_every_entry() {
        let plain = limine_conf(None, None, false, false);
        assert_eq!(plain.replacen("    cmdline: medium\n", "", 1), String::from(LIMINE_CONF) + INSTALL_ENTRY);
        assert_eq!(plain.matches("medium").count(), 1);
        let c = limine_conf(None, Some("usbnet=rndis"), false, false);
        let entries = plain.matches("    path: boot():/boot/kernel").count();
        assert_eq!(c.matches("usbnet=rndis").count(), entries);
        // The normal entry gets a command line, the others keep theirs.
        assert!(c.contains("/Ochre OS\n    protocol: limine\n    path: boot():/boot/kernel\n    cmdline: usbnet=rndis medium\n"));
        assert!(c.contains("    cmdline: usbnet=rndis verbose\n"));
        assert!(c.contains("    cmdline: usbnet=rndis recovery\n"));
        assert!(c.contains("    cmdline: usbnet=rndis install\n"));
        assert_eq!(c.matches("    cmdline: ").count(), entries);
        assert_eq!(limine_conf(None, None, true, false), LIMINE_CONF);
    }

    #[test]
    fn the_text_system_keeps_what_it_needs() {
        for of_desktop in ["system", "icons/files-32.png", "wallpapers/a.png", "sounds/a.wav", "fonts/NotoSansCJK-Regular.otf"] {
            assert!(only_for_desktop(of_desktop), "{of_desktop}");
        }
        for kept in
            ["shell", "apps/sh", "apps/selftest", "fonts/NotoSansMono-Regular.ttf", "icons/logo-128.png", "boot/limine.conf", "pkg/keys/ochre-build.pub"]
        {
            assert!(!only_for_desktop(kept), "{kept}");
        }
    }
}
