//! Check sums and other ways to write bytes.

use crate::tool::{Ended, Options, Out, all_lines, each, run, say, tell};
use std::io::BufRead;

pub fn sha256sum() {
    run("sha256sum", "sha256sum [-c] [file…]\nWrites the SHA-256 sums of files.\n  -c reads such a list and checks the files", "c", |o, out| {
        sums("sha256sum", &o, out, |f| {
            let mut s = sha256::Sha256::new();
            pieces(f, |p| s.update(p))?;
            Ok(sha256::hex(&s.finish()).to_string())
        })
    });
}

pub fn md5sum() {
    let help = "md5sum [-c] [file…]\nWrites the MD5 sums of files. They find damage, but do not protect against forged files: use sha256sum.\n  -c reads such a list and checks the files";
    run("md5sum", help, "c", |o, out| sums("md5sum", &o, out, md5));
}

fn pieces(f: &mut dyn BufRead, mut work: impl FnMut(&[u8])) -> std::io::Result<()> {
    loop {
        let p = f.fill_buf()?;
        let n = p.len();
        if n == 0 {
            return Ok(());
        }
        work(p);
        f.consume(n);
    }
}

fn sums(tool: &str, o: &Options, out: Out, sum: fn(&mut dyn BufRead) -> std::io::Result<String>) -> Ended {
    if !o.has('c') {
        return each(tool, &o.rest, |name, f| Ok(writeln!(out, "{}  {name}", sum(f)?)?));
    }
    let (list, mut code) = all_lines(tool, &o.rest)?;
    let mut any = false;
    for l in &list {
        let l = String::from_utf8_lossy(l);
        let Some((want, name)) = l.split_once([' ', '\t']).filter(|(w, _)| w.len() >= 32 && w.bytes().all(|b| b.is_ascii_hexdigit())) else { continue };
        any = true;
        let name = name.trim_start_matches([' ', '*']);
        let good = match crate::tool::open(name) {
            Ok(mut f) => sum(&mut f)?.eq_ignore_ascii_case(want),
            Err(_) => {
                tell(tool, &format!("{name} cannot be read"), 1);
                false
            }
        };
        writeln!(out, "{name}: {}", if good { "OK" } else { "FAILED" })?;
        code |= i32::from(!good);
    }
    if any { Ok(code) } else { say("there is no list of sums in it") }
}

/// MD5 (RFC 1321).
fn md5(f: &mut dyn BufRead) -> std::io::Result<String> {
    let mut s = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let (mut rest, mut len) = (Vec::new(), 0u64);
    pieces(f, |p| {
        len += p.len() as u64;
        rest.extend_from_slice(p);
        let whole = rest.len() / 64 * 64;
        rest[..whole].chunks_exact(64).for_each(|b| block(&mut s, b));
        rest.drain(..whole);
    })?;
    rest.push(0x80);
    rest.resize((rest.len() + 8).next_multiple_of(64) - 8, 0);
    rest.extend((len.wrapping_mul(8)).to_le_bytes());
    rest.chunks_exact(64).for_each(|b| block(&mut s, b));
    Ok(s.iter().flat_map(|w| w.to_le_bytes()).map(|b| format!("{b:02x}")).collect())
}

fn block(s: &mut [u32; 4], b: &[u8]) {
    const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let word = |i: usize| u32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
    let [mut a, mut bb, mut c, mut d] = *s;
    for i in 0..64 {
        let (f, g) = match i / 16 {
            0 => ((bb & c) | (!bb & d), i),
            1 => ((d & bb) | (!d & c), (5 * i + 1) % 16),
            2 => (bb ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (bb | !d), 7 * i % 16),
        };
        let k = (((i + 1) as f64).sin().abs() * 4_294_967_296.0) as u32;
        let t = a.wrapping_add(f).wrapping_add(k).wrapping_add(word(g));
        (a, d, c, bb) = (d, c, bb, bb.wrapping_add(t.rotate_left(TURNS[i / 16][i % 4])));
    }
    for (s, v) in s.iter_mut().zip([a, bb, c, d]) {
        *s = s.wrapping_add(v);
    }
}

const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64() {
    run(
        "base64",
        "base64 [-d] [-w width] [file]\nWrites bytes as base64 text, or (-d) the other way round.\n  -w length of lines: 76, if not said; 0 is one line",
        "dw:",
        base64_with,
    );
}

