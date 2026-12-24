//! Minimal ustar archive writer.

pub struct Tar {
    pub data: Vec<u8>,
    /// Every file added: (path, size, SHA-256), for [`Tar::manifest`].
    files: Vec<(String, usize, [u8; 32])>,
}

impl Tar {
    pub fn new() -> Tar {
        Tar { data: Vec::new(), files: Vec::new() }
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
        self.data.extend(std::iter::repeat_n(0u8, pad));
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
        self.data.extend(std::iter::repeat_n(b' ', len - start.len() - 1));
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
        self.data.extend(std::iter::repeat_n(0u8, 1024));
        self.data
    }
}

fn write_octal(dst: &mut [u8], v: u64) {
    let s = format!("{:0width$o}\0", v, width = dst.len() - 1);
    dst.copy_from_slice(s.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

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
