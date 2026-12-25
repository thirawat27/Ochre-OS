//! Loader threads: documents, scripts, style sheets, fonts and images are fetched (and images
//! decoded) away from the UI thread, so the window keeps answering while a page loads. Every job
//! carries the generation of the page it belongs to (each load of each tab has its own); the UI
//! thread hands results to the tab with that generation, and [`Pool::cancel`] drops the jobs of a
//! page nobody wants any more.

use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use pictures::codecs::png::{CompressionType, FilterType, PngEncoder};
use pictures::metadata::Orientation;
use pictures::{DynamicImage, ImageDecoder};
use web::fetch;

use crate::net::{self, Ask, FetchOutcome, Fetched};

/// Loader threads, and the stack each gets (TLS handshakes and image
/// decoding need more than the default).
const WORKERS: usize = 8;
/// Of these, how many may wait for answers to scripts: some servers keep them waiting for minutes.
const FOR_REQUESTS: usize = 4;
const STACK: usize = 2 << 20;
/// External scripts fetched for one page at most.
pub const MAX_SCRIPTS: usize = 256;
/// Pixels of one image, and of all images of a page, at most.
const IMAGE_PIXELS: u64 = 24_000_000;
const PAGE_PIXELS: u64 = 96_000_000;
/// Files that one page may ask for.
const MAX_FILES: u32 = 1000;

pub enum Job {
    Document(String, Ask),
    /// A script: its address, and the page it is for.
    Script(String, String),
    /// What a page needs, for the one who waits for it.
    Part(Part),
    /// What the scripts of the page at this address ask for.
    Wish(Wish, Arc<str>),
}

/// Something that scripts want, after the page has begun.
pub enum Wish {
    /// A script that was put into the page as this node.
    Script(usize, String),
    Module(String),
    Request(fetch::Request),
}

/// What came of a [`Wish`].
pub enum Answer {
    Script(usize, String, Option<String>),
    /// The address that was asked for; the one that answered, and the text.
    Module(String, Result<(String, String), String>),
    /// The number of the request, its address, and what the script gets.
    Request(u64, String, Result<fetch::Response, String>),
}

/// How the scripts of one page reach the threads.
pub trait Wishes {
    fn wish(&self, w: Wish);
    /// Nobody waits any more for the answer to this request.
    fn abort(&self, id: u64);
}

/// A style sheet, a font or an image: the address, the page, and who gets it.
pub struct Part {
    url: String,
    page: Arc<str>,
    to: Box<dyn NetHandler>,
}

pub enum Done {
    Document(FetchOutcome),
    /// A script's address and text, if it could be fetched.
    Script(String, Option<String>),
}

/// How much of a page is still on its way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Count {
    generation: u64,
    asked: u32,
    due: u32,
    pixels: u64,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<(u64, Job)>,
    counts: Vec<Count>,
    /// How many threads are busy with requests of scripts.
    requests: usize,
}

impl Queue {
    /// The next job that a thread may do.
    fn next(&mut self) -> Option<(u64, Job)> {
        let full = self.requests >= FOR_REQUESTS;
        let i = self.jobs.iter().position(|(_, j)| !(full && is_request(j)))?;
        let job = self.jobs.remove(i)?;
        self.requests += usize::from(is_request(&job.1));
        Some(job)
    }
}

/// A page is complete without the answers to these, and may ask as often as it wants.
fn is_request(j: &Job) -> bool {
    matches!(j, Job::Wish(Wish::Request(_), _))
}

struct Shared {
    queue: Mutex<Queue>,
    done: Mutex<Vec<(u64, Done)>>,
    answers: Mutex<Vec<(u64, Answer)>>,
    work: Condvar,
    wake: Box<dyn Fn() + Send + Sync>,
}

/// Held while an image is decoded.
static DECODE: Mutex<()> = Mutex::new(());

/// A lock also after a thread has died with it: the lists stay whole.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Pool {
    shared: Arc<Shared>,
}

