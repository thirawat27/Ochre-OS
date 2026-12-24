//! App Store: finds, installs, updates and removes apps (`store NAME` opens the page of one,
//! `store --search WORDS` what fits them, such as `.svg` for the apps that open these files).

pub mod command;
mod ops;

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use alovira::prelude::*;
use alovira::{decode, files, forget_icon, icons, is_thai, kit, program_icon, waker};

use ops::{Available, Catalog, Installed};

const DISCOVER: usize = 0;
const INSTALLED: usize = 1;
const UPDATES: usize = 2;

/// What the App Store calls the categories of packages.
const CATEGORIES: [(&str, &str); 7] = [
    ("games", "Games"),
    ("utilities", "Utilities"),
    ("education", "Education"),
    ("graphics", "Graphics"),
    ("office", "Office"),
    ("development", "Development"),
    ("other", "Other"),
];

/// News from the threads that do the work.
enum News {
    Catalog(Catalog, Vec<Installed>),
    /// The icon of an app that is not installed.
    Icon(String, Vec<u8>),
    /// How much of an app is here.
    Part(String, f32),
    Done(Vec<Installed>, Said),
}

/// The end of a piece of work.
#[derive(Clone)]
struct Said {
    name: String,
    good: bool,
    text: String,
}

/// An app that is offered, installed, or both.
#[derive(Clone)]
struct Entry {
    manifest: pkg::Manifest,
    offer: Option<Available>,
    own: Option<Installed>,
}

impl Entry {
    fn title(&self) -> &str {
        self.manifest.title_in(if is_thai() { "th" } else { "en" })
    }

    fn summary(&self) -> &str {
        self.manifest.summary_in(if is_thai() { "th" } else { "en" })
    }

    fn has_update(&self) -> bool {
        matches!((&self.offer, &self.own), (Some(a), Some(i)) if a.manifest.version > i.manifest.version)
    }

    fn matches(&self, words: &[String]) -> bool {
        let m = &self.manifest;
        let all = [Some(&m.name), Some(&m.title), Some(&m.summary), m.title_th.as_ref(), m.summary_th.as_ref()];
        let files = m.opens.iter().map(|e| format!(".{e}"));
        let all = all.into_iter().flatten().map(|t| t.to_lowercase()).chain(files).collect::<Vec<_>>().join(" ");
        words.iter().all(|w| all.contains(w.as_str()))
    }
}

struct Store {
    section: usize,
    search: String,
    category: Option<&'static str>,
    /// The app whose page is open.
    page: Option<String>,
    all: Vec<Entry>,
    errors: Vec<(String, String)>,
    /// Not everything is known yet.
    reading: bool,
    /// Work on apps, by name: how much is done. Below 0: nobody knows.
    work: HashMap<String, f32>,
    said: Option<Said>,
    /// The question whether to remove the app of the page.
    asks: bool,
    /// Icons of apps that are not installed, as files.
    icons: HashMap<String, Vec<u8>>,
    /// Those that were drawn, by name and size.
    drawn: HashMap<(String, u32), Option<ImageId>>,
    news: (Sender<News>, Receiver<News>),
}

