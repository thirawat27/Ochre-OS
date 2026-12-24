//! New versions of the system. The program `update` (`userland/desktop/installer`) does everything;
//! this page starts it, shows how far it is, and gives it the password for what root has to do.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use abi::config;
use alovira::prelude::*;
use alovira::{files, icons, is_thai, waker};
use installer::update;

use crate::place;
use crate::rows::{self, Row};
use crate::{Section, find, get, home, switch};

const PROGRAM: &str = "/sys/apps/update";
/// The version that begins with the next start. The folder is empty after each start.
const NEXT: &str = "/tmp/update-next";

/// How a run of the program ended.
type End = Result<(), String>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Job {
    Check,
    Download,
    Install,
    Back,
}

struct Running {
    job: Job,
    percent: Arc<AtomicU64>,
    child: Arc<Mutex<Child>>,
    stopped: bool,
}

/// What this page knows. It is read again when something may have changed it.
struct State {
    new: Option<update::Update>,
    has_parts: bool,
    is_newest: bool,
    looked: Option<u64>,
    others: update::Others,
    next: Option<String>,
}

pub struct Page {
    state: Option<State>,
    running: Option<Running>,
    news: (Sender<End>, Receiver<End>),
    /// What the password is asked for.
    asks: Option<Job>,
    password: String,
    /// The field for it gets the keyboard.
    seeks: bool,
    /// The user restarts at another time.
    later: bool,
    restarts: bool,
    pub wrong: Option<String>,
}

impl Default for Page {
    fn default() -> Self {
        Self { state: None, running: None, news: channel(), asks: None, password: String::new(), seeks: false, later: false, restarts: false, wrong: None }
    }
}

/// Runs the program until its end, and says how far it is.
fn run(args: &[&str], password: &str, percent: Arc<AtomicU64>, tell: Sender<End>) -> std::io::Result<Arc<Mutex<Child>>> {
    let mut child = Command::new(PROGRAM).arg("--settings").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (input, out, err) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    if let Some(mut i) = input {
        // It ends early with an error if it needs none.
        let _ = i.write_all(password.as_bytes());
    }
    let child = Arc::new(Mutex::new(child));
    let own = child.clone();
    std::thread::spawn(move || {
        for line in out.into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
            if let Some(p) = percent_in(&line) {
                percent.store(p, Ordering::Relaxed);
                waker().wake();
            }
        }
        let mut why = String::new();
        let _ = err.map(|mut e| e.read_to_string(&mut why));
        let end = own.lock().unwrap_or_else(PoisonError::into_inner).wait();
        let _ = tell.send(match end {
            Ok(s) if s.success() => Ok(()),
            Ok(s) if why.trim().is_empty() => Err(s.to_string()),
            Ok(_) => Err(why.trim().to_owned()),
            Err(e) => Err(e.to_string()),
        });
        waker().wake();
    });
    Ok(child)
}

/// The number of a line such as `Downloading: 30 %`.
fn percent_in(line: &str) -> Option<u64> {
    line.strip_suffix(" %")?.rsplit(' ').next()?.parse().ok()
}

/// What went wrong, in the words of this page if it has some. The program says it in English.
fn why(e: &str) -> String {
    const KNOWN: [(&str, &str); 12] = [
        ("there is no release yet", "No version has been published yet."),
        ("the password is wrong", "The password is wrong. If your account has none yet, set one first in Account and lock."),
        ("not signed by the makers", "What is there was not signed by the makers of this system, so it was not used."),
        ("is damaged or incomplete", "The download was damaged, so it was not used. Try again."),
        ("/home has", "There is not enough space on /home. Nothing was changed."),
        ("the boot partition has room", "There is not enough room for a second version on the boot partition. Nothing was changed."),
        ("is the install medium", "This system was started from the install medium. Install it on a disk to update it."),
        ("was not started from a fixed disk", "This system was started from the install medium. Install it on a disk to update it."),
        ("Restart first", "Another version is installed already. Restart the computer first."),
        ("this is the previous version", "This is the previous version, chosen in the boot menu. Restart, or choose to stay with it first."),
        ("another program is changing", "Another program is updating the system right now."),
        ("has not finished its first start", "This version has only just started. Try again in a minute."),
    ];
    if let Some((_, text)) = KNOWN.iter().find(|k| e.contains(k.0)) {
        return tr(text).into();
    }
    if e.starts_with("https://") {
        return format!("{}\n\n{e}", tr("The new version could not be reached. Is the computer connected to the internet?"));
    }
    e.into()
}

