//! A tab: one page with its history and its load in progress.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use alovira::{ImageId, tr};

use crate::loader::{Done, Job, MAX_SCRIPTS, Pool};
use crate::net::{self, Ask, FetchOutcome, Security};
use crate::page::{Go, Page, Place, View};
use crate::pages::{self, HOME};

/// Zoom levels in percent; 100 % is `ZOOM_DEFAULT`.
const ZOOMS: [u32; 10] = [50, 67, 80, 90, 100, 110, 125, 150, 175, 200];
const ZOOM_DEFAULT: usize = 4;

/// How a navigation moves through the history once its page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    /// A new page: the current one goes on the back list.
    Push,
    /// Instead of the current page (a reload, a script's redirect, the first page).
    Replace,
    /// The last page of the back list.
    Back,
    /// The first page of the forward list.
    Forward,
}

/// Generations of loads, unique over all tabs.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// A page being loaded.
struct Load {
    generation: u64,
    /// What was asked for.
    url: String,
    nav: Nav,
    /// The page, once it came, while its scripts come.
    page: Option<(Page, pages::Doc)>,
    scripts_due: usize,
    scripts: HashMap<String, String>,
}

/// Script redirects followed one after another at most.
const MAX_REDIRECTS: u8 = 5;

/// A part of the page that is drawn: which one, and at which state of the page.
pub struct Tile {
    pub at: (i32, i32),
    pub version: u64,
    pub image: ImageId,
}

pub struct Tab {
    /// Tells it apart from the others.
    pub id: u64,
    pub url: String,
    pub sec: Security,
    pub title: String,
    /// None while it shows a screen of the Browser.
    pub page: Option<Page>,
    /// The generation of the page: what it needs comes with that.
    part: u64,
    /// Counts the pages it has shown, so that each has its own place to scroll to.
    pub shown: u64,
    pub back: Vec<String>,
    pub fwd: Vec<String>,
    /// How many of `back` are pages before this one, and how many of `fwd` come after it. The
    /// others are addresses that its scripts gave it.
    older: usize,
    newer: usize,
    pub hover_link: Option<String>,
    /// The last `alert()` of the page.
    pub alert: Option<String>,
    pub view: View,
    pub tiles: Vec<Tile>,
    load: Option<Load>,
    /// What to tell for a moment ("Stopped").
    pub status: Option<String>,
    zoom: usize,
    /// Matches of what one looks for, and the current one.
    pub finds: Vec<Place>,
    pub find_cur: usize,
    /// What one looks for, and the state of the page it was found in.
    pub needle: String,
    pub found_in: u64,
    /// The current match has to come into view.
    pub show_find: bool,
    /// Script redirects followed in a row (a loop stops at `MAX_REDIRECTS`).
    redirects: u8,
    /// A page that loaded, to go into the history (url, title).
    pub visited: Option<(String, String)>,
    /// Pictures that are not needed any more.
    pub old_images: Vec<ImageId>,
}

impl Tab {
    pub fn new() -> Tab {
        Tab {
            id: GENERATION.fetch_add(1, Ordering::Relaxed),
            url: String::new(),
            sec: Security::Local,
            title: tr("New tab").to_string(),
            page: None,
            part: 0,
            shown: 0,
            back: Vec::new(),
            fwd: Vec::new(),
            older: 0,
            newer: 0,
            hover_link: None,
            alert: None,
            view: View { width: 1000, height: 600, scale: 1.0, zoom: 1.0, dark: false },
            tiles: Vec::new(),
            load: None,
            status: None,
            zoom: ZOOM_DEFAULT,
            finds: Vec::new(),
            find_cur: 0,
            needle: String::new(),
            found_in: 0,
            show_find: false,
            redirects: 0,
            visited: None,
            old_images: Vec::new(),
        }
    }

    /// The generation of the load in progress, if any.
    pub fn generation(&self) -> Option<u64> {
        self.load.as_ref().map(|l| l.generation)
    }

