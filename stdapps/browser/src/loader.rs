//! Loader threads: documents, scripts, style sheets, fonts and images are fetched (and images
//! decoded) away from the UI thread, so the window keeps answering while a page loads. Every job
//! carries the generation of the page it belongs to (each load of each tab has its own); the UI
//! thread hands results to the tab with that generation, and [`Pool::cancel`] drops the jobs of a
//! page nobody wants any more.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};

use crate::net::{self, Ask, FetchOutcome, Fetched};

/// Loader threads, and the stack each gets (TLS handshakes and image
/// decoding need more than the default).
const WORKERS: usize = 6;
const STACK: usize = 2 << 20;
/// External scripts fetched for one page at most.
pub const MAX_SCRIPTS: usize = 64;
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
}

struct Shared {
    queue: Mutex<Queue>,
    done: Mutex<Vec<(u64, Done)>>,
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
        let shared = Arc::new(Shared { queue: Mutex::default(), done: Mutex::default(), work: Condvar::new(), wake: Box::new(wake) });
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
        gone.into_iter().for_each(refuse);
    }

    /// Whether the page still waits for something.
    pub fn is_due(&self, generation: u64) -> bool {
        lock(&self.shared.queue).counts.iter().any(|c| c.generation == generation && c.due > 0)
    }

    /// Results finished since the last call.
    pub fn take_done(&self) -> Vec<(u64, Done)> {
        std::mem::take(&mut *lock(&self.shared.done))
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
            match q.counts.iter_mut().find(|c| c.generation == generation && c.asked < MAX_FILES) {
                Some(c) => {
                    c.asked += 1;
                    c.due += 1;
                    q.jobs.push_back((generation, job));
                    None
                }
                None => Some(job),
            }
        };
        match refused {
            Some(job) => refuse(job),
            None => self.work.notify_one(),
        }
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

fn worker(s: &Shared) {
    loop {
        let mut q = lock(&s.queue);
        let (generation, job) = loop {
            match q.jobs.pop_front() {
                Some(j) => break j,
                None => q = s.work.wait(q).unwrap_or_else(PoisonError::into_inner),
            }
        };
        drop(q);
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
        };
        if let Some(done) = done {
            lock(&s.done).push((generation, done));
        }
        if let Some(c) = lock(&s.queue).counts.iter_mut().find(|c| c.generation == generation) {
            c.due = c.due.saturating_sub(1);
        }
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

fn part(s: &Shared, generation: u64, p: Part) {
    let Some(got) = fetch(&p.url, &p.page, "text/css,image/png,image/*;q=0.8,*/*;q=0.5") else {
        return p.to.error(p.url, "not loaded".into());
    };
    let size = pictures::ImageReader::new(std::io::Cursor::new(&got.bytes)).with_guessed_format().ok().filter(|r| r.format().is_some());
    // One full decode at a time: large images decoded at once would need many times the memory.
    let _one = size.is_some().then(|| lock(&DECODE));
    let name = if p.url.starts_with("data:") { "data: URL" } else { net::for_log(&p.url) };
    if let Some((w, h)) = size.and_then(|r| r.into_dimensions().ok()) {
        if !s.has_room(generation, u64::from(w) * u64::from(h)) {
            rt::println!("browser: image {} skipped: {}x{} is too large", name, w, h);
            return p.to.error(p.url, "too large".into());
        }
        rt::println!("browser: image {} ({}x{})", name, w, h);
    } else if got.content_type.as_deref().is_some_and(|t| t.starts_with("text/css")) {
        rt::println!("browser: style sheet {}", name);
    }
    // Images are decoded in this call.
    p.to.bytes(got.url, Bytes::from(got.bytes));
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
}
