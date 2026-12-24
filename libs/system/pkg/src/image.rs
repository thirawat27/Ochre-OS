//! The system image: a ustar archive that the boot loader hands over and the kernel mounts on `/sys`.
//! `ochre` writes the whole one; [`text_only`] makes the one without the desktop out of it.

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::{Error, Result};

/// Lists the files that only the desktop needs, one path per line. A text-only image has no such file.
pub const DESKTOP_LIST: &str = "desktop.txt";
/// The program that holds the shell and the tools, in every image.
pub const SHELL: &str = "shell";
const MANIFEST: &str = "manifest.txt";
/// Links to programs of the desktop that [`SHELL`] has too, without windows. Without the desktop
/// they lead there.
const COMMANDS: [&str; 3] = ["apps/desktop", "apps/installer", "apps/peerd"];

#[derive(Default)]
pub struct Tar {
    data: Vec<u8>,
    /// Every file added: (path, size, SHA-256), for [`Tar::manifest`].
    files: Vec<(String, usize, [u8; 32])>,
}

impl Tar {
    pub fn new() -> Tar {
        Tar::default()
    }

    /// The files and links added so far.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|f| f.0.as_str())
    }

    /// The system file manifest (`/sys/manifest.txt`): a few `#` comment
    /// lines, then `<sha256 hex>  <size>  /sys/<path>` for every file added
    /// so far, sorted by path.
    pub fn manifest(&self, system: &str) -> String {
        let mut files: Vec<&(String, usize, [u8; 32])> = self.files.iter().collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let mut s = format!("# Ochre system file manifest\n# {}\n# sha256  size  path\n", system);
        for (path, size, hash) in files {
            s.push_str(&format!("{}  {}  /sys/{}\n", sha256::hex(hash), size, path));
        }
        s
    }

    fn header(&mut self, name: &str, size: usize, kind: u8, mode: u32) {
        self.header_of(name, size, kind, mode, "");
    }

    fn header_of(&mut self, name: &str, size: usize, kind: u8, mode: u32, target: &str) {
        let mut h = [0u8; 512];
        let (prefix, base) = if name.len() > 99 {
            let i = name[..name.len().min(155)].rfind('/').expect("path too long for ustar");
            (&name[..i], &name[i + 1..])
        } else {
            ("", name)
        };
        h[..base.len()].copy_from_slice(base.as_bytes());
        write_octal(&mut h[100..108], mode as u64);
        write_octal(&mut h[108..116], 0);
        write_octal(&mut h[116..124], 0);
        write_octal(&mut h[124..136], size as u64);
        write_octal(&mut h[136..148], 1_764_115_200); // fixed mtime for reproducible builds
        h[148..156].copy_from_slice(b"        ");
        h[156] = kind;
        h[157..157 + target.len()].copy_from_slice(target.as_bytes());
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        h[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
        let sum: u32 = h.iter().map(|&b| b as u32).sum();
        let s = format!("{:06o}\0 ", sum);
        h[148..156].copy_from_slice(s.as_bytes());
        self.data.extend_from_slice(&h);
    }

    pub fn add_dir(&mut self, name: &str) {
        let n = format!("{}/", name.trim_end_matches('/'));
        self.header(&n, 0, b'5', 0o755);
    }

    pub fn add_file(&mut self, name: &str, data: &[u8]) {
        self.files.push((name.trim_start_matches('/').to_string(), data.len(), sha256::digest(data)));
        if (data.starts_with(b"\x7fELF") && data.len() >= 64 << 10) || name.trim_start_matches('/').starts_with("fonts/") {
            self.align();
        }
        self.header(name, data.len(), b'0', 0o644);
        self.data.extend_from_slice(data);
        let pad = (512 - data.len() % 512) % 512;
        self.data.extend(core::iter::repeat_n(0u8, pad));
    }

    /// Fills up with a comment, so that the next file begins on a whole page: the kernel lets
    /// every process use the pages of a program or a font where they are, instead of copies.
    fn align(&mut self) {
        let mut gap = (4096 - (self.data.len() + 512) % 4096) % 4096;
        if gap == 0 {
            return;
        }
        if gap == 512 {
            gap += 4096;
        }
        let len = gap - 512;
        self.header("pad", len, b'g', 0o644);
        let start = format!("{len} comment=");
        self.data.extend_from_slice(start.as_bytes());
        self.data.extend(core::iter::repeat_n(b' ', len - start.len() - 1));
        self.data.push(b'\n');
    }

    /// A symbolic link to a file that was added before. The manifest has the file's hash under the
    /// link's name too: that is what somebody who opens it reads.
    pub fn add_link(&mut self, name: &str, file: &str) {
        let (_, size, hash) = self.files.iter().find(|f| f.0 == file).cloned().expect("a link to a file of the archive");
        self.files.push((name.to_string(), size, hash));
        self.header_of(name, 0, b'2', 0o777, &format!("/sys/{file}"));
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.data.extend(core::iter::repeat_n(0u8, 1024));
        self.data
    }
}