    pub fn loading(&self) -> bool {
        self.load.is_some()
    }

    /// What the address bar shows for this tab: the page, or the page being opened.
    pub fn address(&self) -> &str {
        let u = self.load.as_ref().filter(|l| l.generation != self.part).map_or(self.url.as_str(), |l| l.url.as_str());
        if pages::is_own(u) { "" } else { u }
    }

    /// Milliseconds until the next timer of the page, if it has one.
    pub fn next_timer(&self) -> Option<f64> {
        self.page.as_ref()?.next_timer()
    }

    /// Runs the page's due timers, and tells what the page has to say. Returns where it wants to go.
    pub fn listen(&mut self) -> Option<Go> {
        let page = self.page.as_mut()?;
        page.tick();
        if let Some(a) = page.take_alert() {
            rt::println!("browser: alert: {}", a);
            self.alert = Some(a);
        }
        if let Some(t) = page.title().filter(|t| *t != self.title) {
            self.title = t;
        }
        // The addresses that a script leaves behind come before where it goes.
        let go = page.take_go();
        let travel = page.take_travel();
        self.follow();
        if let Some(by) = travel {
            // From its own first or last address, where the next step leads out of the page.
            let own = if by < 0 { self.older as i32 - self.back.len() as i32 } else { self.fwd.len() as i32 - self.newer as i32 };
            if let Some(page) = self.page.as_mut().filter(|_| own != 0) {
                page.go(own);
                self.follow();
            }
        }
        go.or_else(|| {
            // To the page before or after this one: more than one step is not taken.
            let back = travel? < 0;
            let url = if back { self.back.last() } else { self.fwd.last() }?.clone();
            let ask = Ask { nav: Some(if back { Nav::Back } else { Nav::Forward }), ..Ask::default() };
            Some(Go { url, ask, new_tab: false })
        })
    }

    /// Takes over the addresses that the page has now: scripts can add some without a new page.
    fn follow(&mut self) {
        let Some((entries, at, added)) = self.page.as_mut().and_then(Page::take_entries) else { return };
        if added {
            self.newer = 0;
        }
        self.back.truncate(self.older);
        self.back.extend_from_slice(&entries[..at]);
        self.fwd.truncate(self.newer);
        self.fwd.extend(entries[at + 1..].iter().rev().cloned());
        self.url = entries[at].clone();
        if added && self.is_web() {
            self.visited = Some((self.url.clone(), self.title.clone()));
        }
    }

    /// Goes one step through the addresses of this page. False if the next one is another page.
    fn step(&mut self, nav: Nav) -> bool {
        let by = match nav {
            Nav::Back if self.back.len() > self.older => -1,
            Nav::Forward if self.fwd.len() > self.newer => 1,
            _ => return false,
        };
        let Some(page) = &mut self.page else { return false };
        page.go(by);
        self.follow();
        true
    }

    /// Start loading `url` (the user asked); the current page stays until
    /// the new one is ready.
    pub fn navigate(&mut self, pool: &Pool, url: &str, nav: Nav, ask: Ask) {
        self.redirects = 0;
        let nav = ask.nav.unwrap_or(nav);
        if self.step(nav) {
            if self.generation() != Some(self.part) {
                self.drop_load(pool);
            }
            return;
        }
        self.start_load(pool, url, nav, ask);
    }

    fn start_load(&mut self, pool: &Pool, url: &str, nav: Nav, ask: Ask) {
        self.drop_load(pool);
        self.status = None;
        let url = if url.is_empty() { HOME } else { url };
        if pages::is_own(url) {
            self.leave(pool);
            self.title = pages::own_title(url).to_string();
            self.arrive(url, Security::Local, nav);
            return;
        }
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        self.load = Some(Load { generation, url: url.to_string(), nav, page: None, scripts_due: 0, scripts: HashMap::new() });
        pool.begin(generation);
        pool.submit(generation, Job::Document(url.to_string(), ask));
    }

