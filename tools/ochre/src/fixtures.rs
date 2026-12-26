//! Test fixtures: what a suite case needs around the guest (servers on the
//! host, prepared or damaged disk images) and the host-side checks that run
//! after the guest has stopped.
//!
//! Servers are Python scripts in `tests/fixtures/` and run natively; disk
//! preparation uses the image tools through `hostcmd` (WSL on Windows).

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::image::{data_disk_path, ext4_spec, make_data_disk};
use crate::qemu::{sd_card_path, usb_stick_path};
use crate::{Arch, build_dir, root};

/// Address of the host as the guest sees it (QEMU user networking).
pub const HOST_IP: &str = "10.0.2.2";

/// Python on this host.
fn python() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

fn fixture_script(name: &str) -> PathBuf {
    root().join("tests/fixtures").join(name)
}

/// Fixtures set up for one case; servers stop when this is dropped.
#[derive(Default)]
pub struct Active {
    servers: Vec<Child>,
    /// `${NAME}` substitutions for the case's script, markers and checks.
    pub vars: BTreeMap<String, String>,
}

impl Drop for Active {
    fn drop(&mut self) {
        for c in &mut self.servers {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Active {
    /// Replace `${NAME}` with the fixture variables.
    pub fn expand(&self, s: &str) -> String {
        let mut out = s.to_string();
        for (k, v) in &self.vars {
            out = out.replace(&format!("${{{k}}}"), v);
        }
        out
    }

    /// Start a server script and wait for the `ready` line it prints once
    /// every socket listens. Lines of the form `NAME=value` before it become
    /// variables.
    fn start_server(&mut self, script: &str, args: &[String]) -> Result<(), String> {
        let mut child = Command::new(python())
            .arg(fixture_script(script))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("cannot start {script}: {e}"))?;
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        self.servers.push(child);
        loop {
            match rx.recv_timeout(Duration::from_secs(60)) {
                Ok(l) if l.trim() == "ready" => return Ok(()),
                Ok(l) => {
                    if let Some((k, v)) = l.trim().split_once('=') {
                        self.vars.insert(k.to_string(), v.to_string());
                    }
                }
                Err(_) => return Err(format!("{script} did not become ready")),
            }
        }
    }
}

/// Set up `names` (a case's `fixture:` line) for `arch`.
pub fn setup(arch: Arch, names: &[String]) -> Result<Active, String> {
    let mut a = Active::default();
    a.vars.insert("HOST_IP".into(), HOST_IP.into());
    // A stick or card from an earlier case must not leak into this one.
    let _ = fs::remove_file(usb_stick_path(arch));
    let _ = fs::remove_file(sd_card_path(arch));
    for n in names {
        match n.as_str() {
            "fresh-home" => make_data_disk(arch, true),
            "http" => a.start_server("http_server.py", &[])?,
            "ipp" => a.start_server("ipp_printer.py", &[])?,
            "media-files" => media_files(arch)?,
            "ipv6-router" => a.start_server("ipv6_router.py", &[])?,
            "burst" => a.start_server("burst.py", &[])?,
            "tls" => {
                let dir = build_dir().join("tls");
                a.start_server("tls_server.py", &["--certs".into(), dir.display().to_string()])?;
                make_data_disk(arch, false);
                crate::image::put_files(arch, &[dir.join("ca.pem")], "/certs/ochre-test-ca.pem");
                crate::image::put_files(arch, &[dir.join("ca.crl")], "/certs/ochre-test-ca.crl");
                crate::image::put_files(arch, &[dir.join("client.pem")], "/client.pem");
            }
            "mail" => {
                let dir = build_dir().join("mail");
                a.start_server("mail_server.py", &["--certs".into(), dir.display().to_string()])?;
                make_data_disk(arch, false);
                crate::image::put_files(arch, &[dir.join("ca.pem")], "/certs/ochre-test-ca.pem");
            }
            "usb-stick" => usb_stick(arch, false)?,
            "usb-stick-dirty" => usb_stick(arch, true)?,
            "usb-stick-exfat" => fs::write(usb_stick_path(arch), exfat_image(false)?).map_err(|e| e.to_string())?,
            "usb-stick-exfat-dirty" => fs::write(usb_stick_path(arch), exfat_image(true)?).map_err(|e| e.to_string())?,
            // A stick that the image of the install medium was written to.
            "medium-stick" => {
                fs::copy(crate::image::boot_image(arch), usb_stick_path(arch)).map_err(|e| e.to_string())?;
            }
            "desktop-stick" => desktop_stick(arch)?,
            "desktop-web" => {
                let dir = build_dir().join(format!("desktop-fixture-{}/good", arch.name()));
                desktop_files(arch, &dir)?;
                a.start_server("static_server.py", &[dir.display().to_string()])?;
            }
            "update-web" => {
                let (dir, newer) = releases(arch)?;
                a.vars.insert("NEWER".into(), newer);
                a.start_server("static_server.py", &[dir.display().to_string()])?;
            }
            "sd-card" | "sd-card-hc" => {
                let img = sd_card_path(arch);
                // 64 MiB is a standard-capacity card (byte addresses), 4 GiB
                // (sparse) a high-capacity one (block addresses).
                let mb = if n == "sd-card" { SD_CARD_MB } else { SD_CARD_HC_MB };
                fat_image(&img, mb, "OCHRESD", "hello-from-sd")?;
                // For QMP's blockdev-change-medium (a JSON string).
                a.vars.insert("SD_IMG_JSON".into(), img.display().to_string().replace('\\', "\\\\"));
            }
            "home-errors" => damage_home(arch)?,
            "foreign-owners" => foreign_owners(arch)?,
            "foreign-system-folder" => system_folder(arch, true)?,
            "system-folder" => system_folder(arch, false)?,
            "app-files" => app_files(arch)?,
            "pkg-repo" => {
                let dir = pkg_repos(arch)?;
                a.start_server("static_server.py", &[dir.display().to_string()])?;
            }
            other => return Err(format!("unknown fixture '{other}'")),
        }
    }
    Ok(a)
}

/// Size of the test USB stick.
const USB_STICK_MB: u64 = 64;

/// Size of the test SD card (QEMU wants a power of two).
const SD_CARD_MB: u64 = 64;
const SD_CARD_HC_MB: u64 = 4096;

/// A FAT32 image of `mb` MiB labelled `label` with `/hello.txt` holding `text`.
fn fat_image(img: &Path, mb: u64, label: &str, text: &str) -> Result<(), String> {
    let f = fs::File::create(img).map_err(|e| e.to_string())?;
    f.set_len(mb << 20).map_err(|e| e.to_string())?;
    drop(f);
    host_ok(hostcmd::command("mkfs.fat").args(["-F", "32", "-n", label]).arg(hostcmd::path(img)), "mkfs.fat")?;
    let hello = img.with_extension("hello.txt");
    fs::write(&hello, format!("{text}\n")).map_err(|e| e.to_string())?;
    let mut c = hostcmd::command("mcopy");
    c.arg("-i").arg(hostcmd::path(img)).arg(hostcmd::path(&hello)).arg("::/hello.txt");
    hostcmd::env(&mut c, "MTOOLS_SKIP_CHECK", "1");
    host_ok(&mut c, "mcopy")
}

/// A FAT32 USB stick with `/hello.txt`; `dirty`: as left by a crash (the
/// clean-shutdown bit cleared and a lost cluster chain), which the kernel
/// must repair when it mounts the stick.
fn usb_stick(arch: Arch, dirty: bool) -> Result<(), String> {
    let img = usb_stick_path(arch);
    let f = fs::File::create(&img).map_err(|e| e.to_string())?;
    f.set_len(USB_STICK_MB << 20).map_err(|e| e.to_string())?;
    drop(f);
    host_ok(hostcmd::command("mkfs.fat").args(["-F", "32", "-n", "OCHREUSB"]).arg(hostcmd::path(&img)), "mkfs.fat")?;
    let hello = build_dir().join(format!("hello-{}.txt", arch.name()));
    fs::write(&hello, "hello-from-usb\n").map_err(|e| e.to_string())?;
    let mut c = hostcmd::command("mcopy");
    c.arg("-i").arg(hostcmd::path(&img)).arg(hostcmd::path(&hello)).arg("::/hello.txt");
    hostcmd::env(&mut c, "MTOOLS_SKIP_CHECK", "1");
    host_ok(&mut c, "mcopy")?;
    if dirty {
        let ok = Command::new(python()).arg(fixture_script("damage_fat.py")).arg(&img).status().is_ok_and(|s| s.success());
        if !ok {
            return Err("damage_fat.py failed".into());
        }
    }
    Ok(())
}

/// An image of a stick in memory.
struct Image(std::cell::RefCell<Vec<u8>>);

impl exfat::BlockDev for Image {
    fn read(&self, lba: u64, buf: &mut [u8]) -> Result<(), ()> {
        let at = usize::try_from(lba).map_err(drop)?.checked_mul(512).ok_or(())?;
        buf.copy_from_slice(self.0.borrow().get(at..).and_then(|d| d.get(..buf.len())).ok_or(())?);
        Ok(())
    }
    fn write(&self, lba: u64, buf: &[u8]) -> Result<(), ()> {
        let at = usize::try_from(lba).map_err(drop)?.checked_mul(512).ok_or(())?;
        self.0.borrow_mut().get_mut(at..).and_then(|d| d.get_mut(..buf.len())).ok_or(())?.copy_from_slice(buf);
        Ok(())
    }
    fn sectors(&self) -> u64 {
        self.0.borrow().len() as u64 / 512
    }
}

/// The image of an exFAT USB stick with `/hello.txt`; `dirty`: as left when it was pulled out (marked as in use,
/// clusters of nobody, and a file with the time of one write and the checksum of another).
fn exfat_image(dirty: bool) -> Result<Vec<u8>, String> {
    let text = |e: exfat::Error| format!("exFAT: {e}");
    let dev = Image(vec![0; (USB_STICK_MB << 20) as usize].into());
    exfat::format(&dev, "OCHREUSB", 0, 0x0C4E_0001).map_err(text)?;
    let mut fs = exfat::ExFat::mount(dev).map_err(text)?;
    let hello = fs.create(fs.root(), "hello.txt", false).map_err(text)?;
    fs.write(hello, 0, b"hello-from-usb\n").map_err(text)?;
    fs.set_dirty_mark(dirty).map_err(text)?;
    let mut d = fs.into_inner().0.into_inner();
    if dirty {
        // The map of clusters is the first thing after the FAT; the entry of the file is in the root.
        let number = |at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap()) as usize;
        let (map, cluster) = (number(88) * 512, 512 << d[109]);
        let root = map + (number(96) - 2) * cluster;
        d[map + 1000] = 0x0F;
        let entry = (root..root + cluster).step_by(32).find(|at| d[*at] == 0x85).ok_or("no entry for hello.txt")?;
        d[entry + 12] ^= 1;
    }
    Ok(d)
}

/// The exFAT stick after the guest has stopped.
fn exfat_after(arch: Arch) -> Result<exfat::ExFat<Image>, String> {
    let d = fs::read(usb_stick_path(arch)).map_err(|e| e.to_string())?;
    exfat::ExFat::mount(Image(d.into())).map_err(|e| format!("the exFAT stick: {e}"))
}

/// The files that `desktop install` takes, as they are on the install medium.
fn desktop_files(arch: Arch, dir: &Path) -> Result<(), String> {
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    crate::image::desktop_files(arch).iter().try_for_each(|(name, from)| fs::copy(from, dir.join(name)).map(drop)).map_err(|e| e.to_string())
}

/// Releases for `update install`, signed with the key of this computer. `good` is the system of this
/// build with a higher number. The others must be refused: `unsigned` (by a key that no system has),
/// `forged` (the description was changed), `older`, `other` (for another processor), `damaged` (one
/// byte of the kernel differs) and `cut` (the image ends early). Returns the folder and the version
/// of `good`.
fn releases(arch: Arch) -> Result<(PathBuf, String), String> {
    use pkg::update::{Part, Release, Sums, Update, description};
    let root = build_dir().join(format!("update-fixture-{}", arch.name()));
    let text = |e: std::io::Error| e.to_string();
    let _ = fs::remove_dir_all(&root);
    let newer = newer(abi::VERSION).ok_or("there is no higher number of the same length")?;
    let (seed, version) = (crate::repo::signing_seed(), |v: &str| Release::parse(v).map_err(|e| e.to_string()));
    let mut packed = Vec::new();
    for part in Part::ALL {
        let from = crate::release::built(arch, part);
        let mut contents = fs::read(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        renumber(&mut contents, abi::VERSION.as_bytes(), newer.as_bytes());
        let file = archive::gzip(&contents);
        packed.push((part.file(arch.name()), Sums::of(&contents, &file), file));
    }
    let number = newer.trim_start_matches("Ochre ");
    let good = Update {
        version: version(number)?,
        arch: arch.name().into(),
        minimum: version("0.1.0")?,
        kernel: packed[0].1,
        desktop: packed[1].1,
        text: packed[2].1,
        notes: vec!["A higher number, and nothing else.".into()],
        notes_th: vec!["เลขรุ่นสูงขึ้นเท่านั้น".into()],
    };
    let other = Arch::ALL.into_iter().find(|a| *a != arch).ok_or("there is only one processor")?;
    let signed = good.signed(&seed);
    let all = [
        ("good", signed.clone()),
        ("unsigned", good.signed(&[9; 32])),
        ("forged", signed.replace("minimum: 0.1.0", "minimum: 0.0.1")),
        ("older", Update { version: version("0.0.9")?, ..good.clone() }.signed(&seed)),
        ("other", Update { arch: other.name().into(), ..good.clone() }.signed(&seed)),
        ("damaged", signed.clone()),
        ("cut", signed),
    ];
    for (name, file) in all {
        let dir = root.join(name);
        fs::create_dir_all(&dir).map_err(text)?;
        fs::write(dir.join(description(arch.name())), file).map_err(text)?;
        if !["good", "damaged", "cut"].contains(&name) {
            continue;
        }
        for (i, (file, _, data)) in packed.iter().enumerate() {
            let mut data = data.clone();
            let half = data.len() / 2;
            match (name, i) {
                ("damaged", 0) => data[half] ^= 1,
                ("cut", 1..) => data.truncate(half),
                _ => {}
            }
            fs::write(dir.join(file), data).map_err(text)?;
        }
    }
    Ok((root, number.into()))
}

/// The same version with the last number one higher, if that is as long.
fn newer(version: &str) -> Option<String> {
    let (start, last) = version.rsplit_once('.')?;
    let next = (last.parse::<u32>().ok()? + 1).to_string();
    (next.len() == last.len()).then(|| format!("{start}.{next}"))
}

/// Puts `to` wherever `from` is. Both are as long.
fn renumber(data: &mut [u8], from: &[u8], to: &[u8]) {
    let mut at = 0;
    while let Some(i) = data[at..].iter().position(|b| *b == from[0]) {
        at += i;
        if data[at..].starts_with(from) {
            data[at..at + from.len()].copy_from_slice(to);
        }
        at += 1;
    }
}

/// A FAT32 stick with the desktop in `good`, and with ones that must be refused: `damaged` (one
/// byte of the image differs), `forged` (the description was changed) and `other` (for another
/// kernel, signed).
fn desktop_stick(arch: Arch) -> Result<(), String> {
    use pkg::desktop::{Desktop, IMAGE, SIGNATURE, TEXT};
    let root = build_dir().join(format!("desktop-fixture-{}", arch.name()));
    let text = |e: std::io::Error| e.to_string();
    for name in ["good", "damaged", "forged"] {
        desktop_files(arch, &root.join(name))?;
    }
    let mut image = fs::read(root.join("damaged").join(IMAGE)).map_err(text)?;
    let middle = image.len() / 2;
    image[middle] ^= 1;
    fs::write(root.join("damaged").join(IMAGE), image).map_err(text)?;
    fs::remove_file(root.join("forged").join(IMAGE)).map_err(text)?;
    let good = fs::read(root.join("good").join(TEXT)).map_err(text)?;
    fs::write(root.join("forged").join(TEXT), String::from_utf8_lossy(&good).replace("version: ", "version: Better ")).map_err(text)?;
    let seed = crate::repo::signing_seed();
    let signature = fs::read(root.join("good").join(SIGNATURE)).map_err(text)?;
    let real = Desktop::verified(&good, &signature, &[pkg::public_key(&seed)]).map_err(|e| e.to_string())?;
    crate::image::write_desktop(&root.join("other"), &Desktop { kernel: [7; 32], ..real }, &seed);

    let img = usb_stick_path(arch);
    fat_image(&img, 512, "OCHREUSB", "hello-from-usb")?;
    let mut c = hostcmd::command("mcopy");
    c.arg("-s").arg("-i").arg(hostcmd::path(&img));
    for name in ["good", "damaged", "forged", "other"] {
        c.arg(hostcmd::path(&root.join(name)));
    }
    c.arg("::/");
    hostcmd::env(&mut c, "MTOOLS_SKIP_CHECK", "1");
    host_ok(&mut c, "mcopy")
}

/// Damage the ext4 /home like a crash with errors would: the error state is
/// set and a block bitmap no longer matches the files. The kernel must check
/// and repair it before mounting.
fn damage_home(arch: Arch) -> Result<(), String> {
    make_data_disk(arch, true);
    let spec = ext4_spec(&data_disk_path(arch));
    // The data block of a file that stays in use.
    let out = hostcmd::command("debugfs").args(["-R", "blocks /Documents/welcome.txt"]).arg(&spec).output().map_err(|e| e.to_string())?;
    let block: u64 =
        String::from_utf8_lossy(&out.stdout).split_whitespace().next().and_then(|b| b.parse().ok()).ok_or("cannot find the blocks of welcome.txt")?;
    // Mark the file system as having errors, and free that block in the bitmap
    // while the file still uses it.
    for req in ["ssv state 2".to_string(), "ssv errors_count 1".to_string(), format!("freeb {block}")] {
        host_ok(hostcmd::command("debugfs").args(["-w", "-R", &req]).arg(&spec), "debugfs")?;
    }
    Ok(())
}

/// A fresh /home whose files belong to an account Ochre does not have, as
/// `mkfs.ext4 -d` leaves them when the build runs as an ordinary user (uid
/// 1001 on GitHub's runners).
fn foreign_owners(arch: Arch) -> Result<(), String> {
    make_data_disk(arch, true);
    let spec = ext4_spec(&data_disk_path(arch));
    for path in ["/", "/Documents", "/Documents/welcome.txt", "/Pictures", "/Music", "/apps"] {
        for field in ["uid", "gid"] {
            host_ok(hostcmd::command("debugfs").args(["-w", "-R", &format!("sif {path} {field} 1001")]).arg(&spec), "debugfs")?;
        }
    }
    Ok(())
}

/// A fresh /home with a system folder `.ochre` from elsewhere. `foreign`: all of it is the desktop
/// user's. Else the folder and the account file in it are root's, as the system writes them, and
/// the other files are the user's. The foreign files say things that would be noticed: another
/// name for the user, a name for group 1000, the text mode, a reset.
fn system_folder(arch: Arch, foreign: bool) -> Result<(), String> {
    make_data_disk(arch, true);
    let dir = build_dir().join(format!("system-folder-{}", arch.name()));
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let accounts = if foreign { "planted:1000:1000:1::\n" } else { "user:1000:1000:1::\nkept:1005:1005:0::\n" };
    let files = [("passwd", accounts, foreign), ("groups", "planted:1000\n", true), ("mode", "text\n", true), ("reset", "language=1\n", true)];
    for (name, text, _) in files {
        fs::write(dir.join(name), text).map_err(|e| e.to_string())?;
    }
    crate::image::put_files(arch, &files.map(|f| dir.join(f.0)), "/.ochre");
    let spec = ext4_spec(&data_disk_path(arch));
    let set = |path: &str, foreign: bool, mode: &str| {
        let id = if foreign { "1000" } else { "0" };
        let mut all = [("uid", id), ("gid", id), ("mode", mode)].into_iter();
        all.try_for_each(|(field, v)| host_ok(hostcmd::command("debugfs").args(["-w", "-R", &format!("sif {path} {field} {v}")]).arg(&spec), "debugfs"))
    };
    for (name, _, foreign) in files {
        set(&format!("/.ochre/{name}"), foreign, if foreign { "0100644" } else { "0100600" })?;
    }
    set("/.ochre", foreign, "040700")
}

/// Two app files in a fresh /home: `/hello.oapp`, made from `userland/system/hello` as `ochre app` does
/// it, and `/broken.oapp`, the same cut off in the middle. Neither has the permission to run, like
/// every file that comes from outside.
fn app_files(arch: Arch) -> Result<(), String> {
    make_data_disk(arch, true);
    let dir = build_dir().join(format!("app-files-{}", arch.name()));
    let (good, broken) = (dir.join("hello.oapp"), dir.join("broken.oapp"));
    let o = crate::Opts { arch, arch_given: true, positional: vec!["hello".into()], out: good.display().to_string(), ..crate::Opts::default() };
    crate::appfile::app_command(&o)?;
    let data = fs::read(&good).map_err(|e| e.to_string())?;
    fs::write(&broken, half(&data)).map_err(|e| e.to_string())?;
    crate::image::put_files(arch, &[good, broken], "/");
    let spec = ext4_spec(&data_disk_path(arch));
    for file in ["/hello.oapp", "/broken.oapp"] {
        host_ok(hostcmd::command("debugfs").args(["-w", "-R", &format!("sif {file} mode 0100644")]).arg(&spec), "debugfs")?;
    }
    Ok(())
}

/// The short films and songs of the tests of Video and Music, in `/home/Videos` and `/home/Music`.
fn media_files(arch: Arch) -> Result<(), String> {
    make_data_disk(arch, true);
    let spec = ext4_spec(&data_disk_path(arch));
    for (app, folder) in [("video", "/Videos/"), ("wavplay", "/Music/")] {
        let from = root().join(format!("userland/apps/{app}/tests/media"));
        let all = fs::read_dir(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        let mut files: Vec<PathBuf> = all.flatten().map(|e| e.path()).collect();
        files.sort();
        crate::image::put_files(arch, &files, folder);
        for f in files.iter().filter_map(|f| f.file_name()) {
            let request = format!("sif {folder}{} mode 0100644", f.to_string_lossy());
            host_ok(hostcmd::command("debugfs").args(["-w", "-R", &request]).arg(&spec), "debugfs")?;
        }
    }
    Ok(())
}

/// What is left of a download that stopped.
fn half(file: &[u8]) -> &[u8] {
    &file[..file.len() / 2]
}

/// Package repositories served to the guest (with the `pkg-repo` fixture),
/// made from the program `hello` under other names:
/// - `old/` and `good/`: Greeter 1.0.0 and 1.1.0, an upgrade;
/// - `badsig/`: an index changed after it was signed;
/// - `otherkey/`: an index signed with a key the system does not trust;
/// - `badhash/`: Broken 2.0.0, whose file is not the one the index lists.
fn pkg_repos(arch: Arch) -> Result<PathBuf, String> {
    let seed = crate::repo::signing_seed();
    let program = crate::stdport::build_program(arch, true, &crate::userland::folder("hello").ok_or("there is no hello")?, "hello");
    let program = crate::image::strip(&program).ok_or("hello cannot be stripped")?;
    let package = |name: &str, title: &str, version: &str| -> Result<(pkg::Manifest, Vec<u8>), String> {
        let text = format!("name: {name}\nversion: {version}\narch: {}\ntitle: {title}\nsummary: Says hello\ncategory: other\n", arch.name());
        Ok((pkg::parse_manifest(&text).map_err(|e| e.to_string())?, program.clone()))
    };
    let greeter = package("greeter", "Greeter", "1.1.0")?;
    let broken = package("broken", "Broken", "2.0.0")?;
    let root = build_dir().join(format!("pkg-fixture-{}", arch.name()));
    let _ = fs::remove_dir_all(&root);
    crate::repo::write_repo(&root.join("old"), "Test repository", &[package("greeter", "Greeter", "1.0.0")?], &seed);
    crate::repo::write_repo(&root.join("good"), "Test repository", std::slice::from_ref(&greeter), &seed);
    // Changed after signing.
    let d = root.join("badsig");
    crate::repo::write_repo(&d, "Test repository", std::slice::from_ref(&greeter), &seed);
    let t = fs::read_to_string(d.join("index")).unwrap().replace("summary: ", "summary: Free money! ");
    fs::write(d.join("index"), t).unwrap();
    // Signed, but not by a trusted key.
    crate::repo::write_repo(&root.join("otherkey"), "Test repository", &[greeter], &[0x5a; 32]);
    // The index lists one package file, the server has another.
    let d = root.join("badhash");
    crate::repo::write_repo(&d, "Test repository", std::slice::from_ref(&broken), &seed);
    let f = d.join(broken.0.file_name());
    let mut data = fs::read(&f).unwrap();
    let n = data.len() - 100;
    data[n] ^= 0x55;
    fs::write(&f, data).unwrap();
    Ok(root)
}

fn host_ok(c: &mut Command, what: &str) -> Result<(), String> {
    let out = c.stdin(Stdio::null()).output().map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("{what} failed: {}", String::from_utf8_lossy(&out.stderr).trim())) }
}

// ---- checks after the guest stopped ---------------------------------------------------

/// A path in /home whose name may have one `*` for what the host cannot know, like a time.
fn home_path(arch: Arch, path: &str) -> Result<String, String> {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let Some((start, end)) = name.split_once('*') else { return Ok(path.into()) };
    let ls =
        hostcmd::command("debugfs").arg("-R").arg(format!("ls -p \"{dir}/\"")).arg(ext4_spec(&data_disk_path(arch))).output().map_err(|e| e.to_string())?;
    // Lines like `/12/100644/0/0/name/345/`.
    let list = String::from_utf8_lossy(&ls.stdout).into_owned();
    let mut names = list.lines().filter_map(|l| l.split('/').nth(5));
    let found = names.find(|n| n.len() >= start.len() + end.len() && n.starts_with(start) && n.ends_with(end));
    found.map(|n| format!("{dir}/{n}")).ok_or(format!("no {path}"))
}

/// Run one `post:` check of a case. Checks:
/// - `e2fsck-clean`: e2fsck finds nothing to fix on /home
/// - `home-file PATH TEXT`: the file in /home contains TEXT
/// - `usb-fsck-clean`: fsck.fat finds nothing to fix on the USB stick
/// - `usb-exfat-clean`: nothing to fix on the exFAT stick, for `libs/storage/exfat` and, if it is
///   there, for fsck.exfat
/// - `usb-exfat-file PATH TEXT`: the file on the exFAT stick contains TEXT
/// - `sd-fsck-clean`: the same for the SD card
/// - `sd-file PATH TEXT`: the file on the SD card contains TEXT
/// - `wav-sound`: the recorded sound output is not silent
/// - `disk2-blank`: the extra disk (`disk2=`) is still all zeros
/// - `installed-boots`: the system installed on the extra disk starts from
///   it alone (UEFI), with `/home` on it, and passes its self-test
pub fn post_check(arch: Arch, check: &str, wav: Option<&Path>) -> Result<(), String> {
    let (name, rest) = check.split_once(' ').unwrap_or((check, ""));
    match name {
        "e2fsck-clean" => {
            let out = hostcmd::command("e2fsck").arg("-fn").arg(ext4_spec(&data_disk_path(arch))).output().map_err(|e| e.to_string())?;
            if out.status.success() {
                Ok(())
            } else {
                Err(format!("e2fsck: {}", String::from_utf8_lossy(&out.stdout).lines().take(8).collect::<Vec<_>>().join(" / ")))
            }
        }
        "home-file" => {
            let (path, text) = rest.split_once(' ').ok_or("usage: home-file PATH TEXT")?;
            let path = &home_path(arch, path)?;
            let out = hostcmd::command("debugfs")
                .arg("-R")
                .arg(format!("cat \"{path}\""))
                .arg(ext4_spec(&data_disk_path(arch)))
                .output()
                .map_err(|e| e.to_string())?;
            let body = String::from_utf8_lossy(&out.stdout);
            if body.contains(text) { Ok(()) } else { Err(format!("{path} does not contain '{text}' (got {:?})", body.chars().take(80).collect::<String>())) }
        }
        "usb-fsck-clean" => {
            let out = hostcmd::command("fsck.fat").arg("-n").arg(hostcmd::path(&usb_stick_path(arch))).output().map_err(|e| e.to_string())?;
            if out.status.success() { Ok(()) } else { Err(format!("fsck.fat: {}", String::from_utf8_lossy(&out.stdout).trim())) }
        }
        "usb-exfat-clean" => {
            let mut fs = exfat_after(arch)?;
            let r = fs.check(false).map_err(|e| e.to_string())?;
            if r.was_dirty || !r.is_clean() {
                return Err(format!("the exFAT stick: {}", r.to_text()));
            }
            if !hostcmd::available("fsck.exfat") {
                return Ok(());
            }
            let out = hostcmd::command("fsck.exfat").arg("-n").arg(hostcmd::path(&usb_stick_path(arch))).output().map_err(|e| e.to_string())?;
            if out.status.success() { Ok(()) } else { Err(format!("fsck.exfat: {}", String::from_utf8_lossy(&out.stdout).trim())) }
        }
        "usb-exfat-file" => {
            let (path, text) = rest.split_once(' ').ok_or("usage: usb-exfat-file PATH TEXT")?;
            let mut fs = exfat_after(arch)?;
            let root = fs.root();
            let n = path.split('/').filter(|p| !p.is_empty()).try_fold(root, |n, p| fs.lookup(n, p)).map_err(|e| format!("{path}: {e}"))?;
            let mut buf = vec![0; 4096];
            let len = fs.read(n, 0, &mut buf).map_err(|e| format!("{path}: {e}"))?;
            let got = String::from_utf8_lossy(&buf[..len]);
            if got.contains(text) { Ok(()) } else { Err(format!("{path} on the exFAT stick: {:?}", got.trim())) }
        }
        "sd-fsck-clean" => {
            let out = hostcmd::command("fsck.fat").arg("-n").arg(hostcmd::path(&sd_card_path(arch))).output().map_err(|e| e.to_string())?;
            if out.status.success() { Ok(()) } else { Err(format!("fsck.fat: {}", String::from_utf8_lossy(&out.stdout).trim())) }
        }
        "sd-file" => {
            let (path, text) = rest.split_once(' ').ok_or("usage: sd-file PATH TEXT")?;
            let mut c = hostcmd::command("mtype");
            c.arg("-i").arg(hostcmd::path(&sd_card_path(arch))).arg(format!("::{path}"));
            hostcmd::env(&mut c, "MTOOLS_SKIP_CHECK", "1");
            let out = c.output().map_err(|e| e.to_string())?;
            let got = String::from_utf8_lossy(&out.stdout);
            if out.status.success() && got.contains(text) { Ok(()) } else { Err(format!("{path} on the SD card: {:?}", got.trim())) }
        }
        "wav-sound" => {
            let p = wav.ok_or("the case records no sound (machine: wav)")?;
            let d = fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
            let rms = wav_rms(&d).ok_or("not a 16-bit PCM WAV file")?;
            if rms > 100.0 { Ok(()) } else { Err(format!("sound output is silent (RMS {rms:.1})")) }
        }
        "disk2-blank" => {
            let p = crate::qemu::extra_disk_path(arch);
            let d = fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            match d.iter().position(|&b| b != 0) {
                None => Ok(()),
                Some(i) => Err(format!("the extra disk was written (first changed byte at {i})")),
            }
        }
        "installed-boots" => {
            let p = crate::qemu::extra_disk_path(arch);
            let o = crate::Opts { arch, timeout: 240, ..crate::Opts::default() };
            let m = crate::qemu::Machine { boot_from: Some(p), ..crate::qemu::Machine::default() };
            let check = crate::qemu::Check {
                markers: ["selftest: PASS", "holds the running system", "'OCHRE HOME' (ext4) on /home"].map(String::from).to_vec(),
                forbidden: ["selftest: FAIL", "BUG: sleeping lock", "range checks FAILED"].map(String::from).to_vec(),
                starts: Some("setup".into()),
                ..crate::qemu::Check::default()
            };
            let out = crate::qemu::boot_test(arch, &o, &m, &check);
            let _ = fs::write(build_dir().join(format!("suite-{}-installed-boot.log", arch.name())), &out.log);
            if out.failures.is_empty() { Ok(()) } else { Err(format!("booting the installed disk: {}", out.failures.join("; "))) }
        }
        _ => Err(format!("unknown check '{name}'")),
    }
}

/// RMS level of a 16-bit PCM WAV file (all channels). A length of 0 is one that nobody filled in,
/// because the program that wrote the file was stopped: then the samples go on to its end.
pub fn wav_rms(d: &[u8]) -> Option<f64> {
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WAVE" {
        return None;
    }
    let mut i = 12;
    let mut bits = 0;
    while i + 8 <= d.len() {
        let id = &d[i..i + 4];
        let len = u32::from_le_bytes(d[i + 4..i + 8].try_into().ok()?) as usize;
        let body = d.get(i + 8..(i + 8).saturating_add(len).min(d.len()))?;
        if id == b"fmt " && body.len() >= 16 {
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            if bits != 16 {
                return None;
            }
            let body = if len == 0 { &d[i + 8..] } else { body };
            let samples: Vec<f64> = body.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c) as f64).collect();
            if samples.is_empty() {
                return Some(0.0);
            }
            return Some((samples.iter().map(|s| s * s).sum::<f64>() / samples.len() as f64).sqrt());
        }
        i += 8 + len + (len & 1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(samples: &[i16]) -> Vec<u8> {
        let mut d = Vec::new();
        let data_len = samples.len() as u32 * 2;
        d.extend_from_slice(b"RIFF");
        d.extend_from_slice(&(36 + data_len).to_le_bytes());
        d.extend_from_slice(b"WAVEfmt ");
        d.extend_from_slice(&16u32.to_le_bytes());
        d.extend_from_slice(&[1, 0, 1, 0]); // PCM, mono
        d.extend_from_slice(&44100u32.to_le_bytes());
        d.extend_from_slice(&88200u32.to_le_bytes());
        d.extend_from_slice(&[2, 0, 16, 0]);
        d.extend_from_slice(b"data");
        d.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            d.extend_from_slice(&s.to_le_bytes());
        }
        d
    }

    #[test]
    fn a_higher_number_of_the_same_length() {
        assert_eq!(newer("Ochre 0.1.0").as_deref(), Some("Ochre 0.1.1"));
        assert_eq!(newer("Ochre 0.1.9"), None);
        let mut d = b"OOchre 1, Ochre 1O".to_vec();
        renumber(&mut d, b"Ochre 1", b"Ochre 2");
        assert_eq!(d, b"OOchre 2, Ochre 2O");
    }

    #[test]
    fn rms_of_silence_and_tone() {
        assert_eq!(wav_rms(&wav(&[0; 100])), Some(0.0));
        let tone: Vec<i16> = (0..1000).map(|i| if i % 2 == 0 { 1000 } else { -1000 }).collect();
        assert_eq!(wav_rms(&wav(&tone)), Some(1000.0));
        assert_eq!(wav_rms(&wav(&[])), Some(0.0));
        for (samples, level) in [(tone, 1000.0), (vec![0; 100], 0.0)] {
            let mut unfinished = wav(&samples);
            unfinished[40..44].fill(0);
            assert_eq!(wav_rms(&unfinished), Some(level));
        }
    }

    #[test]
    fn rms_rejects_garbage() {
        assert_eq!(wav_rms(b"RIFF"), None);
        assert_eq!(wav_rms(b"not a wav file at all"), None);
        let mut truncated = wav(&[5; 10]);
        truncated.truncate(40);
        assert_eq!(wav_rms(&truncated), None);
    }

    /// The damage of `usb-stick-exfat-dirty` is found, and all of it can be repaired.
    #[test]
    fn a_dirty_exfat_stick() {
        for dirty in [false, true] {
            let mut fs = exfat::ExFat::mount(Image(exfat_image(dirty).unwrap().into())).unwrap();
            let r = fs.check(true).unwrap();
            assert_eq!((r.was_dirty, r.problems(), r.fixed()), if dirty { (true, 2, 2) } else { (false, 0, 0) }, "{}", r.to_text());
        }
    }

    #[test]
    fn half_an_app_is_no_app() {
        let file = crate::appfile::write(&crate::appfile::tests::sample("hello", "1.0")).unwrap();
        assert!(crate::appfile::check(&file).is_ok());
        assert!(crate::appfile::check(half(&file)).is_err());
    }

    #[test]
    fn expands_variables() {
        let mut a = Active::default();
        a.vars.insert("HTTP_PORT".into(), "8080".into());
        a.vars.insert("HOST_IP".into(), HOST_IP.into());
        assert_eq!(a.expand("http get http://${HOST_IP}:${HTTP_PORT}/"), "http get http://10.0.2.2:8080/");
        assert_eq!(a.expand("${UNKNOWN} stays"), "${UNKNOWN} stays");
    }
}