fn write_octal(dst: &mut [u8], v: u64) {
    let s = format!("{:0width$o}\0", v, width = dst.len() - 1);
    dst.copy_from_slice(s.as_bytes());
}

/// A member of an image.
#[derive(Debug)]
struct Member<'a> {
    name: String,
    /// `0` a file, `2` a link, `5` a folder, `g` the filling of [`Tar::align`].
    kind: u8,
    data: &'a [u8],
    target: &'a str,
}

/// The members of an image. An error if it is damaged or ends early.
fn members(image: &[u8]) -> Result<Vec<Member<'_>>> {
    let bad = || Error::BadArchive("the system image is damaged".into());
    let mut all = Vec::new();
    let mut rest = image;
    loop {
        let (h, body) = rest.split_at_checked(512).ok_or_else(bad)?;
        if h.iter().all(|b| *b == 0) {
            return Ok(all);
        }
        let of = |from: usize, to: usize| -> Result<&str> {
            let b = &h[from..to];
            core::str::from_utf8(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]).map_err(|_| bad())
        };
        let (prefix, base) = (of(345, 500)?, of(0, 100)?);
        let size = usize::from_str_radix(of(124, 136)?.trim(), 8).map_err(|_| bad())?;
        let padded = size.checked_next_multiple_of(512).ok_or_else(bad)?;
        let name = if prefix.is_empty() { base.to_owned() } else { format!("{prefix}/{base}") };
        // Some are written with a slash in front.
        let name = name.trim_start_matches('/').to_owned();
        all.push(Member { name, kind: h[156], data: body.get(..size).ok_or_else(bad)?, target: of(157, 257)? });
        rest = body.get(padded..).ok_or_else(bad)?;
    }
}

/// The menu of the boot loader for the version that the image belongs to.
pub fn boot_menu(image: &[u8]) -> Result<String> {
    const MENU: &str = "boot/limine.conf";
    let all = members(image)?;
    let menu = all.iter().find(|m| m.kind == b'0' && m.name == MENU).and_then(|m| core::str::from_utf8(m.data).ok());
    menu.map(ToOwned::to_owned).ok_or(Error::Missing(MENU))
}

/// The image without what [`DESKTOP_LIST`] names, with a manifest of its own.
pub fn text_only(whole: &[u8]) -> Result<Vec<u8>> {
    let all = members(whole)?;
    let file = |name: &str| all.iter().find(|m| m.kind == b'0' && m.name == name).and_then(|m| core::str::from_utf8(m.data).ok());
    let list = file(DESKTOP_LIST).ok_or(Error::Missing(DESKTOP_LIST))?;
    let out: Vec<&str> = list.lines().chain([DESKTOP_LIST, MANIFEST]).collect();
    let gone = |path: &str| out.contains(&path);
    let mut tar = Tar::new();
    for m in all.iter().filter(|m| !gone(m.name.trim_end_matches('/'))) {
        match m.kind {
            b'0' => tar.add_file(&m.name, m.data),
            b'5' => tar.add_dir(&m.name),
            _ => {}
        }
    }
    // After the files: a link may lead to any of them.
    for m in all.iter().filter(|m| m.kind == b'2') {
        let target = match m.target.strip_prefix("/sys/").unwrap_or(m.target) {
            t if !gone(t) => t,
            _ if COMMANDS.contains(&m.name.as_str()) => SHELL,
            _ => continue,
        };
        if !tar.files.iter().any(|f| f.0 == target) {
            return Err(Error::BadArchive(format!("{} leads to nothing", m.name)));
        }
        tar.add_link(&m.name, target);
    }
    let manifest = tar.manifest(file("version.txt").unwrap_or_default().trim());
    tar.add_file(MANIFEST, manifest.as_bytes());
    Ok(tar.finish())
}