    /// Lets go of the load in progress. The page that is shown keeps what it has.
    fn drop_load(&mut self, pool: &Pool) -> Option<Load> {
        let l = self.load.take()?;
        if l.generation == self.part && self.page.is_some() {
            pool.stop(l.generation);
        } else {
            pool.cancel(l.generation);
        }
        Some(l)
    }

    /// Stop the page being loaded (the current page stays).
    pub fn stop(&mut self, pool: &Pool) {
        if let Some(l) = self.drop_load(pool) {
            rt::println!("browser: stopped {}", l.url);
            self.status = Some(tr("Stopped").to_string());
        }
    }

    /// Lets go of the page and of everything on its way to it.
    fn leave(&mut self, pool: &Pool) {
        pool.cancel(self.part);
        self.page = None;
        self.old_images.extend(self.tiles.drain(..).map(|t| t.image));
        self.clear_find();
        self.hover_link = None;
        self.alert = None;
        self.shown += 1;
    }

    /// The tab closes: returns the pictures that are not needed any more.
    pub fn close(mut self, pool: &Pool) -> Vec<ImageId> {
        self.drop_load(pool);
        self.leave(pool);
        self.old_images
    }

    /// Moves through the history to a page that shows now.
    fn arrive(&mut self, url: &str, sec: Security, nav: Nav) {
        self.sec = sec;
        let old = std::mem::replace(&mut self.url, url.to_string());
        match nav {
            Nav::Push if !old.is_empty() => {
                self.back.push(old);
                self.fwd.clear();
            }
            Nav::Back => {
                self.back.pop();
                self.fwd.push(old);
            }
            Nav::Forward => {
                self.fwd.pop();
                self.back.push(old);
            }
            _ => {}
        }
        (self.older, self.newer) = (self.back.len(), self.fwd.len());
    }

    /// Shows a page: runs its scripts with the texts fetched for it, and follows a script's
    /// redirect.
    fn put(&mut self, pool: &Pool, mut page: Page, doc: &pages::Doc, l: &Load) {
        self.leave(pool);
        self.part = l.generation;
        self.arrive(&doc.url, doc.sec, l.nav);
        page.wishes = Some(pool.wishes(l.generation, &doc.url));
        page.run_scripts(&l.scripts);
        self.title = page.title().unwrap_or_else(|| doc.url.clone());
        if doc.ok && self.is_web() {
            self.visited = Some((doc.url.clone(), self.title.clone()));
        }
        self.page = Some(page);
    }

    /// A page that navigates while loading (a redirect by script) goes on.
    fn redirect(&mut self, pool: &Pool) {
        let Some(go) = self.listen().filter(|g| g.url != self.url) else { return };
        if self.redirects >= MAX_REDIRECTS {
            rt::println!("browser: too many script redirects, stopped at {}", self.url);
            return;
        }
        self.redirects += 1;
        rt::println!("browser: script navigates to {}", go.url);
        self.start_load(pool, &go.url, go.ask.nav.unwrap_or(Nav::Replace), go.ask);
    }

