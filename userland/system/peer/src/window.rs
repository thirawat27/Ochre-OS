//! The windows of the service: the question whether to trust a machine or to take a file, and pairing
//! for Settings.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use alovira::prelude::*;
use alovira::{close_window, icons, is_thai};

use crate::ask::{self, CONTROL, RECEIVED, State, What, ask};
use crate::{files, meet};

/// The buttons wait for so long, because the window can come up while somebody types or clicks.
const PAUSE: Duration = Duration::from_millis(1200);

struct Window {
    began: Instant,
    icon: Icon,
    title: String,
    text: String,
    code: Option<String>,
    /// What the button that agrees says; `None` while there is nothing to decide.
    yes: Option<&'static str>,
    kind: Kind,
}

enum Kind {
    /// Something that another machine wants.
    Asked(u32),
    /// Pairing that began here, in a thread.
    Asking { news: Receiver<News>, answer: Sender<bool> },
    /// Only something to read.
    Over,
}

enum News {
    Code { code: String, name: String },
    End(Result<String, String>),
}

impl Program for Window {
    fn ui(&mut self, ui: &mut Ui) {
        self.look();
        ui.ctx.request_repaint_after(Duration::from_millis(500));
        ui.padded(24.0, |ui| {
            ui.row(|ui| {
                ui.spacing = 14.0;
                let place = ui.allocate(vec2(32.0, 32.0));
                let ink = ui.ctx.theme.accent;
                ui.painter().icon(place.center(), 28.0, self.icon, ink);
                let width = ui.available_width();
                ui.column(width, |ui| _ = ui.heading(self.title.as_str()));
            });
            ui.space(10.0);
            if let Some(code) = &self.code {
                let (style, ink) = (ui.ctx.theme.title(), ui.surface.text());
                ui.text(code, &style, ink);
                ui.space(6.0);
            }
            ui.label(self.text.as_str());
        });
        let all = ui.area();
        ui.at(ui.id().with("buttons"), rect(all.min.x + 24.0, all.max.y - 60.0, all.width() - 48.0, 40.0), |ui| {
            ui.row_right(|ui| {
                let Some(yes) = self.yes else {
                    if ui.add(Button::new(tr("Close"))).clicked {
                        close_window("");
                    }
                    return;
                };
                let ready = self.began.elapsed() > PAUSE;
                // Neither is the usual one: it is worth a look.
                let agreed = ui.enabled(ready, |ui| ui.add(Button::new(tr(yes))).clicked);
                let refused = ui.add(Button::new(tr("No"))).clicked;
                if agreed || refused {
                    self.answer(agreed && !refused);
                }
            });
        });
    }
}

impl Window {
    fn answer(&mut self, yes: bool) {
        match &self.kind {
            Kind::Asked(id) => {
                let _ = ask(CONTROL, &format!("answer {id} {}", if yes { "yes" } else { "no" }));
                close_window("");
            }
            Kind::Asking { answer, .. } => {
                let _ = answer.send(yes);
                if yes {
                    (self.yes, self.text) = (None, tr("Now the user of the other machine has to agree.").into());
                } else {
                    close_window("");
                }
            }
            Kind::Over => close_window(""),
        }
    }

    /// Whether anything has changed.
    fn look(&mut self) {
        match &self.kind {
            // Answered elsewhere, or given up by the other side.
            Kind::Asked(id) => {
                if !State::get().is_ok_and(|s| s.questions.iter().any(|q| q.id == *id)) {
                    close_window("");
                }
            }
            Kind::Asking { news, .. } => match news.try_recv() {
                Ok(News::Code { code, name }) => {
                    (self.title, self.code, self.yes) = (paired_words(&name), Some(code), Some("The codes are the same"));
                    self.text = tr("The other machine shows a code too. Agree only if it is the same one.").into();
                    self.began = Instant::now();
                }
                Ok(News::End(r)) => {
                    (self.yes, self.code) = (None, None);
                    match r {
                        Ok(name) => (self.title, self.text) = (tr("Paired").into(), name),
                        Err(e) => (self.title, self.text) = (tr("Not paired").into(), tr(&e).into()),
                    }
                    self.kind = Kind::Over;
                }
                Err(_) => {}
            },
            Kind::Over => {}
        }
    }
}

fn paired_words(name: &str) -> String {
    if is_thai() { format!("จับคู่กับ {name} หรือไม่") } else { format!("Pair with {name}?") }
}

fn show(title: &str, w: Window) {
    App::new(title).size(480.0, 300.0).fixed_size().run_program(w);
}

pub fn question(id: &str) -> Result<(), String> {
    let s = State::get()?;
    let q = s.questions.iter().find(|q| q.id.to_string() == id).ok_or("this question is not open any more")?;
    let (icon, title, text, code, yes) = match &q.what {
        What::Pair { code, name, key } => {
            let mut text = tr("A paired machine can offer you files, read your shared folder and, with a password, run commands. Agree only if its screen shows the same code.").to_owned();
            // Somebody could take a known name.
            if s.paired.iter().any(|p| p.name == *name && p.key != *key) {
                text = format!("{}\n{text}", tr("Take care: another machine with this name is paired already."));
            }
            (icons::USER, paired_words(name), text, Some(code.clone()), "The codes are the same")
        }
        What::File { from, files, bytes, folder, name } => {
            let who = s.name_of(from).unwrap_or("?");
            let title = if is_thai() {
                format!("{who} ต้องการส่งไฟล์ให้คุณ")
            } else {
                format!("{who} wants to send you something")
            };
            let much = match (*folder, is_thai()) {
                (true, true) => format!("โฟลเดอร์ {files} ไฟล์ {}", files::size(*bytes)),
                (true, false) => format!("folder, {files} files, {}", files::size(*bytes)),
                (false, _) => files::size(*bytes),
            };
            (icons::SAVE, title, format!("{name}\n{much}\n{} {RECEIVED}", tr("It would come to")), None, "Take it")
        }
    };
    show("Question from another machine", Window { began: Instant::now(), icon, title, text, code, yes: Some(yes), kind: Kind::Asked(q.id) });
    Ok(())
}

/// Pairs with a machine that is around or has this address.
pub fn pair(with: &str) -> Result<(), String> {
    let (tell, news) = channel();
    let (answer, answers) = channel();
    let target = with.to_owned();
    std::thread::spawn(move || {
        let code = tell.clone();
        let near = ask::around().unwrap_or_default();
        let done = meet::pair(&target, &near, |c, name| {
            let _ = code.send(News::Code { code: c.into(), name: name.into() });
            answers.recv_timeout(Duration::from_secs(ask::ANSWER_SECS)).unwrap_or(false)
        });
        let _ = tell.send(News::End(done));
    });
    let w = Window {
        began: Instant::now(),
        icon: icons::USER,
        title: tr("Pairing").into(),
        text: tr("Connecting to the other machine…").into(),
        code: None,
        yes: None,
        kind: Kind::Asking { news, answer },
    };
    show("Pair a machine", w);
    Ok(())
}

pub fn received(from: &str, name: &str) -> Result<(), String> {
    let text = if is_thai() { format!("{name} จาก {from}") } else { format!("{name} from {from}") };
    // In the text mode nobody shows it; the file is there all the same.
    let _ = rt::win::notify(tr("File received"), &text, &format!("files {RECEIVED}"));
    Ok(())
}