impl Page {
    fn state(&mut self) -> &State {
        self.state.get_or_insert_with(|| {
            let new = update::known();
            State {
                has_parts: new.as_ref().is_some_and(update::is_downloaded),
                new,
                is_newest: update::is_newest(),
                looked: update::last_look(),
                others: update::others(),
                next: std::fs::read_to_string(NEXT).ok().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()),
            }
        })
    }

    /// The version that waits to be installed, for the start page.
    pub fn new_version(&mut self) -> Option<String> {
        let s = self.state();
        s.new.as_ref().filter(|_| s.next.is_none()).map(|u| u.version.to_string())
    }

    /// Something else may have looked for a version.
    pub fn look_again(&mut self) {
        self.state = None;
    }

    /// Another page is shown. What runs goes on.
    pub fn leave(&mut self) {
        self.look_again();
        self.asks = None;
        self.password.clear();
    }

    fn start(&mut self, job: Job) {
        let percent = Arc::new(AtomicU64::new(0));
        let args: &[&str] = match job {
            Job::Check => &["check"],
            Job::Download => &["download"],
            Job::Install => &["install", update::OF_USER],
            Job::Back => &["back"],
        };
        let password = std::mem::take(&mut self.password);
        self.asks = None;
        match run(args, &password, percent.clone(), self.news.0.clone()) {
            Ok(child) => self.running = Some(Running { job, percent, child, stopped: false }),
            Err(e) => self.wrong = Some(format!("{}: {e}", tr("Cannot start the app"))),
        }
    }

    fn hear(&mut self) {
        while let Ok(end) = self.news.1.try_recv() {
            let Some(r) = self.running.take() else { continue };
            let new = self.state().new.as_ref().map(|u| u.version.to_string());
            match end {
                Ok(()) => {
                    let next = match r.job {
                        Job::Install => {
                            update::forget_parts();
                            new
                        }
                        // Back from the previous version to itself only changes the menu.
                        Job::Back => self.state().others.previous.as_ref().map(ToString::to_string),
                        _ => None,
                    };
                    if let Some(v) = next {
                        let _ = std::fs::write(NEXT, v);
                        self.later = false;
                    }
                }
                Err(_) if r.stopped => {}
                Err(e) => {
                    rt::println!("settings: update: {e}");
                    if e.contains("damaged") {
                        update::forget_parts();
                    }
                    self.wrong = Some(why(&e));
                }
            }
            self.look_again();
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.hear();
        self.state();
        let Some(state) = self.state.take() else { return };
        let is_medium = update::is_medium();
        let free = self.running.is_none();
        let color = place::of(Section::Updates).1;
        rows::card(ui, |ui| {
            let looked = match state.looked {
                Some(t) => tr("Last look for a new version: {when}").replace("{when}", &home::when(t as i64 + get(config::TZ_OFFSET) * 60)),
                None => tr("It has not looked for a new version yet.").to_owned(),
            };
            let help = match (&self.running, &state.new) {
                (Some(r), _) if r.job == Job::Check => tr("Looking for a new version…").to_owned(),
                _ if state.is_newest && state.next.is_none() => format!("{}\n{looked}", tr("This is the newest version.")),
                _ => looked,
            };
            let from = ui.cursor().y;
            let checks = Row::new(&format!("Ochre OS {}", update::running()))
                .help(&help)
                .badge(icons::REFRESH, color)
                .show(ui, |ui| ui.enabled(free && !is_medium, |ui| ui.add(Button::new(tr("Check now")).small()).clicked));
            find::mark(ui, tr("Check now"), from, 44.0);
            if checks {
                self.start(Job::Check);
            }
            if is_medium {
                ui.caption(tr("This system was started from the install medium. Install it on a disk to update it."));
            }
        });
        if let Some(next) = &state.next {
            self.waits(ui, next);
        } else if let Some(u) = state.new.as_ref().filter(|_| !is_medium) {
            self.new_one(ui, u, state.has_parts);
        }
        rows::card(ui, |ui| {
            switch(ui, tr("Look for updates every day"), "updates", config::UPDATES);
            ui.caption(tr("It asks GitHub, where Ochre OS is published, and nobody else. Nothing is installed by itself."));
        });
        if state.next.is_none() && (state.others.previous.is_some() || state.others.newer.is_some()) {
            self.previous(ui, &state.others);
        }
        // Unless something above has changed it.
        self.state.get_or_insert(state);
        self.restart(ui);
    }

    /// A version is there that can be installed.
    fn new_one(&mut self, ui: &mut Ui, u: &update::Update, has_parts: bool) {
        rows::section(ui, &tr("Ochre OS {version} is there").replace("{version}", &u.version.to_string()), |ui| {
            for note in update::notes(u, is_thai()) {
                ui.label(format!("•  {note}"));
            }
            let title = if has_parts { tr("Ready to install") } else { tr("Not downloaded yet") };
            let help = if has_parts {
                tr("It is written beside this version and begins with the next start. Your files and settings stay.").to_owned()
            } else {
                files::size(update::weight(u))
            };
            match self.running.as_ref().map(|r| r.job) {
                Some(Job::Download | Job::Install) => return self.progress(ui),
                _ if self.asks == Some(Job::Install) => return self.question(ui, tr("Install")),
                _ => {}
            }
            let free = self.running.is_none();
            let label = if has_parts { tr("Install…") } else { tr("Download") };
            if Row::new(title).help(&help).show(ui, |ui| ui.enabled(free, |ui| ui.add(Button::new(label).prominent()).clicked)) {
                if has_parts { self.ask(Job::Install) } else { self.start(Job::Download) }
            }
        });
    }

    fn progress(&mut self, ui: &mut Ui) {
        let Some(r) = &mut self.running else { return };
        let done = r.percent.load(Ordering::Relaxed);
        ui.ctx.request_repaint_after(std::time::Duration::from_millis(500));
        let what = if r.job == Job::Download { tr("Downloading") } else { tr("Installing. Do not turn the computer off.") };
        let stops = Row::new(what).help(&format!("{done} %")).show(ui, |ui| {
            // What is being written beside this version is not stopped halfway.
            r.job == Job::Download && ui.enabled(!r.stopped, |ui| ui.button(tr("Stop")).clicked)
        });
        ui.add(Progress::new(what, done as f32 / 100.0).width(ui.available_width()));
        ui.space(4.0);
        if stops {
            r.stopped = true;
            let _ = r.child.lock().unwrap_or_else(PoisonError::into_inner).kill();
        }
    }

    fn ask(&mut self, job: Job) {
        self.asks = Some(job);
        self.password.clear();
        self.seeks = true;
    }

    /// Asks for the password of the user, which root's work needs.
    fn question(&mut self, ui: &mut Ui, label: &str) {
        ui.label(tr("Your password is needed to change the system."));
        let width = ui.available_width().min(340.0);
        let r = ui.add(TextField::new(tr("Password"), &mut self.password).password().icon(icons::LOCK).max_length(abi::user::MAX_PASSWORD).width(width));
        if std::mem::take(&mut self.seeks) {
            ui.ctx.set_focus(Some(r.id));
        }
        let (mut yes, mut no) = (r.submitted(ui), false);
        ui.flow(2, |ui, i| match i {
            0 => yes |= ui.enabled(!self.password.is_empty(), |ui| ui.add(Button::new(label).prominent()).clicked),
            _ => no = ui.button(tr("Cancel")).clicked,
        });
        ui.space(4.0);
        if no {
            self.asks = None;
            self.password.clear();
        } else if yes
            && !self.password.is_empty()
            && let Some(job) = self.asks
        {
            self.start(job);
        }
    }

    /// Another version begins with the next start.
    fn waits(&mut self, ui: &mut Ui, next: &str) {
        let title = tr("Ochre OS {version} begins with the next start").replace("{version}", next);
        rows::card(ui, |ui| {
            let help = if self.later { "" } else { tr("Save what is open in your apps before you restart.") };
            let later = Row::new(&title).help(help).badge(icons::CHECK, place::of(Section::Updates).1).show(ui, |ui| {
                let later = !self.later && ui.button(tr("Later")).clicked;
                self.restarts |= ui.add(Button::new(tr("Restart now")).prominent()).clicked;
                later
            });
            self.later |= later;
        });
    }

    fn previous(&mut self, ui: &mut Ui, others: &update::Others) {
        const TITLE: &str = "Go back to the previous version";
        rows::section(ui, if others.previous.as_ref().is_some_and(update::is_newer) { tr("Other version") } else { tr("Previous version") }, |ui| {
            if self.asks == Some(Job::Back) {
                return self.question(ui, if others.newer.is_some() { tr("Stay") } else { tr("Change") });
            }
            let from = ui.cursor().y;
            // This is the previous one, chosen while the computer started.
            let (title, help, label) = match (&others.newer, &others.previous) {
                (Some(v), _) => (
                    tr("Stay with this version"),
                    tr("Otherwise Ochre OS {version} begins with the next start.").replace("{version}", &v.to_string()),
                    tr("Stay…"),
                ),
                // The user has gone back from it before.
                (_, Some(v)) if update::is_newer(v) => (
                    tr("Change to the newer version"),
                    tr("Ochre OS {version} is still on this computer. Your files and settings stay as they are.").replace("{version}", &v.to_string()),
                    tr("Change…"),
                ),
                (_, Some(v)) => (
                    tr(TITLE),
                    tr("Ochre OS {version} is still on this computer. Your files and settings stay as they are.").replace("{version}", &v.to_string()),
                    tr("Go back…"),
                ),
                _ => return,
            };
            let free = self.running.is_none();
            if Row::new(title).help(&help).show(ui, |ui| ui.enabled(free, |ui| ui.button(label).clicked)) {
                self.ask(Job::Back);
            }
            find::mark(ui, tr(TITLE), from, 44.0);
            ui.caption(tr("If a new version does not start at all: press a key while the computer starts, and choose \"Previous version\"."));
        });
    }

    fn restart(&mut self, ui: &mut Ui) {
        if !self.restarts {
            return;
        }
        let mut open = true;
        match ui.alert(&mut open, tr("Restart"), tr("Restart the computer now?"), &[tr("Cancel"), tr("Restart")]) {
            Some(1) => {
                self.restarts = false;
                self.wrong = Some(format!("{}: {}", tr("Restart"), abi::err::name(rt::reboot())));
            }
            Some(_) => self.restarts = false,
            None => self.restarts = open,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_read_from_the_lines() {
        assert_eq!(percent_in("Downloading: 30 %"), Some(30));
        assert_eq!(percent_in("Installing: 100 %"), Some(100));
        assert_eq!((percent_in("Ochre OS 0.2.0 ..."), percent_in("x %"), percent_in("")), (None, None, None));
    }

    #[test]
    fn errors_are_said_in_plain_words() {
        assert_eq!(
            why("the password is wrong, or your account has none yet."),
            tr("The password is wrong. If your account has none yet, set one first in Account and lock.")
        );
        assert_eq!(why("something else."), "something else.");
        assert!(why("https://github.com/x: no answer.").ends_with("\n\nhttps://github.com/x: no answer."));
    }
}
