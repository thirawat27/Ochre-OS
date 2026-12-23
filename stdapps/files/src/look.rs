//! Small pictures of pictures, and the beginning of texts. Files are read in a thread.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use alovira::prelude::*;
use alovira::{Picture, files};
use rt::fs;

use crate::folder::Entry;

/// Sides of the pictures in the grid and in the preview, in pixels.
pub const SMALL: u32 = 144;
pub const LARGE: u32 = 640;
/// Larger files are not read.
const LARGEST: u64 = 40 << 20;
/// More pictures are not kept.
const KEPT: usize = 400;
/// More are not waited for: what is far away by now can ask again.
const WAITING: usize = 120;
/// What is shown of a text.
const TEXT: usize = 6000;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: String,
    /// A file that changed is another one.
    time: u64,
    size: u64,
    side: u32,
}

/// What can be seen of a file.
#[derive(Clone)]
pub enum Seen {
    /// The picture, its size here, and the size it really has.
    Picture(ImageId, Vec2, (u32, u32)),
    Text(String),
    Nothing,
}

enum Read {
    Picture(Picture, (u32, u32)),
    Text(String),
    Nothing,
    /// There were too many.
    Dropped,
}

pub struct Looks {
    ask: Sender<Key>,
    news: Receiver<(Key, Read)>,
    /// Without a [`Seen`] it is on its way. The number tells when it was last used.
    known: HashMap<Key, (Option<Seen>, u64)>,
}

impl Default for Looks {
    fn default() -> Self {
        let ((ask, asked), (tell, news)) = (channel(), channel());
        std::thread::spawn(move || work(&asked, &tell));
        Self { ask, news, known: HashMap::new() }
    }
}

fn work(asked: &Receiver<Key>, tell: &Sender<(Key, Read)>) {
    let mut open: Vec<Key> = Vec::new();
    loop {
        if open.is_empty() {
            let Ok(k) = asked.recv() else { return };
            open.push(k);
        }
        open.extend(asked.try_iter());
        if open.len() > WAITING {
            for k in open.drain(..open.len() - WAITING) {
                _ = tell.send((k, Read::Dropped));
            }
        }
        // What was asked for last is what the user looks at now.
        let Some(k) = open.pop() else { continue };
        let read = read(&k);
        if tell.send((k, read)).is_err() {
            return;
        }
        alovira::waker().wake();
    }
}

fn read(k: &Key) -> Read {
    if files::kind(&k.path) == Some("image") {
        let picture = Some(k).filter(|k| k.size <= LARGEST).and_then(|k| fs::read(&k.path).ok()).and_then(|f| alovira::decode(&f));
        return picture.map_or(Read::Nothing, |p| {
            let whole = (p.width, p.height);
            Read::Picture(p.smaller(k.side), whole)
        });
    }
    beginning(&k.path).map_or(Read::Nothing, Read::Text)
}

/// The first lines of a text, or nothing for other files.
fn beginning(path: &str) -> Option<String> {
    let file = fs::File::open_read(path).ok()?;
    let mut bytes = vec![0; TEXT];
    let mut n = 0;
    while n < bytes.len() {
        match file.read(&mut bytes[n..]).ok()? {
            0 => break,
            more => n += more,
        }
    }
    text_of(&bytes[..n])
}

fn text_of(bytes: &[u8]) -> Option<String> {
    // The end may cut a letter in two.
    let good = match std::str::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&bytes[..e.valid_up_to()]).ok()?,
        Err(_) => return None,
    };
    let plain = !good.is_empty() && !good.contains(|c: char| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{c}'));
    // Long lines cost time and cannot be seen anyway.
    let lines = good.lines().take(80).map(|l| l.replace('\t', "    ").chars().take(200).collect::<String>());
    plain.then(|| lines.collect::<Vec<_>>().join("\n"))
}

impl Looks {
    /// What a file looks like, or nothing while that is not known.
    pub fn get(&mut self, ctx: &mut Context, e: &Entry, side: u32) -> Option<Seen> {
        let k = Key { path: e.path.clone(), time: e.time, size: e.size, side };
        let now = ctx.frame();
        if let Some(known) = self.known.get_mut(&k) {
            known.1 = now;
            return known.0.clone();
        }
        _ = self.ask.send(k.clone());
        self.known.insert(k, (None, now));
        None
    }

    /// Takes what the thread has read.
    pub fn hear(&mut self, ctx: &mut Context) {
        let mut news: Vec<_> = self.news.try_iter().collect();
        for (k, read) in news.drain(..) {
            let seen = match read {
                Read::Dropped => {
                    self.known.remove(&k);
                    continue;
                }
                Read::Picture(p, whole) => {
                    let size = p.size();
                    p.upload(ctx).map_or(Seen::Nothing, |id| Seen::Picture(id, size, whole))
                }
                Read::Text(t) => Seen::Text(t),
                Read::Nothing => Seen::Nothing,
            };
            if let Some(old) = self.known.get_mut(&k) {
                old.0 = Some(seen);
            }
        }
        if self.known.len() > KEPT {
            let mut ages: Vec<(u64, Key)> = self.known.iter().filter(|(_, v)| v.0.is_some()).map(|(k, v)| (v.1, k.clone())).collect();
            ages.sort_by_key(|a| a.0);
            for (_, k) in ages.into_iter().take(self.known.len() - KEPT * 3 / 4) {
                if let Some((Some(Seen::Picture(id, ..)), _)) = self.known.remove(&k) {
                    ctx.remove_image(id);
                }
            }
        }
    }
}

/// The largest place for a picture in the middle of a rectangle. Small ones keep their size.
pub fn fit(size: Vec2, into: Rect) -> Rect {
    let k = (into.width() / size.x.max(1.0)).min(into.height() / size.y.max(1.0)).min(1.0);
    Rect::from_center_size(into.center(), size * k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_texts_are_shown_as_text() {
        assert_eq!(text_of("a\tb\r\nไทย".as_bytes()).as_deref(), Some("a    b\nไทย"));
        let cut = &"ไทย".as_bytes()[..7];
        assert_eq!(text_of(cut).as_deref(), Some("ไท"), "the last letter is not whole");
        for bad in [&b"\x7fELF"[..], b"a\0b", b"\xff\xfe", b""] {
            assert_eq!(text_of(bad), None);
        }
        assert_eq!(text_of(&[b'x'; 5000]).unwrap().len(), 200);
    }

    #[test]
    fn pictures_keep_their_shape() {
        let into = rect(0.0, 0.0, 100.0, 50.0);
        assert_eq!(fit(vec2(400.0, 100.0), into).size(), vec2(100.0, 25.0));
        assert_eq!(fit(vec2(10.0, 10.0), into), rect(45.0, 20.0, 10.0, 10.0));
        assert_eq!(fit(vec2(0.0, 0.0), into).size(), vec2(0.0, 0.0));
    }
}