    /// A result of this tab's load (the caller matched its generation).
    pub fn accept(&mut self, pool: &Pool, d: Done, wake: impl Fn() + Send + Sync + 'static) {
        let Some(mut l) = self.load.take() else { return };
        match d {
            Done::Document(FetchOutcome::Download { url, saved }) => {
                // Not a page: the current one stays.
                pool.cancel(l.generation);
                self.status = Some(match saved {
                    Ok((path, n)) => {
                        rt::println!("browser: downloaded {} ({} bytes)", path, n);
                        let name = path.rsplit('/').next().unwrap_or(&path);
                        let _ = rt::win::notify(tr("Download complete"), name, "files /home/Downloads");
                        format!("{} {}", tr("Downloaded"), path)
                    }
                    Err(e) => {
                        rt::println!("browser: download of {} failed: {}", url, abi::err::name(e));
                        format!("{}: {}", tr("Download failed"), abi::err::name(e))
                    }
                });
                return;
            }
            Done::Document(outcome) => {
                let doc = pages::from_outcome(outcome);
                let page = Page::new(&doc.html, &doc.url, self.view, pool.provider(l.generation, &doc.url), wake);
                for url in page.script_sources().into_iter().take(MAX_SCRIPTS) {
                    l.scripts_due += 1;
                    pool.submit(l.generation, Job::Script(url, doc.url.clone()));
                }
                l.page = Some((page, doc));
            }
            Done::Script(url, text) => {
                l.scripts_due = l.scripts_due.saturating_sub(1);
                if let Some(t) = text {
                    l.scripts.insert(url, t);
                }
            }
        }
        if l.scripts_due == 0
            && let Some((page, doc)) = l.page.take()
        {
            self.put(pool, page, &doc, &l);
            self.load = Some(l);
            self.redirect(pool);
        } else {
            self.load = Some(l);
        }
    }

    /// Hands the page what came for its scripts. The load is over once the page shows and
    /// everything it needs came.
    pub fn settle(&mut self, pool: &Pool) {
        net::save();
        // Asked first: what comes meanwhile is heard of the next time.
        let due = pool.is_due(self.part);
        let answers = pool.take_answers(self.part);
        let more = !answers.is_empty();
        if let Some(page) = &mut self.page {
            answers.into_iter().for_each(|a| page.answer(a));
        }
        if due || self.load.as_ref().is_none_or(|l| l.generation != self.part) {
            return;
        }
        if more {
            // An answer may have led to more, and that may even be here already.
            pool.wake();
        } else {
            self.load = None;
            rt::println!("browser: page complete");
        }
    }

    /// Whether it shows a screen of the Browser.
    pub fn is_own(&self) -> bool {
        pages::is_own(&self.url)
    }

    /// Whether it shows a page from the web, that can be bookmarked.
    pub fn is_web(&self) -> bool {
        self.url.starts_with("http://") || self.url.starts_with("https://")
    }

    /// The zoom factor.
    pub fn zoom(&self) -> f32 {
        ZOOMS[self.zoom] as f32 / 100.0
    }

    /// The zoom in percent.
    pub fn zoom_percent(&self) -> u32 {
        ZOOMS[self.zoom]
    }

    /// One zoom step in (`+1`) or out (`-1`).
    pub fn zoom_by(&mut self, step: i32) {
        self.zoom = (self.zoom as i32 + step).clamp(0, ZOOMS.len() as i32 - 1) as usize;
        rt::println!("browser: zoom {}%", self.zoom_percent());
    }

