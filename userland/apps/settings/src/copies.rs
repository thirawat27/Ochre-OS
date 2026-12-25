//! All files of the user on another disk, and back. The work is in `libs/storage/backup`; the
//! command `backup` does the same in a terminal.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use alovira::prelude::*;
use alovira::{FileDialog, files, icons, waker};
use backup::{Contents, Progress, Restored, Saved, Stage, System, Wrong};

use crate::rows::{self, Row};

const HOME: &str = "/home";
/// Names in a message before the rest is only counted.
const MOST: usize = 6;

/// How far the work is, and whether it is to end.
#[derive(Default)]
struct Watch {
    stop: AtomicBool,
    /// Bytes that are done, all of them, and the stage.
    done: AtomicU64,
    all: AtomicU64,
    stage: AtomicU64,
}

impl Watch {
    fn tell(&self, p: Progress) -> bool {
        self.done.store(p.bytes, Ordering::Relaxed);
        self.all.store(p.all, Ordering::Relaxed);
        self.stage.store(p.stage as u64, Ordering::Relaxed);
        !self.stop.load(Ordering::Relaxed)
    }
}

enum News {
    Saved(String, Result<Saved, Wrong>),
    Looked(String, Result<Contents, Wrong>),
    Back(Result<Restored, Wrong>),
}

/// A backup that was read, until the user says what to do with it.
struct Found {
    path: String,
    inside: Contents,
    /// 0 for everything, or one more than the place of a name in `inside.top`.
    what: usize,
    replace: bool,
}

pub struct Copies {
    busy: Option<Arc<Watch>>,
    news: (Sender<News>, Receiver<News>),
    found: Option<Found>,
    /// A title and what there is to say.
    told: Option<(&'static str, String)>,
    places: Vec<String>,
}

impl Default for Copies {
    fn default() -> Self {
        Self { busy: None, news: channel(), found: None, told: None, places: Vec::new() }
    }
}

fn why(e: &Wrong) -> String {
    match e {
        Wrong::SameVolume => tr("The backup has to be on another disk, such as a USB stick.").into(),
        Wrong::Exists => tr("There is already a file with this name.").into(),
        Wrong::Full => tr("The disk is full.").into(),
        Wrong::NotOurs => tr("This is not a backup made by Ochre.").into(),
        Wrong::Newer => tr("The file is from a newer Ochre.").into(),
        Wrong::Damaged(_) => tr("The backup is damaged.").into(),
        Wrong::NotInside | Wrong::Io(..) => e.to_string(),
        Wrong::Stopped => tr("It was stopped.").into(),
    }
}

/// A few lines with a title, or nothing.
fn some(title: &str, all: &[String]) -> String {
    if all.is_empty() {
        return String::new();
    }
    let more = if all.len() > MOST { format!("\n… +{}", all.len() - MOST) } else { String::new() };
    format!("\n\n{title}\n{}{more}", all[..all.len().min(MOST)].join("\n"))
}

fn lines(troubles: &[(String, String)]) -> Vec<String> {
    troubles.iter().map(|(path, why)| format!("{path}: {why}")).collect()
}

fn saved_text(path: &str, s: &Saved) -> String {
    format!("{path}\n{} {}, {}", s.inside.files, tr("files"), files::size(s.inside.bytes)) + &some(tr("Not in it, or not whole:"), &lines(&s.troubles))
}

fn back_text(r: &Restored) -> String {
    let mut text = r.ended.as_ref().map_or(String::new(), |e| format!("{} {}\n", why(e), tr("The rest is missing.")));
    text += &format!("{} {}, {}", r.files, tr("files"), files::size(r.bytes));
    text += &some(tr("Newer here, so they stay:"), &r.kept);
    text += &some(tr("Could not be brought back:"), &lines(&r.troubles));
    text + "\n\n" + tr("Restart the computer, so that settings and programs are read again.")
}

impl Copies {
    fn run(&mut self, work: impl FnOnce(backup::Watch) -> News + Send + 'static) {
        let (watch, tell) = (Arc::new(Watch::default()), self.news.0.clone());
        self.busy = Some(watch.clone());
        std::thread::spawn(move || {
            _ = tell.send(work(&mut |p| watch.tell(p)));
            waker().wake();
        });
    }