/// Whether an image has the desktop.
pub fn has_desktop(image: &[u8]) -> bool {
    members(image).is_ok_and(|all| all.iter().any(|m| m.name == DESKTOP_LIST))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn whole() -> Vec<u8> {
        let mut elf = vec![7u8; 70_000];
        elf[..4].copy_from_slice(b"\x7fELF");
        let mut t = Tar::new();
        t.add_dir("apps");
        t.add_file("system", &elf);
        t.add_link("apps/browser", "system");
        t.add_link("apps/desktop", "system");
        t.add_file("shell", &elf[..66_000]);
        t.add_link("apps/ls", "shell");
        t.add_dir("sounds");
        t.add_file("/sounds/a.wav", b"la");
        t.add_file("/lang/th.txt", b"a = b");
        t.add_file("version.txt", b"Ochre 9 (x86_64)\n");
        t.add_file(DESKTOP_LIST, b"system\nsounds\nsounds/a.wav\n");
        let m = t.manifest("Ochre 9 (x86_64)");
        t.add_file(MANIFEST, m.as_bytes());
        t.finish()
    }

    #[test]
    fn the_text_image_has_no_desktop() {
        let whole = whole();
        let text = text_only(&whole).unwrap();
        assert!(has_desktop(&whole) && !has_desktop(&text) && text.len() < whole.len());
        let all = members(&text).unwrap();
        let names: Vec<_> = all.iter().filter(|m| m.kind != b'g').map(|m| (m.name.as_str(), m.target)).collect();
        // The command `desktop` stays, as a part of the shell.
        let expected = [
            ("apps/", ""),
            ("shell", ""),
            ("lang/th.txt", ""),
            ("version.txt", ""),
            ("apps/desktop", "/sys/shell"),
            ("apps/ls", "/sys/shell"),
            ("manifest.txt", ""),
        ];
        assert_eq!(names, expected);
        let shell = all.iter().find(|m| m.name == "shell").unwrap().data;
        assert_eq!((shell.as_ptr() as usize - text.as_ptr() as usize) % 4096, 0);
        let manifest = core::str::from_utf8(all.last().unwrap().data).unwrap();
        assert!(manifest.contains("# Ochre 9 (x86_64)\n"));
        assert!(manifest.contains(&format!("{}  66000  /sys/apps/desktop\n", &*sha256::hex(&sha256::digest(shell)))));
        assert!(!manifest.contains("browser") && !manifest.contains("a.wav") && !manifest.contains("/sys/system"));
        // There is nothing left to take out.
        assert_eq!(text_only(&text).unwrap_err(), Error::Missing(DESKTOP_LIST));
    }

    #[test]
    fn a_damaged_image_is_refused() {
        let whole = whole();
        for cut in [0, 511, 512, 1000, 70_000, whole.len() - 1024] {
            assert!(text_only(&whole[..cut]).is_err(), "{cut}");
        }
        let mut size = whole.clone();
        size[512 + 124..512 + 135].copy_from_slice(b"77777777777");
        assert!(text_only(&size).is_err());
    }

    #[test]
    fn programs_and_fonts_begin_on_a_page() {
        let mut elf = vec![1u8; 70_000];
        elf[..4].copy_from_slice(b"\x7fELF");
        for before in 0..9 {
            let mut t = Tar::new();
            (0..before).for_each(|i| t.add_dir(&format!("d{i}")));
            t.add_file("a", &elf);
            t.add_file("text", b"x");
            t.add_file("b", &elf);
            t.add_file("fonts/f", &elf[4..]);
            let (data, mut off, mut names) = (t.finish(), 0, Vec::new());
            while data[off] != 0 {
                let h = &data[off..off + 512];
                let size = usize::from_str_radix(std::str::from_utf8(&h[124..135]).unwrap(), 8).unwrap();
                let body = &data[off + 512..][..size];
                if h[156] == b'0' {
                    names.push(h[0]);
                    assert!(size < 9 || (off + 512) % 4096 == 0, "{before}: {off}");
                    assert!(size < 9 || elf.ends_with(body));
                } else if h[156] == b'g' {
                    let len: usize = std::str::from_utf8(body).unwrap().split(' ').next().unwrap().parse().unwrap();
                    assert_eq!(len, size);
                }
                off += 512 + size.div_ceil(512) * 512;
            }
            assert_eq!(names, b"atbf");
        }
    }
}
