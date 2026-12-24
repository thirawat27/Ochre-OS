//! `ochre trace`: which functions and lines the addresses in a kernel's crash report are.

use std::fmt::Write as _;
use std::io::Read as _;

use addr2line::Loader;

/// The addresses in a line of the report. Only the kernel's: they are in the upper half.
fn addresses(line: &str) -> impl Iterator<Item = u64> {
    let words = line.split(|c: char| !c.is_ascii_alphanumeric());
    words.filter_map(|w| u64::from_str_radix(w.strip_prefix("0x")?, 16).ok()).filter(|a| a >> 63 == 1)
}

/// The function at an address and what was inlined there, the innermost first.
fn places(kernel: &Loader, address: u64) -> Vec<String> {
    let mut all = Vec::new();
    // What a backtrace has is where a call returns to, which can be the next line already.
    let Ok(mut frames) = kernel.find_frames(address - 1) else { return all };
    while let Ok(Some(f)) = frames.next() {
        let name = f.function.as_ref().and_then(|n| n.demangle().ok()).unwrap_or("?".into());
        let mut place = name.into_owned();
        if let Some((file, line)) = f.location.and_then(|l| Some((l.file?, l.line?))) {
            _ = write!(place, "\n        {file}:{line}");
        }
        all.push(place);
    }
    all
}

/// `ochre trace [--arch A] [--debug] [LOG | ADDRESS…]`
pub fn command(opts: &crate::Opts) -> Result<(), String> {
    let path = crate::image::kernel_elf(opts.arch, opts.release);
    let kernel = Loader::new(&path).map_err(|e| format!("{}: {e} (`ochre build` makes it)", path.display()))?;
    let text = match opts.positional.as_slice() {
        [] => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
            text
        }
        all if all[0].starts_with("0x") => all.join("\n"),
        [log] => String::from_utf8_lossy(&std::fs::read(log).map_err(|e| format!("{log}: {e}"))?).into_owned(),
        _ => return Err("one log, or addresses (0x…)".into()),
    };
    for line in text.lines() {
        println!("{line}");
        for place in addresses(line).flat_map(|a| places(&kernel, a)) {
            println!("      {place}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::addresses;

    #[test]
    fn only_addresses_of_the_kernel_are_looked_up() {
        assert_eq!(addresses("  0xffffffff80012345").collect::<Vec<_>>(), [0xffff_ffff_8001_2345]);
        assert_eq!(addresses("rip=0xffff800000001000, rsp=0x7fff0000 err 0x2").collect::<Vec<_>>(), [0xffff_8000_0000_1000]);
        assert_eq!(addresses("ffffffff80012345 0xzz").count(), 0);
    }
}
