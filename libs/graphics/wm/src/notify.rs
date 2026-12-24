//! Notifications: a list kept by the window server, which the desktop shows.
//!
//! An app posts with `NOTIFY(title, body, action)`; the action is a program
//! and an argument (`imageview /home/Pictures/x.png`) started when the
//! notification is clicked, as the user who posted it. At most [`MAX_KEPT`]
//! are kept, and a process may post [`RATE`] a minute (more are dropped and
//! logged).

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

pub const MAX_KEPT: usize = 50;
pub const MAX_TITLE: usize = 100;
pub const MAX_BODY: usize = 500;
pub const MAX_ACTION: usize = 256;
/// Posts a process may make in a minute.
pub const RATE: usize = 10;

/// `P` says who posted it, for the system.
pub struct Note<P> {
    pub id: u32,
    pub poster: P,
    pub app: String,
    pub title: String,
    pub body: String,
    pub action: String,
    pub time: u64,
}

pub struct Notes<P> {
    list: VecDeque<Note<P>>,
    next_id: u32,
    /// Recent post times per process, for the rate limit.
    recent: Vec<(u32, VecDeque<u64>)>,
}

/// Text from an app made safe to show: no control characters except line
/// breaks in the body, at most `max` characters.
fn clean(s: &str, max: usize, lines: bool) -> String {
    s.chars().filter(|&c| !c.is_control() || (lines && c == '\n')).take(max).collect::<String>().trim().into()
}

impl<P> Default for Notes<P> {
    fn default() -> Notes<P> {
        Notes::new()
    }
}

impl<P> Notes<P> {
    pub const fn new() -> Notes<P> {
        Notes { list: VecDeque::new(), next_id: 0, recent: Vec::new() }
    }

    /// Add a notification at `now` (nanoseconds since the start) and `time` (of the clock); `None`
    /// when the process posts too often.
    #[allow(clippy::too_many_arguments)]
    pub fn post(&mut self, pid: u32, poster: P, app: &str, title: &str, body: &str, action: &str, now: u64, time: u64) -> Option<u32> {
        let minute = 60_000_000_000;
        let slot = match self.recent.iter().position(|r| r.0 == pid) {
            Some(i) => i,
            None => {
                self.recent.push((pid, VecDeque::new()));
                self.recent.len() - 1
            }
        };
        let times = &mut self.recent[slot].1;
        while times.front().is_some_and(|&t| now.saturating_sub(t) > minute) {
            times.pop_front();
        }
        if times.len() >= RATE {
            return None;
        }
        times.push_back(now);
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let n = Note {
            id: self.next_id,
            poster,
            app: clean(app, 32, false),
            title: clean(title, MAX_TITLE, false),
            body: clean(body, MAX_BODY, true),
            action: clean(action, MAX_ACTION, false),
            time,
        };
        let id = n.id;
        self.list.push_front(n);
        self.list.truncate(MAX_KEPT);
        Some(id)
    }

    pub fn process_exited(&mut self, pid: u32) {
        self.recent.retain(|r| r.0 != pid);
    }

    /// Remove one (`id`) or all (0). Returns whether anything went.
    pub fn clear(&mut self, id: u32) -> bool {
        let n = self.list.len();
        if id == 0 {
            self.list.clear();
        } else {
            self.list.retain(|x| x.id != id);
        }
        self.list.len() != n
    }

    /// The list as text for `NOTIFY_LIST`: one line per notification,
    /// `id \t unix time \t app \t title \t body` (body line breaks as `\r`).
    pub fn text(&self) -> String {
        let mut s = String::new();
        for n in &self.list {
            s.push_str(&alloc::format!("{}\t{}\t{}\t{}\t{}\n", n.id, n.time, n.app, n.title, n.body.replace('\n', "\r")));
        }
        s
    }

    pub fn get(&self, id: u32) -> Option<&Note<P>> {
        self.list.iter().find(|n| n.id == id)
    }
}