    pub fn zoom_reset(&mut self) {
        self.zoom = ZOOM_DEFAULT;
        rt::println!("browser: zoom {}%", self.zoom_percent());
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn show(t: &mut Tab, pool: &Pool, url: &str, html: &str) {
        let page = FetchOutcome::Page { url: url.into(), html: html.into(), sec: Security::Plain, google_fallback: false };
        t.accept(pool, Done::Document(page), || {});
        let began = Instant::now();
        loop {
            // Files of the page, as the Browser takes them.
            for (g, d) in pool.take_done() {
                if t.generation() == Some(g) && matches!(d, Done::Script(..)) {
                    t.accept(pool, d, || {});
                }
            }
            t.settle(pool);
            t.listen();
            if !t.loading() {
                return;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "the page never gets complete");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn go(t: &mut Tab, pool: &Pool, url: &str, nav: Nav, html: &str) {
        t.navigate(pool, url, nav, Ask::default());
        show(t, pool, url, html);
    }

    fn run(t: &mut Tab, code: &str) -> Option<Go> {
        t.page.as_mut().unwrap().run(code);
        t.listen()
    }

    const PAGE: &str = "<title>P</title><script>onpopstate = () => { document.title = 'at ' + location.pathname }</script>";

    #[test]
    fn a_page_is_complete_with_the_scripts_of_its_scripts() {
        let (pool, mut t) = (Pool::new(|| {}), Tab::new());
        let html = "<script>const s = document.createElement('script'); s.src = 'data:text/javascript,import(\"data:text/javascript,document.title=1%2B1\")'; document.head.append(s)</script>";
        go(&mut t, &pool, "http://a.b/", Nav::Push, html);
        assert_eq!(t.title, "2");
    }

    #[test]
    fn the_history_has_the_addresses_of_scripts() {
        let (pool, mut t) = (Pool::new(|| {}), Tab::new());
        go(&mut t, &pool, "http://a.b/first", Nav::Push, PAGE);
        go(&mut t, &pool, "http://a.b/app", Nav::Push, PAGE);
        assert!(run(&mut t, "history.pushState(1, '', '/app/1'); history.pushState(2, '', '/app/2')").is_none());
        let state = |t: &Tab| (t.back.join(" "), t.url.clone(), t.fwd.join(" "));
        let want = |back: &str, url: &str, fwd: &str| (back.to_string(), url.to_string(), fwd.to_string());
        assert_eq!(state(&t), want("http://a.b/first http://a.b/app http://a.b/app/1", "http://a.b/app/2", ""));
        // Back and forward stay in the page as long as they can.
        for _ in 0..2 {
            t.navigate(&pool, "", Nav::Back, Ask::default());
            assert!(!t.loading());
        }
        assert_eq!(state(&t), want("http://a.b/first", "http://a.b/app", "http://a.b/app/2 http://a.b/app/1"));
        t.navigate(&pool, "", Nav::Forward, Ask::default());
        std::thread::sleep(Duration::from_millis(5));
        t.listen();
        assert_eq!((t.url.as_str(), t.title.as_str()), ("http://a.b/app/1", "at /app/1"));
        // A script may go back to the page before.
        let g = run(&mut t, "history.go(-9)").expect("the page before");
        assert_eq!((g.url.as_str(), g.ask.nav), ("http://a.b/first", Some(Nav::Back)));
        assert_eq!(t.url, "http://a.b/app");
        go(&mut t, &pool, "http://a.b/first", Nav::Back, PAGE);
        assert_eq!(state(&t), want("", "http://a.b/first", "http://a.b/app/2 http://a.b/app/1 http://a.b/app"));
        // A new address forgets what came after.
        run(&mut t, "history.pushState(1, '', '/x')");
        assert_eq!(state(&t), want("http://a.b/first", "http://a.b/x", ""));
        run(&mut t, "history.replaceState(1, '', '/y')");
        assert_eq!(state(&t), want("http://a.b/first", "http://a.b/y", ""));
    }

    #[test]
    fn answers_do_not_reach_a_page_that_was_left() {
        let (pool, mut t) = (Pool::new(|| {}), Tab::new());
        go(&mut t, &pool, "http://a.b/", Nav::Push, PAGE);
        let old = t.part;
        run(&mut t, "for (let i = 0; i < 50; i++) fetch('data:text/plain,x').then(() => { document.title = 'came' })");
        t.navigate(&pool, HOME, Nav::Push, Ask::default());
        std::thread::sleep(Duration::from_millis(50));
        t.settle(&pool);
        assert!(t.page.is_none() && pool.take_answers(old).is_empty());
        // While another page is on its way, the one that is shown goes on.
        go(&mut t, &pool, "http://a.b/", Nav::Push, PAGE);
        t.navigate(&pool, "http://a.b/slow", Nav::Push, Ask::default());
        run(&mut t, "fetch('data:text/plain,x').then(r => r.text()).then(x => { document.title = x })");
        let began = Instant::now();
        while t.title != "x" {
            assert!(began.elapsed() < Duration::from_secs(20), "{}", t.title);
            t.settle(&pool);
            t.listen();
        }
        t.stop(&pool);
    }
}