    fn hear(&mut self, wrong: &mut Option<String>) {
        while let Ok(news) = self.news.1.try_recv() {
            self.busy = None;
            match news {
                News::Saved(path, Ok(s)) => {
                    rt::println!("settings: backup of {} files saved to {path}", s.inside.files);
                    self.told = Some((tr("The backup is saved and checked"), saved_text(&path, &s)));
                }
                News::Looked(path, Ok(inside)) => self.found = Some(Found { path, inside, what: 0, replace: false }),
                News::Back(Ok(r)) => {
                    rt::println!("settings: brought back {} files", r.files);
                    let title = if r.ended.is_none() { tr("Your files are back") } else { tr("Not everything is back") };
                    self.told = Some((title, back_text(&r)));
                }
                News::Saved(_, Err(Wrong::Stopped)) | News::Looked(_, Err(Wrong::Stopped)) | News::Back(Err(Wrong::Stopped)) => {}
                News::Saved(_, Err(e)) | News::Looked(_, Err(e)) | News::Back(Err(e)) => *wrong = Some(why(&e)),
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, wrong: &mut Option<String>) {
        self.hear(wrong);
        self.places = backup::places();
        let free = self.busy.is_none();
        let ready = free && !self.places.is_empty();
        rows::section(ui, tr("Your files"), |ui| {
            let from = ui.cursor().y;
            let help = tr("Saves documents, settings and installed apps in one file on another disk, and reads it again to be sure.");
            let saves = Row::new(tr("Back up your files"))
                .help(help)
                .show(ui, |ui| ui.enabled(ready, |ui| ui.add(Button::new(tr("Save a backup…")).icon(icons::SAVE)).clicked));
            crate::find::mark(ui, tr("Back up your files"), from, 44.0);
            if self.places.is_empty() {
                ui.caption(tr("Plug in a USB stick or a memory card first."));
            }
            let from = ui.cursor().y;
            let help = tr("Reads a backup and asks what you want of it. What is newer here stays.");
            let opens = Row::new(tr("Bring files back"))
                .help(help)
                .show(ui, |ui| ui.enabled(free, |ui| ui.add(Button::new(tr("Choose a backup…")).icon(icons::FOLDER_OPEN)).clicked));
            crate::find::mark(ui, tr("Bring files back"), from, 44.0);
            self.question(ui);
            ui.caption(tr("Accounts, the trash, caches and logs are not in it. The file has no password: keep the disk in a safe place."));
            if saves {
                let (y, m, d, ..) = rt::time::civil(rt::time::local_secs());
                let path = backup::free_name(&System, &self.places[0], &backup::file_name(y, m, d));
                let name = path.rsplit('/').next().unwrap_or_default();
                ui.ctx.choose_files(
                    FileDialog::save("copy").title(tr("Back up your files")).kind(tr("Backups"), &["gz"]).starts_in(&self.places[0]).file_name(name),
                );
            }
            if opens {
                let from = self.places.first().map_or(HOME, String::as_str);
                ui.ctx.choose_files(FileDialog::open("back").title(tr("Bring files back")).kind(tr("Backups"), &["gz"]).starts_in(from));
            }
        });
        self.progress(ui);
        let mut first = |name: &str| ui.ctx.chosen_files(name).and_then(|f| f.into_iter().next()).map(|p| p.to_string_lossy().into_owned());
        let (to, from) = (first("copy"), first("back"));
        if let Some(to) = to.filter(|_| free) {
            self.found = None;
            self.run(move |w| {
                let done = backup::save(&System, HOME, &to, w);
                News::Saved(to, done)
            });
        }
        if let Some(from) = from.filter(|_| free) {
            self.found = None;
            self.run(move |w| {
                let done = backup::look(&System, &from, w);
                News::Looked(from, done)
            });
        }
        if let Some((title, text)) = &self.told {
            let mut open = true;
            if ui.alert(&mut open, title, text, &[tr("OK")]).is_some() || !open {
                self.told = None;
            }
        }
    }

    /// What is in the backup, and what of it is wanted.
    fn question(&mut self, ui: &mut Ui) {
        let Some(f) = &mut self.found else { return };
        let (y, m, d, ..) = rt::time::civil(f.inside.made);
        ui.label(format!("{y}-{m:02}-{d:02}: {} {}, {}", f.inside.files, tr("files"), files::size(f.inside.bytes)));
        let all: Vec<&str> = std::iter::once(tr("Everything")).chain(f.inside.top.keys().map(String::as_str)).collect();
        crate::row(ui, tr("What"), |ui| ui.combo_sized(tr("What"), &mut f.what, &all, 200.0));
        crate::row(ui, tr("Also replace what is newer here"), |ui| rows::toggle(ui, tr("Also replace what is newer here"), &mut f.replace));
        let (mut yes, mut no) = (false, false);
        ui.flow(2, |ui, i| match i {
            0 => yes = ui.add(Button::new(tr("Bring back")).icon(icons::UNDO)).clicked,
            _ => no = ui.button(tr("Cancel")).clicked,
        });
        if yes {
            let only = f.what.checked_sub(1).and_then(|i| f.inside.top.keys().nth(i).cloned());
            let (path, replace) = (std::mem::take(&mut f.path), f.replace);
            self.run(move |w| News::Back(backup::restore(&System, &path, HOME, only.as_deref(), replace, w)));
        }
        if yes || no {
            self.found = None;
        }
    }

    fn progress(&self, ui: &mut Ui) {
        let Some(w) = &self.busy else { return };
        let (done, all, stage) = (w.done.load(Ordering::Relaxed), w.all.load(Ordering::Relaxed), w.stage.load(Ordering::Relaxed));
        let what = match stage {
            s if s == Stage::Checking as u64 => tr("Checking the backup"),
            s if s == Stage::Restoring as u64 => tr("Bringing files back"),
            _ => tr("Saving the backup"),
        };
        ui.ctx.request_repaint_after(std::time::Duration::from_millis(200));
        rows::section(ui, what, |ui| {
            // How much there is to check is not known before its end.
            if all > 0 {
                ui.progress(done as f32 / all as f32);
            }
            ui.secondary(files::size(done));
            if ui.button(tr("Stop")).clicked {
                w.stop.store(true, Ordering::Relaxed);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lists_are_short() {
        let all: Vec<String> = (0..9).map(|i| i.to_string()).collect();
        assert_eq!(some("x", &all), "\n\nx\n0\n1\n2\n3\n4\n5\n… +3");
        assert_eq!(some("x", &all[..1]), "\n\nx\n0");
        assert_eq!(some("x", &[]), "");
    }

    #[test]
    fn what_ended_it_is_said_first() {
        let r = Restored { files: 3, ended: Some(Wrong::Full), kept: vec!["a.txt".into()], ..Restored::default() };
        let text = back_text(&r);
        assert!(text.starts_with(tr("The disk is full.")) && text.contains("\na.txt"));
    }
}