impl Program for Store {
    fn header(&mut self, ui: &mut Ui) {
        let rows = self.sections();
        kit::sections_menu(ui, &mut self.section, &rows);
        ui.row_right(|ui| {
            let again = Button::icon_only(icons::REFRESH).clear().small();
            if ui.enabled(!self.reading, |ui| ui.add(again).tooltip(ui, tr("Read the sources again")).clicked) {
                self.read();
            }
            if !kit::is_narrow(ui) {
                self.field(ui, 240.0);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui) {
        self.hear(ui.ctx);
        let before = self.section;
        let mut section = self.section;
        let rows = self.sections();
        kit::sections(ui, &mut section, &rows, |ui, _| match self.page.clone().and_then(|p| self.all.iter().find(|e| e.manifest.name == p).cloned()) {
            Some(e) => self.details(ui, &e),
            None => self.list(ui),
        });
        if section != before {
            self.page = None;
        }
        self.section = section;
    }
}

impl Store {
    fn new(page: Option<String>, search: String) -> Self {
        let mut s = Self {
            section: DISCOVER,
            search,
            category: None,
            page,
            all: Vec::new(),
            errors: Vec::new(),
            reading: false,
            work: HashMap::new(),
            said: None,
            asks: false,
            icons: HashMap::new(),
            drawn: HashMap::new(),
            news: channel(),
        };
        s.read();
        s
    }

    fn sections(&self) -> [(Icon, String); 3] {
        let updates = self.all.iter().filter(|e| e.has_update()).count();
        let updates = if updates == 0 { tr("Updates").to_string() } else { format!("{} ({updates})", tr("Updates")) };
        [(icons::APPS, tr("Discover").into()), (icons::DOWNLOAD, tr("Installed").into()), (icons::REFRESH, updates)]
    }

    fn field(&mut self, ui: &mut Ui, width: f32) {
        if ui.add(TextField::new(tr("Search apps"), &mut self.search).search().width(width)).changed {
            self.page = None;
            if self.section == UPDATES {
                self.section = DISCOVER;
            }
        }
    }

    /// Asks the sources, in the background.
    fn read(&mut self) {
        self.reading = true;
        let tell = self.news.0.clone();
        let here: Vec<String> = self.icons.keys().cloned().collect();
        std::thread::spawn(move || {
            let (catalog, own) = (ops::catalog(), ops::installed());
            let others: Vec<_> =
                catalog.items.iter().filter(|a| a.is_from_outside() && !own.iter().any(|i| i.manifest.name == a.manifest.name)).cloned().collect();
            _ = tell.send(News::Catalog(catalog, own));
            waker().wake();
            for a in others.into_iter().filter(|a| !here.contains(&a.manifest.name)) {
                let Some(icon) = ops::registry_icon(&a) else { continue };
                if tell.send(News::Icon(a.manifest.name, icon)).is_err() {
                    return;
                }
                waker().wake();
            }
        });
    }

    fn hear(&mut self, ctx: &mut Context) {
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Catalog(cat, own) => {
                    self.reading = false;
                    self.all = cat.items.into_iter().map(|a| Entry { manifest: a.manifest.clone(), offer: Some(a), own: None }).collect();
                    self.errors = cat.errors;
                    ops::log(&format!("store: {} apps available", self.all.len()));
                    self.own(own);
                    // A source that did not answer may still have it.
                    if self.errors.is_empty()
                        && let Some(name) = self.page.take_if(|p| self.all.iter().all(|e| e.manifest.name != *p))
                    {
                        self.said = Some(Said { good: false, text: format!("{} {name}", tr("No source offers this app:")), name });
                    }
                }
                News::Icon(name, icon) => _ = self.icons.entry(name).or_insert(icon),
                News::Part(name, part) => _ = self.work.insert(name, part),
                News::Done(own, said) => {
                    self.work.remove(&said.name);
                    ops::log(&format!("store: {}", said.text));
                    self.own(own);
                    // Until now it was the plain one.
                    forget_icon(ctx, &said.name);
                    self.said = Some(said);
                }
            }
        }
    }

    /// Notes what is installed.
    fn own(&mut self, own: Vec<Installed>) {
        self.all.retain(|e| e.offer.is_some());
        self.all.iter_mut().for_each(|e| e.own = None);
        for i in own {
            match self.all.iter_mut().find(|e| e.manifest.name == i.manifest.name) {
                Some(e) => e.own = Some(i),
                None => self.all.push(Entry { manifest: i.manifest.clone(), offer: None, own: Some(i) }),
            }
        }
        self.all.sort_by_key(|e| e.title().to_lowercase());
    }

    /// Does something with an app in the background.
    fn start(&mut self, e: &Entry, job: impl FnOnce(&mut dyn FnMut(f32)) -> Said + Send + 'static) {
        let name = e.manifest.name.clone();
        self.said = None;
        self.work.insert(name.clone(), -1.0);
        let tell = self.news.0.clone();
        std::thread::spawn(move || {
            let mut shown = -1.0;
            let said = job(&mut |part| {
                if part - shown > 0.01 {
                    shown = part;
                    _ = tell.send(News::Part(name.clone(), part));
                    waker().wake();
                }
            });
            _ = tell.send(News::Done(ops::installed(), said));
            waker().wake();
        });
    }

    fn install(&mut self, e: &Entry) {
        let Some(offer) = e.offer.clone() else { return };
        let (name, title) = (e.manifest.name.clone(), e.title().to_string());
        self.start(e, move |progress| match ops::install(&offer, false, progress) {
            Ok(_) => {
                _ = rt::win::notify(tr("App installed"), &format!("{title} {}", tr("is ready among your apps.")), &name);
                Said { good: true, text: format!("{title} {} {}", offer.manifest.version, tr("is installed.")), name }
            }
            Err(e) => Said { good: false, text: format!("{}: {e}", tr("Cannot install")), name },
        });
    }

    fn remove(&mut self, e: &Entry) {
        let (name, title) = (e.manifest.name.clone(), e.title().to_string());
        self.start(e, move |_| match ops::remove(&name) {
            Ok(_) => Said { good: true, text: format!("{title} {}", tr("was removed.")), name },
            Err(e) => Said { good: false, text: format!("{}: {e}", tr("Cannot remove it")), name },
        });
    }

    fn open(&mut self, e: &Entry) {
        let Some(own) = &e.own else { return };
        if let Err(x) = rt::proc::spawn(&own.path, &[]) {
            self.said = Some(Said { name: e.manifest.name.clone(), good: false, text: format!("{}: {}", tr("Cannot start the app"), abi::err::name(x)) });
        }
    }

    /// The button for the next thing to do with an app, or how far that is.
    fn button(&mut self, ui: &mut Ui, e: &Entry, large: bool) {
        if let Some(part) = self.work.get(&e.manifest.name) {
            if *part < 0.0 {
                ui.spinner();
            } else {
                ui.add(Progress::new(tr("Installing"), *part).width(80.0));
            }
            return;
        }
        let update = e.has_update();
        let title = if update { "Update" } else { ["Install", "Open"][usize::from(e.own.is_some())] };
        let b = Button::new(tr(title));
        let b = if large { b.large() } else { b.small() };
        let b = if update || (large && e.own.is_none()) { b.prominent() } else { b };
        if ui.add(b).clicked {
            if update || e.own.is_none() { self.install(e) } else { self.open(e) }
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        let words: Vec<String> = self.search.split_whitespace().map(str::to_lowercase).collect();
        let shown = |e: &Entry, s: &Self| match s.section {
            INSTALLED => e.own.is_some(),
            UPDATES => e.has_update(),
            _ => e.offer.is_some() && s.category.is_none_or(|c| e.manifest.category == c),
        };
        let shown: Vec<Entry> = self.all.iter().filter(|e| shown(e, self) && e.matches(&words)).cloned().collect();
        if shown.is_empty() && self.reading {
            let place = Rect::from_center_size(ui.area().center(), vec2(40.0, 40.0));
            ui.at(ui.id().with("reading"), place, |ui| _ = ui.spinner());
            return;
        }
        Scroll::vertical().id("list").show(ui, |ui| {
            ui.padded(20.0, |ui| {
                if kit::is_narrow(ui) {
                    let width = ui.available_width();
                    self.field(ui, width);
                }
                if self.section == DISCOVER {
                    self.categories(ui);
                }
                self.tell(ui);
                if self.section == UPDATES && shown.len() > 1 && ui.prominent_button(tr("Update all")).clicked {
                    for e in &shown {
                        if !self.work.contains_key(&e.manifest.name) {
                            self.install(e);
                        }
                    }
                }
                if shown.is_empty() {
                    let (icon, text) = match self.section {
                        UPDATES => (icons::CHECK, tr("Everything is up to date.")),
                        INSTALLED => (icons::APPS, tr("No apps from the App Store are installed.")),
                        _ => (Icon::Search, tr("No apps found.")),
                    };
                    kit::empty(ui, icon, text, "", None);
                    return;
                }
                let columns = ((ui.available_width() + 12.0) / 272.0).floor().max(1.0) as usize;
                for (i, row) in shown.chunks(columns).enumerate() {
                    ui.keyed(("row", i), |ui| {
                        ui.grid(columns, 12.0, |ui, i| {
                            if let Some(e) = row.get(i) {
                                self.tile(ui, e);
                            }
                        });
                    });
                }
            });
        });
    }

    fn categories(&mut self, ui: &mut Ui) {
        let there: Vec<(&'static str, &'static str)> =
            CATEGORIES.into_iter().filter(|c| self.all.iter().any(|e| e.offer.is_some() && e.manifest.category == c.0)).collect();
        ui.flow(there.len() + 1, |ui, i| {
            let (this, title) = if i == 0 { (None, "All") } else { (Some(there[i - 1].0), there[i - 1].1) };
            if ui.add(Chip::new(tr(title)).selected(self.category == this)).clicked {
                self.category = this;
            }
        });
        ui.space(4.0);
    }

    /// What went wrong or well.
    fn tell(&mut self, ui: &mut Ui) {
        if let Some(said) = &self.said {
            let mut shown = true;
            let b = if said.good { Banner::success(said.text.as_str()) } else { Banner::error(said.text.as_str()) };
            b.dismissible(&mut shown).show(ui);
            if !shown {
                self.said = None;
            }
        }
        for (source, why) in &self.errors {
            // The whole story is in the log.
            let (title, why) = match source.as_str() {
                ops::REGISTRY if !ops::is_out_of_reach(why) => (tr("The list of the registry is damaged.").to_string(), why.as_str()),
                ops::REGISTRY => (tr("The registry of apps cannot be reached.").to_string(), tr("Check the connection to the internet.")),
                _ => (format!("{} {source}", tr("A source was not used:")), why.as_str()),
            };
            Banner::warning(title).text(why).show(ui);
        }
    }

    /// The icon of an app. One that is not here yet has a plain one until its own arrives.
    fn icon(&mut self, ui: &mut Ui, e: &Entry, size: f32) -> Option<ImageId> {
        let name = &e.manifest.name;
        let Some(file) = self.icons.get(name).filter(|_| e.own.is_none()) else {
            return program_icon(ui.ctx, name, size);
        };
        let pixels = (size * ui.ctx.pixels_per_point()).ceil() as u32;
        let draw = || decode(file).and_then(|p| p.smaller(pixels).upload(ui.ctx));
        *self.drawn.entry((name.clone(), pixels)).or_insert_with(draw)
    }

    /// An app among the others: its icon, what it is, and what to do with it.
    fn tile(&mut self, ui: &mut Ui, e: &Entry) {
        let id = ui.name(("tile", &e.manifest.name));
        let r = ui.allocate_response(id, vec2(ui.available_width(), 108.0), Sense::Click);
        ui.focusable(&r);
        let place = r.rect;
        let ink = ui.surface.text();
        let over = ui.ctx.animate(id, if r.hovered { 0.09 } else { 0.05 }, Motion::new(0.2, 1.0));
        ui.painter().fill(place, Corners::Smooth(16.0), ink.alpha(over));
        if let Some(icon) = self.icon(ui, e, 48.0) {
            ui.painter().image(rect(place.min.x + 14.0, place.min.y + 14.0, 48.0, 48.0), 0.0, icon);
        }
        ui.at(id.with("text"), rect(place.min.x + 74.0, place.min.y + 11.0, place.width() - 86.0, 60.0), |ui| {
            ui.spacing = 2.0;
            ui.strong(e.title());
            let summary = ui.layout_text(e.summary(), &TextStyle::new(11.5), Some(ui.available_width()));
            // Two lines of it. The page of the app has the rest.
            let line = summary.size.y / summary.lines.len().max(1) as f32;
            let place = ui.allocate(vec2(ui.available_width(), 2.0 * line));
            let faint = ui.surface.secondary();
            ui.clipped(place, |ui| ui.painter().text(place.min, &summary, faint));
        });
        ui.at(id.with("do"), rect(place.max.x - 122.0, place.max.y - 36.0, 110.0, 28.0), |ui| ui.row_right(|ui| self.button(ui, e, false)));
        if e.own.is_some() && !e.has_update() {
            ui.at(id.with("own"), rect(place.min.x + 74.0, place.max.y - 30.0, 100.0, 20.0), |ui| _ = ui.caption(tr("Installed")));
        }
        ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Button, r.rect, e.title()));
        if r.clicked {
            self.page = Some(e.manifest.name.clone());
        }
    }