impl Pool {
    /// `wake` is called whenever something is done.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Pool {
        let shared =
            Arc::new(Shared { queue: Mutex::default(), done: Mutex::default(), answers: Mutex::default(), work: Condvar::new(), wake: Box::new(wake) });
        for _ in 0..WORKERS {
            let s = shared.clone();
            if let Err(e) = std::thread::Builder::new().stack_size(STACK).spawn(move || worker(&s)) {
                rt::println!("browser: cannot start a loader thread: {}", e);
            }
        }
        Pool { shared }
    }

    /// Begins to count for a page; until then and after [`Pool::cancel`] its jobs are refused.
    pub fn begin(&self, generation: u64) {
        lock(&self.shared.queue).counts.push(Count { generation, ..Count::default() });
    }

    pub fn submit(&self, generation: u64, job: Job) {
        self.shared.submit(generation, job);
    }

    /// Drops the jobs of a page. Who waits for them is told.
    pub fn cancel(&self, generation: u64) {
        let gone: Vec<Job> = {
            let mut q = lock(&self.shared.queue);
            q.counts.retain(|c| c.generation != generation);
            let (gone, kept) = std::mem::take(&mut q.jobs).into_iter().partition(|(g, _)| *g == generation);
            q.jobs = kept;
            VecDeque::into_iter(gone).map(|(_, j)| j).collect()
        };
        lock(&self.shared.answers).retain(|a| a.0 != generation);
        gone.into_iter().for_each(refuse);
    }

    /// Drops what the page still waits for. It stays, and may ask for more.
    pub fn stop(&self, generation: u64) {
        let gone: Vec<Job> = {
            let mut q = lock(&self.shared.queue);
            let (gone, kept): (VecDeque<_>, _) = std::mem::take(&mut q.jobs).into_iter().partition(|(g, _)| *g == generation);
            q.jobs = kept;
            let count = gone.iter().filter(|(_, j)| !is_request(j)).count() as u32;
            if let Some(c) = q.counts.iter_mut().find(|c| c.generation == generation) {
                c.due = c.due.saturating_sub(count);
            }
            gone.into_iter().map(|(_, j)| j).collect()
        };
        for job in gone {
            match job {
                Job::Wish(w, _) => lock(&self.shared.answers).push((generation, no_answer(w, "stopped"))),
                job => refuse(job),
            }
        }
    }

    /// Whether the page still waits for something.
    pub fn is_due(&self, generation: u64) -> bool {
        lock(&self.shared.queue).counts.iter().any(|c| c.generation == generation && c.due > 0)
    }

    /// Has the page looked at again, as if something was done.
    pub fn wake(&self) {
        (self.shared.wake)();
    }

    /// Results finished since the last call.
    pub fn take_done(&self) -> Vec<(u64, Done)> {
        std::mem::take(&mut *lock(&self.shared.done))
    }

    /// What came for the scripts of a page since the last call.
    pub fn take_answers(&self, generation: u64) -> Vec<Answer> {
        let mut all = lock(&self.shared.answers);
        let (mine, others) = std::mem::take(&mut *all).into_iter().partition(|a| a.0 == generation);
        *all = others;
        Vec::into_iter(mine).map(|a| a.1).collect()
    }

    /// Fetches what the scripts of this generation's page want.
    pub fn wishes(&self, generation: u64, page: &str) -> Box<dyn Wishes> {
        Box::new(Fetcher { shared: self.shared.clone(), generation, page: page.into() })
    }

    /// Fetches what the page of this generation needs.
    pub fn provider(&self, generation: u64, page: &str) -> Arc<dyn NetProvider> {
        Arc::new(Fetcher { shared: self.shared.clone(), generation, page: page.into() })
    }

    #[cfg(test)]
    pub fn wait(&self, generation: u64) {
        while self.is_due(generation) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

fn refuse(job: Job) {
    if let Job::Part(p) = job {
        p.to.error(p.url, "not wanted any more".into());
    }
}

impl Shared {
    fn submit(&self, generation: u64, job: Job) {
        let refused = {
            let mut q = lock(&self.queue);
            let free = is_request(&job);
            match q.counts.iter_mut().find(|c| c.generation == generation && (free || c.asked < MAX_FILES)) {
                Some(c) => {
                    c.asked += u32::from(!free);
                    c.due += u32::from(!free);
                    q.jobs.push_back((generation, job));
                    None
                }
                None => Some(job),
            }
        };
        match refused {
            // A page that is gone hears nothing; one with too many files hears that this one failed.
            Some(Job::Wish(w, _)) if self.is_wanted(generation) => {
                lock(&self.answers).push((generation, no_answer(w, "too many files")));
                (self.wake)();
            }
            Some(job) => refuse(job),
            None => self.work.notify_one(),
        }
    }

    fn is_wanted(&self, generation: u64) -> bool {
        lock(&self.queue).counts.iter().any(|c| c.generation == generation)
    }

    /// Whether the page may have an image this large, besides those it has.
    fn has_room(&self, generation: u64, pixels: u64) -> bool {
        let mut q = lock(&self.queue);
        let Some(c) = q.counts.iter_mut().find(|c| c.generation == generation) else { return false };
        let fits = pixels <= IMAGE_PIXELS && c.pixels + pixels <= PAGE_PIXELS;
        c.pixels += if fits { pixels } else { 0 };
        fits
    }
}

fn no_answer(w: Wish, why: &str) -> Answer {
    match w {
        Wish::Script(node, url) => Answer::Script(node, url, None),
        Wish::Module(url) => Answer::Module(url, Err(why.into())),
        Wish::Request(r) => Answer::Request(r.id, r.url, Err(why.into())),
    }
}

struct Fetcher {
    shared: Arc<Shared>,
    generation: u64,
    page: Arc<str>,
}

impl NetProvider for Fetcher {
    fn fetch(&self, _: usize, request: Request, to: Box<dyn NetHandler>) {
        self.shared.submit(self.generation, Job::Part(Part { url: request.url.to_string(), page: self.page.clone(), to }));
    }
}

impl Wishes for Fetcher {
    fn wish(&self, w: Wish) {
        self.shared.submit(self.generation, Job::Wish(w, self.page.clone()));
    }

    fn abort(&self, id: u64) {
        lock(&self.shared.queue).jobs.retain(|(g, j)| *g != self.generation || !matches!(j, Job::Wish(Wish::Request(r), _) if r.id == id));
    }
}

fn worker(s: &Shared) {
    loop {
        let mut q = lock(&s.queue);
        let (generation, job) = loop {
            match q.next() {
                Some(j) => break j,
                None => q = s.work.wait(q).unwrap_or_else(PoisonError::into_inner),
            }
        };
        drop(q);
        let is_request = is_request(&job);
        let done = match job {
            Job::Document(url, ask) => Some(Done::Document(net::fetch_document(&url, &ask))),
            Job::Script(url, page) => {
                let text = fetch(&url, &page, "*/*").map(|f| f.text());
                Some(Done::Script(url, text))
            }
            Job::Part(p) => {
                part(s, generation, p);
                None
            }
            Job::Wish(w, page) => {
                let a = grant(s, generation, w, &page);
                // Nobody is there to take it once the page is gone.
                let mut answers = lock(&s.answers);
                if s.is_wanted(generation) {
                    answers.push((generation, a));
                }
                None
            }
        };
        if let Some(done) = done {
            lock(&s.done).push((generation, done));
        }
        let mut q = lock(&s.queue);
        if is_request {
            q.requests -= 1;
            // One that had to wait for this may be next, and another thread sleeps.
            s.work.notify_one();
        } else if let Some(c) = q.counts.iter_mut().find(|c| c.generation == generation) {
            c.due = c.due.saturating_sub(1);
        }
        drop(q);
        (s.wake)();
    }
}

/// A file of a page: over the network, in the address itself, or beside a page that is a file.
fn fetch(url: &str, page: &str, accept: &str) -> Option<Fetched> {
    let bytes = if let Some((_, bytes)) = web::data_url(url) {
        bytes
    } else if let Some(path) = url.strip_prefix("file://").or(url.starts_with('/').then_some(url)) {
        // The network must not reach the files of the user.
        if page.starts_with("http") {
            return None;
        }
        rt::fs::read(path.split(['?', '#']).next()?).ok()?
    } else {
        return net::fetch_resource(url, page, accept).ok();
    };
    Some(Fetched { url: url.to_string(), content_type: None, bytes })
}

/// Fetches what a script wants.
fn grant(s: &Shared, generation: u64, w: Wish, page: &str) -> Answer {
    // The rules may need several messages: none is sent for a page that is gone.
    let mut send = |m: &fetch::Message| if s.is_wanted(generation) { net::send(m, page) } else { Err("the page is gone".into()) };
    match w {
        Wish::Script(node, url) => {
            let text = fetch(&url, page, "*/*").map(|f| f.text());
            Answer::Script(node, url, text)
        }
        Wish::Module(url) => {
            let got = module(&url, page, &mut send);
            Answer::Module(url, got)
        }
        Wish::Request(r) => {
            let got = fetch::run(&r, page, &mut send);
            Answer::Request(r.id, r.url, got)
        }
    }
}

/// A module: where it came from in the end, and its text. Those of other sites need their consent.
fn module(url: &str, page: &str, send: &mut dyn FnMut(&fetch::Message) -> Result<fetch::Answer, String>) -> Result<(String, String), String> {
    if !url.starts_with("http") {
        return fetch(url, page, "*/*").map(|f| (f.url.clone(), f.text())).ok_or_else(|| "cannot be read".into());
    }
    let r = fetch::run(&fetch::Request { method: "GET".into(), url: url.into(), ..Default::default() }, page, send)?;
    if !(200..300).contains(&r.status) {
        return Err(format!("status {}", r.status));
    }
    let kind = r.headers.iter().find(|h| h.0 == "content-type").map_or("", |h| h.1.as_str()).to_ascii_lowercase();
    if !(kind.contains("javascript") || kind.contains("ecmascript")) {
        return Err(format!("the type '{kind}' is not one of a script"));
    }
    // Modules are always UTF-8.
    Ok((r.url, String::from_utf8_lossy(&r.body).into_owned()))
}

/// A picture that is stored turned or mirrored, as cameras do, the way it is meant to be seen: its
/// size and a new file. The layout engine does not look at the orientation.
fn turned(mut d: impl ImageDecoder) -> Option<((u32, u32), Vec<u8>)> {
    let way = d.orientation().ok().filter(|o| *o != Orientation::NoTransforms)?;
    let mut picture = DynamicImage::from_decoder(d).ok()?;
    picture.apply_orientation(way);
    let mut file = Vec::new();
    picture.write_with_encoder(PngEncoder::new_with_quality(&mut file, CompressionType::Uncompressed, FilterType::NoFilter)).ok()?;
    Some(((picture.width(), picture.height()), file))
}

fn part(s: &Shared, generation: u64, p: Part) {
    let Some(got) = fetch(&p.url, &p.page, "text/css,image/png,image/*;q=0.8,*/*;q=0.5") else {
        return p.to.error(p.url, "not loaded".into());
    };
    let mut bytes = Bytes::from(got.bytes);
    let decoder = pictures::ImageReader::new(Cursor::new(bytes.clone())).with_guessed_format().ok().and_then(|r| r.into_decoder().ok());
    // One full decode at a time: large images decoded at once would need many times the memory.
    let _one = decoder.is_some().then(|| lock(&DECODE));
    let name = if p.url.starts_with("data:") { "data: URL" } else { net::for_log(&p.url) };
    if let Some(d) = decoder {
        let (mut w, mut h) = d.dimensions();
        if !s.has_room(generation, u64::from(w) * u64::from(h)) {
            rt::println!("browser: image {} skipped: {}x{} is too large", name, w, h);
            return p.to.error(p.url, "too large".into());
        }
        if let Some((size, file)) = turned(d) {
            ((w, h), bytes) = (size, file.into());
        }
        rt::println!("browser: image {} ({}x{})", name, w, h);
    } else if got.content_type.as_deref().is_some_and(|t| t.starts_with("text/css")) {
        rt::println!("browser: style sheet {}", name);
    }
    // Images are decoded in this call.
    p.to.bytes(got.url, bytes);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct Counts(Arc<AtomicUsize>, Arc<AtomicUsize>);

    impl NetHandler for Counts {
        fn bytes(self: Box<Self>, _: String, _: Bytes) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }

        fn error(self: Box<Self>, _: String, _: String) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn everyone_who_asks_gets_an_answer_also_when_cancelled() {
        let pool = Pool::new(|| {});
        let (ok, no) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let ask = |g: u64| {
            let p = pool.provider(g, "file:///x");
            for i in 0..100 {
                let r = Request::get(format!("data:text/css,a{i}{{}}").parse().unwrap());
                p.fetch(0, r, Box::new(Counts(ok.clone(), no.clone())));
            }
        };
        ask(7);
        assert_eq!(no.load(Ordering::SeqCst), 100, "a page that has not begun gets nothing");
        pool.begin(7);
        ask(7);
        pool.wait(7);
        assert_eq!(ok.load(Ordering::SeqCst), 100);
        pool.begin(8);
        ask(8);
        pool.cancel(8);
        ask(8);
        let all = || ok.load(Ordering::SeqCst) + no.load(Ordering::SeqCst);
        for _ in 0..1000 {
            if all() == 400 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(all(), 400);
    }

    #[test]
    fn a_page_has_a_limit_for_its_images() {
        let pool = Pool::new(|| {});
        pool.begin(1);
        assert!(!pool.shared.has_room(1, IMAGE_PIXELS + 1));
        for _ in 0..4 {
            assert!(pool.shared.has_room(1, IMAGE_PIXELS));
        }
        assert!(!pool.shared.has_room(1, IMAGE_PIXELS));
        assert!(!pool.shared.has_room(2, 1), "a page that is gone");
    }

    #[test]
    fn every_wish_of_a_page_is_answered() {
        let pool = Pool::new(|| {});
        let wishes = pool.wishes(1, "http://a.test/");
        let files = MAX_FILES as usize;
        let ask = || (0..files + 5).for_each(|i| wishes.wish(Wish::Script(i, "data:text/javascript,1".into())));
        ask();
        assert!(!pool.is_due(1) && pool.take_answers(1).is_empty(), "a page that has not begun gets nothing");
        pool.begin(1);
        ask();
        pool.wait(1);
        let all = pool.take_answers(1);
        let loaded = all.iter().filter(|a| matches!(a, Answer::Script(_, _, Some(_)))).count();
        assert_eq!((all.len(), loaded), (files + 5, files));
        // Requests may go on for ever, and nothing waits for them.
        let request = |id| Wish::Request(fetch::Request { id, method: "GET".into(), url: "data:,x".into(), ..Default::default() });
        (0..50).for_each(|id| wishes.wish(request(id)));
        assert!(!pool.is_due(1));
        let mut got = 0;
        while got < 50 {
            got += pool.take_answers(1).len();
            std::thread::yield_now();
        }
        pool.cancel(1);
        wishes.wish(request(1));
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(pool.take_answers(1).is_empty() && lock(&pool.shared.queue).requests == 0);
    }

    #[test]
    fn what_is_dropped_is_known() {
        // Without threads the jobs stay where they are.
        let shared = Shared { queue: Mutex::default(), done: Mutex::default(), answers: Mutex::default(), work: Condvar::new(), wake: Box::new(|| {}) };
        let pool = Pool { shared: Arc::new(shared) };
        pool.begin(1);
        let wishes = pool.wishes(1, "http://a.test/");
        let request = |id| Wish::Request(fetch::Request { id, ..Default::default() });
        (1..=6).for_each(|id| wishes.wish(request(id)));
        wishes.wish(Wish::Module("http://a.test/m.js".into()));
        wishes.abort(2);
        // Some threads are kept free for the page itself.
        let mut q = lock(&pool.shared.queue);
        let ids: Vec<_> = (0..6).filter_map(|_| q.next()).map(|(_, j)| if let Job::Wish(Wish::Request(r), _) = j { r.id } else { 0 }).collect();
        drop(q);
        assert_eq!(ids, [1, 3, 4, 5, 0]);
        wishes.wish(Wish::Script(1, "http://a.test/s.js".into()));
        pool.stop(1);
        let left = pool.take_answers(1);
        assert!(matches!(&left[..], [Answer::Request(6, _, Err(_)), Answer::Script(1, _, None)]));
        assert_eq!(lock(&pool.shared.queue).counts[0].due, 1, "the module is with a thread");
    }

    #[test]
    fn modules_are_scripts_with_consent() {
        let got = |url: &str, headers: &[(&str, &str)], status| {
            let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            let a = fetch::Answer { status, headers, body: b"1".to_vec(), ..Default::default() };
            module(url, "https://a.test/", &mut |_| Ok(a.clone())).is_ok()
        };
        let js = ("Content-Type", "text/javascript; charset=utf-8");
        assert!(got("https://a.test/m.js", &[js], 200));
        assert!(!got("https://a.test/m.js", &[js], 404) && !got("https://a.test/m.js", &[("Content-Type", "text/html")], 200));
        assert!(!got("https://b.test/m.js", &[js], 200) && got("https://b.test/m.js", &[js, ("Access-Control-Allow-Origin", "*")], 200));
        assert!(!got("file:///home/x.js", &[], 200) && !got("/home/x.js", &[], 200));
    }

    /// `/photo.jpg` of `tests/fixtures/http_server.py`: 48x32, to be turned to the right.
    const PHOTO: &str = "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/4QAiRXhpZgAATU0AKgAAAAgAAQESAAMAAAABAAYAAAAAAAD/2wBDAAUDBAQEAwUEBAQFBQUGBwwIBwcHBw8LCwkMEQ8SEhEPERETFhwXExQaFRERGCEYGh0dHx8fExciJCIeJBweHx7/2wBDAQUFBQcGBw4ICA4eFBEUHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh7/wgARCAAgADADASIAAhEBAxEB/8QAGgAAAgMBAQAAAAAAAAAAAAAABQYBAgMABP/EABgBAAMBAQAAAAAAAAAAAAAAAAMEBQAG/9oADAMBAAIQAxAAAAHErzRLyOGc0m8C05Xbba2hCK8sP1JJwNcFleZae//EAB0QAAEFAAMBAAAAAAAAAAAAAAQAAQUQFAMVNBH/2gAIAQEAAQUCAE1LqEcDm4rganPI9MoGpzyPTIAvKu3Rx2niXyv/xAAgEQAABQQDAQAAAAAAAAAAAAACAwQFEQABEyEGMVGB/9oACAEDAQE/AW9vTnJwjGHf32rtVj12ArVomnXjwUpOYkUx3NN7gnJThAMW/vtWdgp1+cvYYi9O/ICjyMJFu+6//8QAIBEAAAYBBQEAAAAAAAAAAAAAAQIDBAURABITQVFh8P/aAAgBAgEBPwGcnHzV8dJI9FCuA6DzImUUPH7642axDGcoKymg4ZOQb50+OqkSyjXIdB7kXFKljthYKNd/VjKMOmprU4z/xAAkEAAABAMJAQAAAAAAAAAAAAABAhESACDBAxATIzI0QXKBov/aAAgBAQAGPwI+YxqcLG4+IA+K5RTTJbeVuL3oMlt5W4vegyHy3uTlI2/3AEwmoK6pP//EACEQAAEDAgcBAAAAAAAAAAAAAGEAEBEBQSAhUaHR8PEx/9oACAEBAAE/IeUKmSF09IGryWqQ001wdsaK7NXZ+2NH22tcIVEgrp4RNXmtUFoN/9oADAMBAAIAAwAAABCPTotub//EABwRAQACAwEBAQAAAAAAAAAAAAERMQAhQVFhcf/aAAgBAwEBPxCegplkUjjFYKrydsHXduwD3FKBRCf0gK8ebnI6AmSFaeEVl8oaIY1MTGxB+13FSPZIg8De3rQVLX//xAAfEQEAAQMEAwAAAAAAAAAAAAABEQAhMUFRcaGRsfD/2gAIAQIBAT8QwXwJcs3U5XWhs6BYJ2LAdVEMLhPTM+eqwXwYcE2Q5HSg0aQuPEyS96NsbA1d+Puf/8QAHxAAAgIABwEAAAAAAAAAAAAAAREQQQAgIVGx8PEx/9oACAEBAAE/EO2ANiXKBpNaVkbb1GssoohHsgh1V8yFEAhqMCWcO2ANzfCBpNbVASTxggEI41rj/9k=";

    struct Keeps(Arc<Mutex<Vec<u8>>>);

    impl NetHandler for Keeps {
        fn bytes(self: Box<Self>, _: String, b: Bytes) {
            *lock(&self.0) = b.to_vec();
        }
    }

    #[test]
    fn photos_are_turned_the_way_they_were_taken() {
        let stored = web::data_url(PHOTO).unwrap().1;
        let want = pictures::load_from_memory(&stored).unwrap();
        assert_eq!((want.width(), want.height()), (48, 32));
        let pool = Pool::new(|| {});
        pool.begin(1);
        let got = Arc::new(Mutex::default());
        pool.provider(1, "file:///x").fetch(0, Request::get(PHOTO.parse().unwrap()), Box::new(Keeps(got.clone())));
        pool.wait(1);
        let seen = pictures::load_from_memory(&lock(&got)).unwrap();
        assert_eq!((seen.width(), seen.height()), (32, 48));
        assert_eq!(seen.to_rgb8(), want.rotate90().to_rgb8());
        // One that is stored upright goes on as it is.
        let mut upright = stored.clone();
        assert_eq!(std::mem::replace(&mut upright[49], 1), 6, "the orientation");
        let reader = |b| pictures::ImageReader::new(Cursor::new(b)).with_guessed_format().unwrap().into_decoder().unwrap();
        assert!(turned(reader(stored)).is_some() && turned(reader(upright)).is_none());
    }
}
