//! Work that runs in a thread while the window stays usable.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alovira::prelude::*;
use alovira::{Icon, files, icons};

use crate::names::{count, name_of, why};
use crate::side::same_disk;
use crate::trash::Trash;
use crate::work::{Answer, Control, Outcome, Question, Work, measure, run};

enum News {
    Ask(Question),
    Done(Outcome),
}

pub struct Job {
    pub id: u64,
    pub work: Work,
    /// This is what takes something back, or does it again.
    pub again: Option<bool>,
    began: Instant,
    stop: Arc<AtomicBool>,
    /// Bytes so far and in all, and the file it is at.
    state: Arc<Mutex<(u64, u64, String)>>,
    news: Receiver<News>,
    answer: Sender<(Answer, bool)>,
    pub asks: Option<Question>,
    /// The question got an answer for everything that follows.
    pub for_all: bool,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Job {
    pub fn new(id: u64, work: Work, again: Option<bool>) -> Self {
        let ((tell, news), (answer, answers)) = (channel(), channel::<(Answer, bool)>());
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new((0, 0, String::new())));
        let (todo, ends, shared) = (work.clone(), stop.clone(), state.clone());
        std::thread::spawn(move || {
            let all: u64 = copied(&todo).iter().map(|p| measure(p, &ends).0).sum();
            let mut told = Instant::now();
            let tell_state = move |done: u64, name: &str| {
                if told.elapsed() < Duration::from_millis(60) {
                    return;
                }
                told = Instant::now();
                if let Ok(mut s) = shared.lock() {
                    *s = (done, all, name.to_owned());
                }
                alovira::waker().wake();
            };
            let mut control = Control { stop: ends, done: 0, tell: Some(Box::new(tell_state)) };
            let mut ask = |q: Question| {
                let sent = tell.send(News::Ask(q));
                alovira::waker().wake();
                // Without a window there is nobody to ask.
                sent.ok().and_then(|()| answers.recv().ok()).unwrap_or((Answer::Stop, true))
            };
            let out = run(&todo, &Trash::default(), &mut control, &mut ask);
            _ = tell.send(News::Done(out));
            alovira::waker().wake();
        });
        Self { id, work, again, began: Instant::now(), stop, state, news, answer, asks: None, for_all: false }
    }

    /// What came of it, once it is done. Work that takes no time is done at once.
    pub fn hear(&mut self, wait: Duration) -> Option<Outcome> {
        match self.news.recv_timeout(wait) {
            Ok(News::Ask(q)) => {
                self.asks = Some(q);
                None
            }
            Ok(News::Done(out)) => Some(out),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            // The thread is gone without a word.
            Err(_) => Some(Outcome::default()),
        }
    }

    pub fn reply(&mut self, a: Answer) {
        self.asks = None;
        _ = self.answer.send((a, self.for_all));
    }

    /// Short work comes and goes without a bar.
    pub fn is_long(&self) -> bool {
        self.began.elapsed() > Duration::from_millis(400)
    }

    /// The bar with the progress and the button to stop.
    pub fn show(&mut self, ui: &mut Ui) {
        let (done, all, name) = self.state.lock().map_or((0, 0, String::new()), |s| s.clone());
        let line = ui.area();
        let edge = ui.surface.separator();
        ui.painter().fill(rect(line.min.x, line.min.y, line.width(), 1.0), Corners::Sharp, edge);
        ui.padded(8.0, |ui| {
            ui.row(|ui| {
                let label = tr("Stop");
                let style = ui.ctx.theme.body();
                let button = ui.layout_text(label, &style, None).size.x + 32.0;
                let room = (ui.available_width() - button - 12.0).max(40.0);
                ui.column(room, |ui| {
                    ui.spacing = 4.0;
                    let stopping = self.stop.load(Ordering::Relaxed);
                    let what = if stopping { tr("Stopping…").to_owned() } else { format!("{} {name}", self.verb()) };
                    let text = if all > 0 { format!("{what}  ·  {} / {}", files::size(done.min(all)), files::size(all)) } else { what };
                    let caption = ui.ctx.theme.caption().max_lines(1);
                    let ink = ui.surface.secondary();
                    ui.text(&text, &caption, ink);
                    if all > 0 {
                        ui.add(Progress::new("copied", (done as f64 / all as f64) as f32).width(room).height(5.0));
                    }
                });
                if ui.add(Button::new(label).small().id("stop")).clicked {
                    self.stop.store(true, Ordering::Relaxed);
                }
            });
        });
    }

    fn verb(&self) -> &'static str {
        tr(match &self.work {
            Work::Copy { .. } | Work::Duplicate(_) => "Copying",
            Work::Move { .. } => "Moving",
            Work::Trash(_) => "Moving to the trash",
            Work::Delete(_) | Work::Drop(_) | Work::EmptyTrash => "Deleting",
            Work::PutBack(_) => "Putting back",
            Work::Undo(_) => "Undoing",
        })
    }

    /// What to say when it is done, if the folder does not show it anyway.
    pub fn summary(&self, out: &Outcome) -> Option<(Icon, String)> {
        let things = |all: &[String]| if all.len() == 1 && out.count == 1 { name_of(&all[0]).to_owned() } else { count(out.count) };
        if out.stopped {
            return Some((icons::STOP, tr("Stopped").into()));
        }
        if out.count == 0 {
            return None;
        }
        Some(match (&self.work, self.again) {
            (_, Some(true)) => (icons::UNDO, tr("Undone").into()),
            (_, Some(false)) => (icons::REDO, tr("Done again").into()),
            (Work::Trash(all), _) => (icons::TRASH, format!("{}: {}", tr("Moved to Trash"), things(all))),
            (Work::PutBack(_), _) => (icons::UNDO, format!("{}: {}", tr("Put back"), count(out.count))),
            (Work::EmptyTrash, _) => (icons::TRASH, tr("The trash is empty").into()),
            (Work::Copy { from, to }, _) => (icons::COPY, format!("{} {}: {}", tr("Copied to"), crate::side::title(to), things(from))),
            (Work::Move { from, to }, _) => (icons::FOLDER, format!("{} {}: {}", tr("Moved to"), crate::side::title(to), things(from))),
            _ => return None,
        })
    }
}

/// What has to be copied, and not only renamed.
fn copied(w: &Work) -> Vec<String> {
    match w {
        Work::Copy { from, .. } | Work::Duplicate(from) => from.clone(),
        Work::Move { from, to } => from.iter().filter(|p| !same_disk(p, to)).cloned().collect(),
        Work::Trash(from) => from.iter().filter(|p| !same_disk(p, crate::trash::FOLDER)).cloned().collect(),
        _ => Vec::new(),
    }
}

/// The errors as lines, the first ones only.
pub fn errors(out: &Outcome) -> String {
    let mut lines: Vec<String> = out.errors.iter().take(5).map(|(p, e)| format!("{}: {}", name_of(p), why(*e))).collect();
    if out.errors.len() > 5 {
        lines.push(format!("… {} {}", out.errors.len() - 5, tr("more")));
    }
    lines.join("\n")
}