    /// The page of an app.
    fn details(&mut self, ui: &mut Ui, e: &Entry) {
        if ui.ctx.input.take_key(alovira::Key::Escape) {
            self.page = None;
        }
        Scroll::vertical().id(("page", &e.manifest.name)).show(ui, |ui| {
            let width = ui.available_width().min(kit::PAGE + 48.0);
            ui.column(width, |ui| ui.padded(24.0, |ui| {
                if ui.add(Button::new(tr("Back")).icon(icons::ARROW_LEFT).clear().small()).clicked {
                    self.page = None;
                }
                ui.row(|ui| {
                    ui.spacing = 20.0;
                    let place = ui.allocate(vec2(96.0, 96.0));
                    if let Some(icon) = self.icon(ui, e, 96.0) {
                        ui.painter().image(place, 0.0, icon);
                    }
                    let width = ui.available_width();
                    ui.column(width, |ui| {
                        ui.heading(e.title());
                        ui.secondary(e.summary());
                        ui.space(6.0);
                        ui.row(|ui| {
                            self.button(ui, e, true);
                            let free = !self.work.contains_key(&e.manifest.name);
                            if e.own.is_some() && free && ui.add(Button::new(tr("Remove")).icon(icons::TRASH).large()).clicked {
                                self.asks = true;
                            }
                        });
                    });
                });
                ui.space(8.0);
                self.tell(ui);
                if e.offer.as_ref().is_some_and(Available::is_from_outside) {
                    Banner::info(tr("This app is not from the makers of Ochre."))
                        .text(tr("It can read and change your files. The registry checks that you get the file that its author published, not what the app does."))
                        .show(ui);
                }
                ui.section(tr("About this app"), |ui| self.facts(ui, e));
            }));
        });
        let text = tr("Files that you made with it stay.");
        let title = format!("{} {}?", tr("Remove"), e.title());
        if ui.alert(&mut self.asks, &title, text, &[tr("Cancel"), tr("Remove")]) == Some(1) {
            self.remove(e);
        }
    }

