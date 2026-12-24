//! Network Tools: the state of the connection, ping, name lookup, a check of ports, and the
//! download of a file. `network ping|lookup|ports HOST` and `network download ADDRESS` open a
//! page with its field filled in; nothing goes out before the user says so.

mod work;

use alovira::prelude::*;
use alovira::{files, icons, kit};
use std::time::Instant;

use work::{Job, Load, Ping, Port, Ports, Times};

const TICK: u32 = 1;
const TICK_MS: u64 = 1000;
/// Answers in the chart.
const HISTORY: usize = 60;
/// Names in the list of what was looked up.
const MOST_NAMES: usize = 20;
const USUAL_PORTS: &str = "22, 80, 443, 8080";

const CONNECTION: usize = 0;
const PING: usize = 1;
const LOOKUP: usize = 2;
const PORTS: usize = 3;
const DOWNLOAD: usize = 4;
const PAGES: [(&str, Icon, &str); 5] = [
    ("connection", icons::GLOBE, "Connection"),
    ("ping", icons::TIMER, "Ping"),
    ("lookup", icons::SEARCH, "Names"),
    ("ports", icons::LOCK, "Ports"),
    ("download", icons::DOWNLOAD, "Download"),
];

struct Found {
    name: String,
    /// The address and the time, or why there is none.
    end: Result<(String, u64), String>,
}

struct Network {
    page: usize,
    /// The field gets the keyboard.
    finding: bool,
    info: abi::NetInfo,
    info6: abi::NetInfo6,
    /// The same computer for ping, names and ports.
    host: String,

    ping: Option<Job<Ping>>,
    ping_to: String,
    answers: Vec<f32>,
    times: Times,
    ping_wrong: Option<String>,

    lookup: Option<(String, Job<Result<(String, u64), String>>)>,
    found: Vec<Found>,

    ports_text: String,
    check: Option<Job<Ports>>,
    check_to: String,
    ports: Vec<(u16, Port)>,
    ports_wrong: Option<String>,

    url: String,
    load: Option<Job<Load>>,
    started: Instant,
    part: (u64, Option<u64>),
    loaded: Option<Result<(String, u64), String>>,
}

impl Program for Network {
    fn setup(&mut self, _ctx: &mut Context) {
        rt::win::timer_set(TICK, TICK_MS);
    }

    fn system_event(&mut self, ctx: &mut Context, e: &abi::Event) -> bool {
        if e.kind != abi::ev::TIMER || e.code != TICK {
            return false;
        }
        if self.page == CONNECTION {
            (self.info, self.info6) = (rt::net::info(), rt::net::info6());
            ctx.request_repaint();
        }
        true
    }

