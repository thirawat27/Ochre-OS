//! What there is to tell about this computer.

use alovira::{files, tr};

use crate::system::word;

pub type Facts = Vec<(&'static str, Vec<(String, String)>)>;

/// What the maker calls the processor, where a program can ask it.
#[cfg(target_arch = "x86_64")]
fn processor() -> Option<String> {
    use std::arch::x86_64::__cpuid;
    const NAME: std::ops::RangeInclusive<u32> = 0x8000_0002..=0x8000_0004;
    if __cpuid(0x8000_0000).eax < *NAME.end() {
        return None;
    }
    let bytes: Vec<u8> = NAME.map(__cpuid).flat_map(|r| [r.eax, r.ebx, r.ecx, r.edx]).flat_map(u32::to_le_bytes).collect();
    let name = word(&bytes).split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

#[cfg(not(target_arch = "x86_64"))]
fn processor() -> Option<String> {
    None
}

pub fn uptime(ms: u64) -> String {
    let s = ms / 1000;
    let clock = format!("{}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60);
    if s >= 86400 { format!("{} {} {clock}", s / 86400, tr("days")) } else { clock }
}

pub fn facts() -> Facts {
    let (i, s, n, p) = (rt::sysinfo(), rt::win::screen_info(), rt::net::info(), rt::power_info());
    let f = |name: &str, value: String| (tr(name).to_owned(), value);
    let mut computer = Vec::new();
    computer.extend(processor().map(|name| f("Model of the processor", name)));
    computer.push(f("Processor", format!("{} {}", i.ncpu, tr("cores"))));
    computer.push(f("Memory", format!("{} ({} {})", files::size(i.total_mem), files::size(i.free_mem), tr("available"))));
    computer.push(f("Graphics", format!("{} × {} · {}", s.width, s.height, if s.flags & 1 != 0 { "virtio-gpu" } else { "framebuffer" })));
    computer.push(f("Processes", i.nproc.to_string()));
    computer.push(f("Uptime", uptime(i.uptime_ms)));
    if p.batteries > 0 && p.percent <= 100 {
        computer.push(f("Battery", format!("{}%", p.percent)));
    }
    let disks = rt::disks().into_iter().map(|d| {
        let mut about = files::size(d.bytes());
        if !d.model.is_empty() {
            about = format!("{} · {about}", d.model);
        }
        if d.has(abi::disk::BOOT) {
            about = format!("{about} · {}", tr("Ochre is on it"));
        }
        (d.name, about)
    });
    let state = match (n.up != 0, n.has_ip != 0) {
        (true, true) => format!("{}/{}", rt::net::fmt_ip(n.ip), n.prefix),
        (true, false) => tr("Connecting…").into(),
        _ => tr("Not connected").into(),
    };
    let mut net = vec![f("IPv4 address", state)];
    if n.driver[0] != 0 {
        net.push(f("Adapter", word(&n.driver)));
        net.push(f("Physical address (MAC)", n.mac.map(|b| format!("{b:02x}")).join(":")));
    }
    let versions =
        vec![f("Kernel", word(&i.version)), f("Programs", abi::VERSION.into()), f("Architecture", if i.arch == 1 { "x86_64" } else { "AArch64" }.into())];
    let mut all = vec![(tr("This computer"), computer), (tr("Disks"), disks.collect()), (tr("Network"), net), (tr("Versions"), versions)];
    all.retain(|g| !g.1.is_empty());
    all
}

pub fn text(all: &Facts) -> String {
    let group = |(title, facts): &(&str, Vec<(String, String)>)| {
        let lines: String = facts.iter().map(|(name, value)| format!("  {name}: {value}\n")).collect();
        format!("{title}\n{lines}")
    };
    all.iter().map(group).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_become_lines() {
        let f = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let all = vec![("Disks", vec![f("vda", "8 GB"), f("sda", "1 GB")]), ("Versions", vec![f("Kernel", "1")])];
        assert_eq!(text(&all), "Disks\n  vda: 8 GB\n  sda: 1 GB\n\nVersions\n  Kernel: 1\n");
    }

    #[test]
    fn days_are_counted_apart() {
        assert_eq!(uptime(3_661_000), "1:01:01");
        assert!(uptime(90_061_000).ends_with("1:01:01") && uptime(90_061_000).starts_with("1 "));
    }
}