    fn facts(&self, ui: &mut Ui, e: &Entry) {
        let category = CATEGORIES.iter().find(|c| c.0 == e.manifest.category).map_or("Other", |c| c.1);
        let version = match (&e.own, &e.offer) {
            (Some(i), Some(a)) if e.has_update() => format!("{} → {}", i.manifest.version, a.manifest.version),
            _ => e.manifest.version.to_string(),
        };
        let mut all = vec![("Version", version), ("Category", tr(category).to_string())];
        if let Some(a) = &e.offer {
            all.push(("Size", files::size(a.size)));
            all.push(("From", a.origin.clone()));
            if !a.license.is_empty() {
                all.push(("Licence", a.license.clone()));
            }
            let checked = if a.is_from_outside() { "SHA-256 of the registry" } else { "Signed index and SHA-256" };
            all.push(("Checked with", tr(checked).to_string()));
        }
        all.push(("Name in Terminal", e.manifest.name.clone()));
        for (what, value) in all {
            ui.setting(tr(what), |ui| _ = ui.secondary(value.as_str()));
        }
    }
}

pub fn main() {
    let args = rt::args();
    let (page, search) = match args.split_first() {
        Some((first, words)) if first == "--search" => (None, words.join(" ")),
        Some((name, _)) if pkg::check_name(name).is_ok() => (Some(name.clone()), String::new()),
        _ => (None, String::new()),
    };
    App::new("App Store").size(960.0, 640.0).run_program(Store::new(page, search));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_found_by_the_files_that_they_open() {
        let text = "name: vectors\nversion: 1.0.0\narch: any\ntitle: Vectors\nsummary: Draws lines\ncategory: graphics\nopens: svg svgz\n";
        let e = Entry { manifest: pkg::parse_app(text).expect("a manifest"), offer: None, own: None };
        let finds = |words: &str| e.matches(&words.split(' ').map(String::from).collect::<Vec<_>>());
        assert!(finds(".svg") && finds("lines .svgz") && finds("vec"));
        assert!(!finds(".docx") && !finds(".svg games"));
    }
}