    fn header(&mut self, ui: &mut Ui) {
        kit::sections_menu(ui, &mut self.page, &rows());
        ui.row_right(|ui| {
            if self.page == CONNECTION && ui.add(Button::icon_only(icons::COPY).clear().small()).tooltip(ui, tr("Copy everything")).clicked {
                let text: String = self.facts().iter().flat_map(|g| g.1.iter()).map(|f| format!("{}: {}\n", f.0, f.1)).collect();
                copy(ui, &text);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.news();
        if ui.ctx.has_keyboard() {
            for (i, c) in ('1'..='5').enumerate() {
                if ui.ctx.input.take_shortcut(c) {
                    self.page = i;
                    self.finding = true;
                }
            }
            if ui.ctx.input.take_shortcut('f') {
                self.page = if self.page == CONNECTION { LOOKUP } else { self.page };
                self.finding = true;
            }
        }
        let mut page = self.page;
        kit::sections(ui, &mut page, &rows(), |ui, now| match now {
            CONNECTION => self.connection(ui),
            PING => self.pings(ui),
            LOOKUP => self.names(ui),
            PORTS => self.checks(ui),
            _ => self.downloads(ui),
        });
        self.page = page;
    }
}

fn rows() -> [(Icon, &'static str); 5] {
    PAGES.map(|p| (p.1, tr(p.2)))
}

fn copy(ui: &mut Ui, text: &str) {
    ui.ctx.copy_text(text);
    ui.toast_with(icons::CHECK, tr("Copied"));
}

fn colored(ui: &mut Ui, text: &str, color: Color) {
    let style = ui.ctx.theme.body();
    ui.text(text, &style, color);
}

/// A name with a value that can be copied.
fn fact(ui: &mut Ui, name: &str, value: &str) {
    ui.keyed(name.to_owned(), |ui| {
        // An IPv6 address needs the whole width of a small window.
        let alone = kit::is_narrow(ui) && value.len() > 24;
        if alone {
            ui.caption(name);
        }
        ui.setting(if alone { value } else { name }, |ui| {
            if !alone {
                ui.secondary(value);
            }
            if ui.add(Button::icon_only(icons::COPY).plain().small()).tooltip(ui, tr("Copy")).clicked {
                copy(ui, value);
            }
        });
    });
}

impl Network {
    fn new(page: usize, text: &str) -> Self {
        let on = |p: bool| if p { text.to_owned() } else { String::new() };
        Self {
            page,
            finding: page != CONNECTION,
            info: rt::net::info(),
            info6: rt::net::info6(),
            host: on(page != DOWNLOAD),
            ping: None,
            ping_to: String::new(),
            answers: vec![f32::NAN; HISTORY],
            times: Times::default(),
            ping_wrong: None,
            lookup: None,
            found: Vec::new(),
            ports_text: USUAL_PORTS.into(),
            check: None,
            check_to: String::new(),
            ports: Vec::new(),
            ports_wrong: None,
            url: on(page == DOWNLOAD),
            load: None,
            started: Instant::now(),
            part: (0, None),
            loaded: None,
        }
    }

    /// Takes in what the threads found.
    fn news(&mut self) {
        if let Some((all, over)) = self.ping.as_ref().map(Job::take) {
            for n in all {
                let ms = match n {
                    Ping::To(a) => {
                        self.ping_to = a;
                        continue;
                    }
                    Ping::Failed(e) => {
                        self.ping_wrong = Some(e);
                        continue;
                    }
                    Ping::Answer(ms) => {
                        self.ping_wrong = None;
                        Some(ms)
                    }
                    Ping::Lost(e) => {
                        self.ping_wrong = Some(e);
                        None
                    }
                };
                self.times.add(ms);
                self.answers.remove(0);
                self.answers.push(ms.unwrap_or(f32::NAN));
            }
            if over {
                self.ping = None;
            }
        }
        if let Some((name, all)) = self.lookup.as_ref().map(|(n, j)| (n.clone(), j.take())) {
            for end in all.0 {
                self.found.retain(|f| f.name != name);
                self.found.insert(0, Found { name: name.clone(), end });
                self.found.truncate(MOST_NAMES);
            }
            if all.1 {
                self.lookup = None;
            }
        }
        if let Some((all, over)) = self.check.as_ref().map(Job::take) {
            for n in all {
                match n {
                    Ports::To(a) => self.check_to = a,
                    Ports::One(i, p) => self.ports[i].1 = p,
                    Ports::Failed(e) => self.ports_wrong = Some(e),
                }
            }
            if over {
                self.check = None;
            }
        }
        if let Some((all, over)) = self.load.as_ref().map(Job::take) {
            for n in all {
                match n {
                    Load::Part(b, all) => self.part = (b, all),
                    Load::Done(path, bytes) => self.loaded = Some(Ok((path, bytes))),
                    Load::Failed(e) => self.loaded = Some(Err(e)),
                }
            }
            if over {
                self.load = None;
            }
        }
    }

    // ---- the connection --------------------------------------------------------------

    fn facts(&self) -> Vec<(&'static str, Vec<(&'static str, String)>)> {
        let (n, n6) = (&self.info, &self.info6);
        let mut v4 = Vec::new();
        if n.has_ip != 0 {
            v4.push((tr("Address"), format!("{}/{}", rt::net::fmt_ip(n.ip), n.prefix)));
            v4.push((tr("Router"), rt::net::fmt_ip(n.gateway)));
            v4.push((tr("Name server"), rt::net::fmt_ip(n.dns)));
        }
        let count = (n6.count as usize).min(n6.addrs.len());
        let mut v6: Vec<_> = (0..count)
            .map(|i| (if i == 0 { tr("Local address") } else { tr("Address") }, format!("{}/{}", rt::net::fmt_ip6(n6.addrs[i]), n6.prefix[i])))
            .collect();
        if n6.flags & abi::NET6_ROUTER != 0 {
            v6.push((tr("Router"), rt::net::fmt_ip6(n6.router)));
        }
        let driver = String::from_utf8_lossy(n.driver.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
        let mut card = Vec::new();
        if !driver.is_empty() {
            card.push((tr("Driver"), driver));
            card.push((tr("Hardware address"), n.mac.map(|b| format!("{b:02x}")).join(":")));
            card.push((tr("Packets received"), n.rx_packets.to_string()));
            card.push((tr("Packets sent"), n.tx_packets.to_string()));
        }
        vec![("IPv4", v4), ("IPv6", v6), (tr("Adapter"), card)]
    }

    fn connection(&mut self, ui: &mut Ui) {
        let n = &self.info;
        kit::page(ui, "connection", tr("Connection"), |ui| {
            if n.up == 0 {
                Banner::error(tr("Not connected")).text(tr("There is no adapter, or its cable is out.")).show(ui);
            } else if n.has_ip == 0 {
                Banner::warning(tr("Connecting…")).text(tr("The network has not given an address yet.")).show(ui);
            } else {
                Banner::success(tr("Connected")).text(tr("This computer has an address in the network.")).show(ui);
            }
            for (i, (title, all)) in self.facts().into_iter().enumerate().filter(|g| !g.1.1.is_empty()) {
                ui.keyed(i, |ui| {
                    ui.section(title, |ui| {
                        for (at, (name, value)) in all.iter().enumerate() {
                            ui.keyed(at, |ui| fact(ui, name, value));
                        }
                    });
                });
            }
        });
    }

    // ---- the tools -------------------------------------------------------------------

    /// The field for the name of a computer with a button. Returns the name when it goes.
    fn ask(&mut self, ui: &mut Ui, action: &str, runs: bool) -> Option<String> {
        let mut go = false;
        ui.row(|ui| {
            let width = (ui.available_width() - 130.0).max(120.0);
            let r = ui.add(TextField::new(tr("Name or address of a computer"), &mut self.host).max_length(300).width(width));
            if std::mem::take(&mut self.finding) {
                ui.ctx.set_focus(Some(r.id));
            }
            let ready = work::host(&self.host).is_some();
            go = r.submitted(ui) && !runs;
            go |= ui.enabled(ready && !runs, |ui| ui.add(Button::new(action).prominent()).clicked);
        });
        let host = work::host(&self.host);
        if host.is_none() && !self.host.trim().is_empty() {
            ui.caption(tr("A name such as example.org, or an address such as 10.0.2.2."));
        }
        host.filter(|_| go)
    }

    fn pings(&mut self, ui: &mut Ui) {
        kit::page(ui, "ping", tr("Ping"), |ui| {
            ui.secondary(tr("Asks a computer for an answer once in a second and measures the time."));
            let runs = self.ping.is_some();
            if let Some(host) = self.ask(ui, tr("Start"), runs) {
                self.answers = vec![f32::NAN; HISTORY];
                (self.times, self.ping_wrong) = (Times::default(), None);
                self.ping_to.clear();
                self.ping = Some(work::ping(host));
            }
            if runs && (ui.add(Button::new(tr("Stop")).icon(icons::CIRCLE_STOP)).clicked || ui.ctx.take_escape()) {
                self.ping = None;
            }
            if let Some(e) = &self.ping_wrong {
                Banner::warning(tr("No answer")).text(e.as_str()).show(ui);
            }
            let t = self.times;
            if t.sent == 0 {
                return;
            }
            ui.card(|ui| {
                ui.secondary(self.ping_to.as_str());
                let most = self.answers.iter().filter(|v| v.is_finite()).fold(1.0_f32, |a, b| a.max(*b));
                let accent = ui.ctx.theme.accent;
                ui.add(
                    Chart::new(tr("Time")).line(tr("Time"), &self.answers).color(accent).range(0.0..=most * 1.2).unit(" ms").decimals(1).live().height(150.0),
                );
                let ms = |v: f32| if t.got == 0 { "–".to_owned() } else { format!("{v:.1} ms") };
                let all = [
                    (tr("Sent"), t.sent.to_string()),
                    (tr("Lost"), format!("{:.0}%", t.lost())),
                    (tr("Shortest"), ms(t.least)),
                    (tr("Average"), ms(t.mean())),
                    (tr("Longest"), ms(t.most)),
                ];
                let line: Vec<String> = all.iter().map(|(name, value)| format!("{name}  {value}")).collect();
                ui.secondary(line.join("  ·  "));
            });
        });
    }

    fn names(&mut self, ui: &mut Ui) {
        kit::page(ui, "lookup", tr("Names"), |ui| {
            ui.secondary(tr("Finds the address that belongs to the name of a computer."));
            let runs = self.lookup.is_some();
            if let Some(host) = self.ask(ui, tr("Look up"), runs) {
                self.lookup = Some((host.clone(), work::lookup(host)));
            }
            if runs {
                ui.secondary(tr("Looking…"));
            }
            if self.found.is_empty() {
                return;
            }
            ui.card(|ui| {
                for f in &self.found {
                    match &f.end {
                        Ok((address, ms)) => {
                            fact(ui, &f.name, address);
                            ui.caption(format!("{ms} ms"));
                        }
                        Err(e) => {
                            ui.label(f.name.as_str());
                            ui.caption(e.as_str());
                        }
                    }
                }
            });
        });
    }

    fn checks(&mut self, ui: &mut Ui) {
        kit::page(ui, "ports", tr("Ports"), |ui| {
            ui.secondary(tr("Finds out whether a service of a computer takes connections. Check only computers that you may check."));
            let ports = work::ports(&self.ports_text);
            let runs = self.check.is_some();
            let go = self.ask(ui, tr("Check"), runs || ports.is_none());
            let width = ui.available_width();
            ui.caption(tr("Ports"));
            ui.add(TextField::new(USUAL_PORTS, &mut self.ports_text).max_length(200).width(width));
            if ports.is_none() {
                ui.caption(format!("{} {}", tr("Numbers from 1 to 65535, also as 8000-8010. At most:"), work::MOST_PORTS));
            }
            if let (Some(host), Some(ports)) = (go, ports) {
                self.ports = ports.iter().map(|p| (*p, Port::Waits)).collect();
                self.ports_wrong = None;
                self.check_to.clear();
                self.check = Some(work::check(host, ports));
            }
            if runs && (ui.add(Button::new(tr("Stop")).icon(icons::CIRCLE_STOP)).clicked || ui.ctx.take_escape()) {
                self.check = None;
            }
            if let Some(e) = &self.ports_wrong {
                Banner::error(tr("That did not work")).text(e.as_str()).show(ui);
            }
            if self.check_to.is_empty() {
                return;
            }
            let (good, warning) = (ui.ctx.theme.success, ui.ctx.theme.warning);
            ui.section(&self.check_to, |ui| {
                for (port, state) in &self.ports {
                    let name = format!("{port}  {}", work::service(*port));
                    ui.setting(name.trim_end(), |ui| match state {
                        Port::Waits if runs => _ = ui.secondary(tr("Waiting…")),
                        Port::Waits => _ = ui.secondary(tr("Not checked")),
                        Port::Open(ms) => colored(ui, &format!("{}  ·  {ms} ms", tr("Open")), good),
                        Port::Closed => _ = ui.secondary(tr("Closed")),
                        Port::Silent => colored(ui, tr("No answer"), warning),
                    });
                }
            });
        });
    }

    fn downloads(&mut self, ui: &mut Ui) {
        kit::page(ui, "download", tr("Download"), |ui| {
            ui.secondary(tr("Saves a file from the web in the folder Downloads."));
            let runs = self.load.is_some();
            let mut go = false;
            ui.row(|ui| {
                let width = (ui.available_width() - 130.0).max(120.0);
                let r = ui.add(TextField::new("https://…", &mut self.url).max_length(2000).width(width));
                if std::mem::take(&mut self.finding) {
                    ui.ctx.set_focus(Some(r.id));
                }
                let ready = !runs && rt::http::Url::parse(self.url.trim()).is_some();
                go = r.submitted(ui) && ready;
                go |= ui.enabled(ready, |ui| ui.add(Button::new(tr("Download")).prominent()).clicked);
            });
            if !self.url.trim().is_empty() && rt::http::Url::parse(self.url.trim()).is_none() {
                ui.caption(tr("An address begins with http:// or https://."));
            }
            if go {
                (self.part, self.loaded, self.started) = ((0, None), None, Instant::now());
                self.load = Some(work::download(self.url.trim().to_owned()));
            }
            if runs {
                self.progress(ui);
            }
            match &self.loaded {
                Some(Ok((path, bytes))) => {
                    let text = format!("{path}  ·  {}", files::size(*bytes));
                    if Banner::success(tr("Download complete")).text(text).action(tr("Open")).show(ui) {
                        files::open(path);
                    }
                    if ui.add(Button::new(tr("Show in folder")).icon(icons::FOLDER)).clicked {
                        _ = rt::proc::spawn("/sys/apps/files", &[work::DOWNLOADS]);
                    }
                }
                Some(Err(e)) => _ = Banner::error(tr("Download failed")).text(e.as_str()).show(ui),
                None => {}
            }
        });
    }

    fn progress(&mut self, ui: &mut Ui) {
        let (bytes, all) = self.part;
        let speed = bytes as f64 / self.started.elapsed().as_secs_f64().max(0.1);
        let mut stop = false;
        ui.card(|ui| {
            ui.label(work::file_name(self.url.trim()));
            let width = ui.available_width();
            let mut text = files::size(bytes);
            if let Some(all) = all.filter(|a| *a > 0) {
                ui.add(Progress::new(tr("Download"), (bytes as f64 / all as f64).min(1.0) as f32).width(width));
                text = format!("{text} / {}", files::size(all));
            }
            ui.secondary(format!("{text}  ·  {}/s", files::size(speed as u64)));
            stop = ui.add(Button::new(tr("Stop")).icon(icons::CIRCLE_STOP)).clicked || ui.ctx.take_escape();
        });
        if stop {
            // The thread takes its half of a file away.
            self.load = None;
            self.loaded = Some(Err(tr("Stopped").into()));
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let args = rt::args();
    let page = args.first().and_then(|a| PAGES.iter().position(|p| p.0 == a)).unwrap_or(CONNECTION);
    let text: String = args.get(1).map_or("", String::as_str).chars().take(2000).collect();
    App::new("Network Tools").size(860.0, 600.0).run_program(Network::new(page, &text));
}
