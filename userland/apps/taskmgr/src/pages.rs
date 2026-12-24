//! The pages with charts and with facts about the machine.

use alovira::prelude::*;
use alovira::{files, kit};

use crate::sample::{Stats, last};

/// A chart in a card, with its number above it.
fn tile(ui: &mut Ui, name: &str, value: &str, detail: &str, chart: Chart) {
    kit::card(ui, |ui| {
        ui.spacing = 4.0;
        ui.secondary(name);
        ui.row(|ui| {
            ui.spacing = 8.0;
            let big = TextStyle::new(24.0).weight(Weight::Bold);
            let ink = ui.surface.text();
            ui.text(value, &big, ink);
            ui.caption(detail);
        });
        ui.add(chart.live().height(96.0));
    });
}

/// From zero, also while nothing happens.
fn room(all: &[&[f32]]) -> std::ops::RangeInclusive<f32> {
    let most = all.iter().flat_map(|h| h.iter()).filter(|v| v.is_finite()).fold(0.0_f32, |a, b| a.max(*b));
    0.0..=(most * 1.1).max(10.0)
}

pub fn performance(ui: &mut Ui, s: &Stats) {
    let (m, n) = (rt::sysinfo(), rt::net::info());
    let accent = ui.ctx.theme.accent;
    Scroll::vertical().id("performance").show(ui, |ui| {
        ui.padded(16.0, |ui| {
            ui.spacing = 12.0;
            let columns = if ui.available_width() >= 560.0 { 2 } else { 1 };
            let percent = |name: &'static str, values| Chart::new(tr(name)).area(tr(name), values).color(accent).range(0.0..=100.0).unit("%").decimals(1);
            for pair in [[0, 1], [2, 3]] {
                ui.keyed(pair, |ui| {
                    ui.grid(columns, 12.0, |ui, i| {
                        let all = if columns == 2 { &pair[i..=i] } else { &pair[..] };
                        for which in all {
                            match which {
                                0 => tile(
                                    ui,
                                    tr("Processor"),
                                    &format!("{:.0}%", last(&s.cpu)),
                                    &format!("{} {}", m.ncpu, tr("cores")),
                                    percent("Processor", &s.cpu),
                                ),
                                1 => {
                                    let used = files::size(m.total_mem.saturating_sub(m.free_mem));
                                    tile(ui, tr("Memory"), &used, &format!("{} {}", tr("of"), files::size(m.total_mem)), percent("Memory", &s.memory));
                                }
                                2 => {
                                    let chart = Chart::new(tr("Network"))
                                        .line(tr("Received"), &s.received)
                                        .line(tr("Sent"), &s.sent)
                                        .range(room(&[&s.received, &s.sent]))
                                        .decimals(0);
                                    let value = format!("{:.0}", last(&s.received) + last(&s.sent));
                                    tile(ui, tr("Network"), &value, if n.up == 0 { tr("Not connected") } else { tr("packets in a second") }, chart);
                                }
                                _ => {
                                    let chart = Chart::new(tr("Display")).area(tr("Display"), &s.frames).range(room(&[&s.frames])).color(accent).decimals(0);
                                    let detail = format!("{}  ·  {:.1} ms {}", tr("frames in a second"), s.frame_ms, tr("for each"));
                                    tile(ui, tr("Display"), &format!("{:.0}", last(&s.frames)), &detail, chart);
                                }
                            }
                        }
                    });
                });
            }
            ui.section(tr("Every core"), |ui| {
                let columns = kit::columns(s.cores.len(), (((ui.available_width() + 12.0) / 150.0) as usize).min(8));
                for (row, cores) in s.cores.chunks(columns).enumerate() {
                    ui.keyed(("cores", row), |ui| {
                        ui.grid(columns, 12.0, |ui, i| {
                            let Some(h) = cores.get(i) else { return };
                            let n = row * columns + i;
                            ui.spacing = 2.0;
                            ui.label(format!("{} {}  ·  {:.0}%", tr("Core"), n, last(h)));
                            ui.caption(format!("{} {}", s.waiting.get(n).unwrap_or(&0), tr("waiting")));
                            ui.add(Chart::new(format!("{} {n}", tr("Core"))).area("", h).color(accent).range(0.0..=100.0).plain().live().height(44.0));
                        });
                    });
                }
            });
        });
    });
}

type Facts = Vec<(&'static str, Vec<(String, String)>)>;

/// What there is to tell about the machine, in groups.
pub fn facts() -> Facts {
    let (i, s, n, p) = (rt::sysinfo(), rt::win::screen_info(), rt::net::info(), rt::power_info());
    let f = |name: &str, value: String| (tr(name).to_owned(), value);
    let word = |b: &[u8]| String::from_utf8_lossy(b.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
    let up = i.uptime_ms / 1000;
    let (days, clock) = (up / 86400, format!("{}:{:02}:{:02}", up / 3600 % 24, up / 60 % 60, up % 60));
    let mut machine = vec![
        f("Version", word(&i.version)),
        f("Architecture", if i.arch == 1 { "x86_64" } else { "AArch64" }.into()),
        f("Uptime", if days > 0 { format!("{days} {} {clock}", tr("days")) } else { clock }),
        f("User", rt::user::name_of(rt::user::uid()).unwrap_or_default()),
    ];
    if p.batteries > 0 && p.percent <= 100 {
        machine.push(f("Battery", format!("{}%", p.percent)));
    }
    let parts = vec![
        f("Processor", format!("{} {}", i.ncpu, tr("cores"))),
        f("Memory", files::size(i.total_mem)),
        f("Available", files::size(i.free_mem)),
        f("Used by the kernel", files::size(i.kernel_heap)),
        f("Screen", format!("{} × {}", s.width, s.height)),
        f("Graphics", if s.flags & 1 != 0 { "virtio-gpu" } else { "framebuffer" }.into()),
    ];
    let disks = rt::disks().into_iter().map(|d| {
        let size = files::size(d.bytes());
        (d.name, if d.model.is_empty() { size } else { format!("{size}  ·  {}", d.model) })
    });
    // "<path> <source...> <kind>"
    let mounts = rt::fs::mounts();
    let volumes = mounts.lines().filter_map(|l| {
        let (path, rest) = l.split_once(' ')?;
        Some((path.to_owned(), rest.rsplit(' ').next().unwrap_or(rest).to_owned()))
    });
    let mut net = vec![f(
        "State",
        if n.up == 0 {
            tr("Not connected")
        } else if n.has_ip == 0 {
            tr("Connecting…")
        } else {
            tr("Connected")
        }
        .into(),
    )];
    if n.has_ip != 0 {
        net.push(f("IPv4 address", rt::net::fmt_ip(n.ip)));
    }
    if n.driver[0] != 0 {
        net.push(f("Adapter", word(&n.driver)));
    }
    vec![(tr("System"), machine), (tr("This computer"), parts), (tr("Disks"), disks.collect()), (tr("Volumes"), volumes.collect()), (tr("Network"), net)]
}

pub fn system(ui: &mut Ui) {
    kit::page(ui, "system", tr("System"), |ui| {
        for (name, all) in facts().into_iter().filter(|g| !g.1.is_empty()) {
            ui.keyed(name, |ui| {
                ui.spacing = 8.0;
                kit::headline(ui, name);
                kit::card(ui, |ui| kit::facts(ui, &all));
                ui.space(6.0);
            });
        }
    });
}
