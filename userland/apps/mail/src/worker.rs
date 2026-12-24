//! Talks to the servers of an account in a thread of its own, one thing after the other.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};

use zeroize::Zeroizing;

use crate::account::Account;
use crate::compose::{Letter, write};
use crate::imap::{Folder, Imap, Row};
use crate::message::Mail;
use crate::smtp;
use crate::wire::{Dial, Result, Trouble};

/// What to do. Folders are named as the server calls them.
#[derive(Debug)]
pub enum Job {
    Folders,
    /// The newest messages but for so many.
    List(String, usize),
    Search(String, String),
    /// Reads a message, and marks it as read.
    Read(String, u32),
    Flag(String, u32, &'static str, bool),
    /// To another folder, or away for good.
    Put(String, u32, Option<String>),
    Send(Box<Sending>),
}

#[derive(Debug)]
pub struct Sending {
    pub letter: Letter,
    /// The folder for what was sent.
    pub sent: Option<String>,
    /// The message that this one answers.
    pub origin: Option<(String, u32)>,
    pub draft: u64,
}

pub enum News {
    Folders(Vec<Folder>),
    /// Of which folder, but for so many or with these words, and how many there are.
    Rows {
        folder: String,
        but: usize,
        words: Option<String>,
        rows: Vec<Row>,
        all: usize,
    },
    Mail(String, u32, Box<Mail>),
    /// A message is somewhere else now.
    Gone,
    Done,
    /// Something newer was asked for before it was done.
    Skipped,
    /// The draft with this number is on its way. The trouble: there is no copy of it.
    Sent(u64, Option<Trouble>),
    /// The draft with this number is not.
    NotSent(u64, Trouble),
    Failed(Trouble),
}

struct Hand {
    dial: Dial,
    account: Account,
    password: Zeroizing<String>,
    imap: Option<Imap>,
}

impl Hand {
    /// Does something with the server, and once more if a connection from before is broken.
    fn with<T>(&mut self, mut what: impl FnMut(&mut Imap) -> Result<T>) -> Result<T> {
        if let Some(old) = &mut self.imap {
            match what(old) {
                Err(Trouble::Offline(_)) => self.imap = None,
                Err(e @ Trouble::Odd(_)) => {
                    // What comes next belongs to this answer: nothing more can be made of it.
                    self.imap = None;
                    return Err(e);
                }
                r => return r,
            }
        }
        let mut new = Imap::connect(self.dial, &self.account.imap, &self.account.user, &self.password)?;
        let r = what(&mut new);
        if !matches!(r, Err(Trouble::Offline(_) | Trouble::Odd(_))) {
            self.imap = Some(new);
        }
        r
    }

    fn send(&mut self, s: &Sending) -> Result<Option<Trouble>> {
        let mut random = [0; 16];
        rt::random_fill(&mut random);
        let raw = write(&s.letter, rt::time::now_ms() / 1000, random);
        let l = &s.letter;
        let mut to: Vec<&str> = l.to.iter().chain(&l.cc).chain(&l.bcc).map(|a| a.mail.as_str()).collect();
        to.sort_unstable();
        to.dedup();
        let a = &self.account;
        smtp::send(self.dial, &a.smtp, &a.user, &self.password, &a.address, &to, &raw)?;
        // It is sent. That the rest fails does not change that.
        if let Some((folder, uid)) = &s.origin {
            _ = self.with(|i| i.flag(folder, *uid, "\\Answered", true));
        }
        let Some(folder) = &s.sent else { return Ok(None) };
        // The first call makes sure that there is a connection: the copy is not laid down twice.
        let kept = self.with(|i| i.open(folder)).and_then(|_| self.imap.as_mut().map_or(Ok(()), |i| i.add(folder, &raw)));
        if matches!(kept, Err(Trouble::Offline(_) | Trouble::Odd(_))) {
            self.imap = None;
        }
        Ok(kept.err())
    }

    fn work(&mut self, job: Job) -> News {
        let r = match job {
            Job::Folders => self.with(Imap::folders).map(News::Folders),
            Job::List(folder, but) => self.with(|i| i.list(&folder, but)).map(|(rows, all)| News::Rows { folder, but, words: None, rows, all }),
            Job::Search(folder, words) => {
                self.with(|i| i.search(&folder, &words)).map(|(rows, all)| News::Rows { folder, but: 0, words: Some(words), rows, all })
            }
            Job::Read(folder, uid) => self.with(|i| i.read(&folder, uid)).map(|raw| {
                _ = self.with(|i| i.flag(&folder, uid, "\\Seen", true));
                News::Mail(folder, uid, Box::new(Mail::read(&raw)))
            }),
            Job::Flag(folder, uid, flag, on) => self.with(|i| i.flag(&folder, uid, flag, on)).map(|()| News::Done),
            Job::Put(folder, uid, to) => self.with(|i| i.put(&folder, uid, to.as_deref())).map(|()| News::Gone),
            Job::Send(s) => match self.send(&s) {
                Ok(e) => Ok(News::Sent(s.draft, e)),
                Err(e) => Ok(News::NotSent(s.draft, e)),
            },
        };
        r.unwrap_or_else(News::Failed)
    }
}

/// Whether nobody waits for `job` any more, because of what is asked for after it.
fn is_old(job: &Job, later: &VecDeque<Job>) -> bool {
    let list = |j: &Job| matches!(j, Job::List(..) | Job::Search(..));
    match job {
        Job::Folders => later.iter().any(|j| matches!(j, Job::Folders)),
        Job::Read(..) => later.iter().any(|j| matches!(j, Job::Read(..))),
        j if list(j) => later.iter().any(|j| matches!(j, Job::List(_, 0) | Job::Search(..))),
        _ => false,
    }
}

pub struct Worker {
    to: Sender<Job>,
    news: Receiver<News>,
    /// How many things it still has to do.
    pub busy: usize,
}

impl Worker {
    /// `wake` is called after every piece of news.
    pub fn new(dial: Dial, account: Account, password: &str, wake: impl Fn() + Send + 'static) -> Self {
        let (to, jobs) = channel::<Job>();
        let (tell, news) = channel();
        let mut hand = Hand { dial, account, password: Zeroizing::new(password.to_owned()), imap: None };
        std::thread::spawn(move || {
            let mut waiting = VecDeque::new();
            loop {
                waiting.extend(jobs.try_iter());
                let Some(job) = waiting.pop_front().or_else(|| jobs.recv().ok()) else { break };
                waiting.extend(jobs.try_iter());
                let news = if is_old(&job, &waiting) { News::Skipped } else { hand.work(job) };
                if tell.send(news).is_err() {
                    break;
                }
                wake();
            }
            if let Some(i) = hand.imap {
                i.leave();
            }
        });
        Self { to, news, busy: 0 }
    }

    pub fn ask(&mut self, job: Job) {
        if self.to.send(job).is_ok() {
            self.busy += 1;
        }
    }

    pub fn next(&mut self) -> Option<News> {
        let n = self.news.try_recv().ok()?;
        self.busy = self.busy.saturating_sub(1);
        Some(n)
    }

    #[cfg(test)]
    pub fn wait(&mut self) -> News {
        self.busy -= 1;
        self.news.recv_timeout(std::time::Duration::from_secs(20)).unwrap()
    }
}
