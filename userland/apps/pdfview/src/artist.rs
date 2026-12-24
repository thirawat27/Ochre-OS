//! The thread that reads a document and draws its pages, one after the other. Each document has its
//! own: a page that takes long only holds up the others of the same document.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::Builder;

use alovira::Picture;
use hayro::RenderCache;
use hayro::vello_cpu::peniko::ImageAlphaType;

use crate::document::{Document, Facts, Part, Wrong, load};

/// Room for drawings inside of drawings.
pub const STACK: usize = 32 << 20;
/// After so many pictures, everything is forgotten that hayro kept for the next one. It never does
/// that by itself.
const FORGET_AFTER: usize = 60;

pub enum News {
    Read(Result<Facts, Wrong>),
    /// A picture of a part, unless there cannot be one, and whether something is missing on it.
    Drawn(Part, Option<Picture>, bool),
}

#[derive(Default)]
struct Asked {
    parts: Vec<Part>,
    stop: bool,
}

#[derive(Default)]
struct Shared {
    asked: Mutex<Asked>,
    bell: Condvar,
}

impl Shared {
    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is to be drawn next. Waits for it; nothing when the document was closed.
    fn next(&self) -> Option<Part> {
        let mut asked = self.asked();
        loop {
            if asked.stop {
                return None;
            }
            if !asked.parts.is_empty() {
                return Some(asked.parts.remove(0));
            }
            asked = self.bell.wait(asked).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Reads and draws until it is dropped.
pub struct Artist {
    shared: Arc<Shared>,
    pub news: Receiver<News>,
}

impl Artist {
    /// `wake` is called when there are news.
    pub fn new(path: &str, password: &str, wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let (tell, news) = channel();
        let (theirs, path, password) = (shared.clone(), path.to_owned(), password.to_owned());
        Builder::new().stack_size(STACK).spawn(move || {
            work(&theirs, &path, &password, &|n| {
                let heard = Sender::send(&tell, n).is_ok();
                wake();
                heard
            });
        })?;
        Ok(Self { shared, news })
    }

    /// What is wanted now, the most important first. What was asked for before no longer counts,
    /// but the part that is being drawn is finished.
    pub fn ask(&self, parts: Vec<Part>) {
        let mut asked = self.shared.asked();
        if asked.parts != parts {
            asked.parts = parts;
            self.shared.bell.notify_one();
        }
    }
}

impl Drop for Artist {
    fn drop(&mut self) {
        self.shared.asked().stop = true;
        self.shared.bell.notify_one();
    }
}

fn work(shared: &Shared, path: &str, password: &str, tell: &dyn Fn(News) -> bool) {
    let mut document = match load(path).and_then(|data| Document::parse(data, password)) {
        Ok(d) => d,
        Err(e) => {
            tell(News::Read(Err(e)));
            return;
        }
    };
    if !tell(News::Read(Ok(document.facts()))) {
        return;
    }
    loop {
        let cache = RenderCache::new();
        for _ in 0..FORGET_AFTER {
            let Some(part) = shared.next() else { return };
            let (picture, missing) = match document.draw(&cache, part) {
                Some((map, missing)) => {
                    let rgba = map.take_rgba8(ImageAlphaType::Alpha);
                    (Some(Picture { width: part.width, height: part.height, rgba }), missing)
                }
                None => (None, false),
            };
            if !tell(News::Drawn(part, picture, missing)) {
                return;
            }
        }
        drop(cache);
        // It was read before, so it can be read again.
        if let Ok(fresh) = document.again() {
            document = fresh;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const LONG: Duration = Duration::from_secs(60);

    fn file(name: &str, data: &[u8]) -> String {
        let path = std::env::temp_dir().join(format!("pdfview-{}-{name}.pdf", std::process::id()));
        std::fs::write(&path, data).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn pages_come_in_the_order_that_was_asked_for() {
        let path = file("order", &crate::sample::three_pages());
        let a = Artist::new(&path, "", || {}).unwrap();
        let Ok(News::Read(Ok(facts))) = a.news.recv_timeout(LONG) else { panic!("not read") };
        assert_eq!(facts.pages.len(), 3);
        let part = |i: usize| Part::whole(i, facts.pages[i], 1.0);
        a.ask(vec![part(2), part(0), part(1)]);
        let got: Vec<usize> = (0..3)
            .map(|_| match a.news.recv_timeout(LONG) {
                Ok(News::Drawn(p, Some(picture), false)) => {
                    assert_eq!(picture.rgba.len(), p.pixels() * 4);
                    p.page
                }
                _ => panic!("not drawn"),
            })
            .collect();
        assert_eq!(got, [2, 0, 1]);
        // Many more than are kept, so the document is read again in between.
        for n in 0..2 * FORGET_AFTER {
            a.ask(vec![Part::whole(n % 3, facts.pages[n % 3], 0.05)]);
            assert!(matches!(a.news.recv_timeout(LONG), Ok(News::Drawn(_, Some(_), false))));
        }
        a.ask(vec![Part { page: 9, ..part(0) }]);
        assert!(matches!(a.news.recv_timeout(LONG), Ok(News::Drawn(_, None, _))));
        drop(a);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_thread_ends_with_its_document() {
        let path = file("end", &crate::sample::three_pages());
        let a = Artist::new(&path, "", || {}).unwrap();
        assert!(matches!(a.news.recv_timeout(LONG), Ok(News::Read(Ok(_)))));
        let shared = Arc::downgrade(&a.shared);
        drop(a);
        let since = std::time::Instant::now();
        while shared.strong_count() > 0 {
            assert!(since.elapsed() < LONG);
            std::thread::yield_now();
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn mistakes_are_told() {
        let a = Artist::new("no/such/file.pdf", "", || {}).unwrap();
        assert!(matches!(a.news.recv_timeout(LONG), Ok(News::Read(Err(Wrong::Other(_))))));
    }
}