fn base64_with(o: Options, out: Out) -> Ended {
    let width = o.number('w', 76usize)?;
    let mut bad = false;
    let code = each("base64", &o.rest, |_, f| {
        if o.has('d') {
            let (mut bits, mut n, mut ended) = (0u32, 0, false);
            let mut new = Vec::new();
            pieces(f, |p| {
                for b in p.iter().filter(|b| !b.is_ascii_whitespace()) {
                    match SIGNS.iter().position(|s| s == b) {
                        Some(v) if !ended => {
                            bits = bits << 6 | v as u32;
                            n += 6;
                            if n >= 8 {
                                n -= 8;
                                new.push((bits >> n) as u8);
                            }
                        }
                        _ if *b == b'=' => ended = true,
                        _ => bad = true,
                    }
                }
            })?;
            // One sign alone is no byte.
            bad |= n == 6;
            return Ok(out.write_all(&new)?);
        }
        let (mut rest, mut at) = (Vec::new(), 0);
        let mut put = |three: &[u8]| -> std::io::Result<()> {
            let v = three.iter().fold(0u32, |v, b| v << 8 | u32::from(*b)) << (8 * (3 - three.len()));
            for i in 0..4 {
                if width > 0 && at == width {
                    out.write_all(b"\n")?;
                    at = 0;
                }
                out.write_all(&[if i <= three.len() { SIGNS[(v >> (18 - 6 * i) & 63) as usize] } else { b'=' }])?;
                at += 1;
            }
            Ok(())
        };
        let mut wrote = Ok(());
        pieces(f, |p| {
            rest.extend_from_slice(p);
            let whole = rest.len() / 3 * 3;
            if wrote.is_ok() {
                wrote = rest[..whole].chunks_exact(3).try_for_each(&mut put);
            }
            rest.drain(..whole);
        })?;
        wrote?;
        if !rest.is_empty() {
            put(&rest)?;
        }
        if at > 0 {
            out.write_all(b"\n")?;
        }
        Ok(())
    })?;
    if bad { say("this is not all base64") } else { Ok(code) }
}

pub fn hexdump() {
    run(
        "hexdump",
        "hexdump [-n bytes] [-s from] [file…]\nWrites bytes as numbers and as text.\n  -n how many   -s how many to leave out before them",
        "Cn:s:",
        hexdump_with,
    );
}

fn hexdump_with(o: Options, out: Out) -> Ended {
    let (most, from) = (o.number('n', u64::MAX)?, o.number('s', 0u64)?);
    each("hexdump", &o.rest, |_, f| {
        std::io::copy(&mut std::io::Read::take(&mut *f, from), &mut std::io::sink())?;
        let mut f = std::io::Read::take(f, most);
        let mut at = from;
        loop {
            let mut row = Vec::new();
            std::io::Read::read_to_end(&mut std::io::Read::take(&mut f, 16), &mut row)?;
            if row.is_empty() {
                writeln!(out, "{at:08x}")?;
                return Ok(());
            }
            let hex: String = (0..16).map(|i| row.get(i).map_or("   ".into(), |b| format!("{b:02x} ")) + if i == 7 { " " } else { "" }).collect();
            let text: String = row.iter().map(|b| if (b' '..=b'~').contains(b) { *b as char } else { '.' }).collect();
            writeln!(out, "{at:08x}  {hex} |{text}|")?;
            at += row.len() as u64;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::{file, tried};

    #[test]
    fn md5_is_right() {
        let of = |t: &str| md5(&mut t.as_bytes()).unwrap();
        assert_eq!(of(""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(of("abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(of(&"1234567890".repeat(8)), "57edf4a22be3c955ac49da2e2107b67a");
    }

    #[test]
    fn lists_are_checked() {
        let f = file("sum", "abc");
        let list = file("sum-list", &format!("900150983cd24fb0d6963f7d28e17f72  {f}\n"));
        let check = |l: &str| tried(&["-c", l], "c", |o, out| sums("md5sum", &o, out, md5));
        assert_eq!(check(&list), (format!("{f}: OK\n"), 0));
        std::fs::write(&f, "abd").unwrap();
        assert_eq!(check(&list), (format!("{f}: FAILED\n"), 1));
        assert_eq!(check(&f).1, 1);
        std::fs::remove_file(f).unwrap();
        std::fs::remove_file(list).unwrap();
    }

    #[test]
    fn base64_goes_both_ways() {
        for (plain, coded) in [("", ""), ("f", "Zg==\n"), ("fo", "Zm8=\n"), ("foo", "Zm9v\n"), ("foobar", "Zm9vYmFy\n")] {
            let (p, c) = (file(&format!("p{}", plain.len()), plain), file(&format!("c{}", plain.len()), coded));
            assert_eq!(tried(&[&p], "dw:", base64_with).0, coded);
            assert_eq!(tried(&["-d", &c], "dw:", base64_with).0, plain);
            std::fs::remove_file(p).unwrap();
            std::fs::remove_file(c).unwrap();
        }
        let f = file("b64", "foobar!");
        assert_eq!(tried(&["-w4", &f], "dw:", base64_with).0, "Zm9v\nYmFy\nIQ==\n");
        assert_eq!(tried(&["-d", &f], "dw:", base64_with).1, 1);
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn hexdump_shows_bytes() {
        let f = file("hex", "0123456789abcdefXY\n");
        let t = tried(&["-s1", &f], "Cn:s:", hexdump_with).0;
        assert_eq!(t.lines().next().unwrap(), "00000001  31 32 33 34 35 36 37 38  39 61 62 63 64 65 66 58  |123456789abcdefX|");
        assert_eq!(t.lines().last().unwrap(), "00000013");
        assert_eq!(tried(&["-n2", &f], "Cn:s:", hexdump_with).0.lines().count(), 2);
        std::fs::remove_file(f).unwrap();
    }
}
