//! Asks before an app from outside starts for the first time, and puts apps in one file among the
//! others: `opener FILE.oapp`, `opener --remove FILE.oapp`.

use alovira::apps::{self, AppInfo};
use alovira::prelude::*;
use alovira::{close_window, files, icons, program_icon};

struct Opener {
    path: String,
    info: Result<AppInfo, String>,
    removes: bool,
    /// What went wrong, or that it is among the others now.
    said: Option<Result<String, String>>,
}

impl Program for Opener {
    fn ui(&mut self, ui: &mut Ui) {
        ui.padded(24.0, |ui| {
            let Self { path, info, .. } = self;
            ui.row(|ui| {
                ui.spacing = 18.0;
                let place = ui.allocate(vec2(64.0, 64.0));
                let name = if info.is_ok() { path.as_str() } else { "error" };
                if let Some(icon) = program_icon(ui.ctx, name, 64.0) {
                    ui.painter().image(place, 0.0, icon);
                }
                let width = ui.available_width();
                ui.column(width, |ui| match info {
                    Ok(i) => {
                        ui.heading(i.title());
                        ui.secondary(format!("{} {}  ·  {}", tr("Version"), i.version, files::size(i.size)));
                    }
                    Err(_) => _ = ui.heading(tr("This app cannot be opened")),
                });
            });
            ui.space(14.0);
            match (&self.said, info) {
                (Some(Ok(text)), _) => _ = Banner::success(text.as_str()).show(ui),
                (Some(Err(text)), _) => _ = Banner::error(text.as_str()).show(ui),
                (None, Err(text)) => _ = ui.label(text.as_str()),
                (None, Ok(i)) if !self.removes => {
                    if !i.summary().is_empty() {
                        ui.label(i.summary());
                    }
                    ui.secondary(tr(
                        "You open this app for the first time. It can read and change your files, so open it only if you trust where it comes from.",
                    ));
                }
                (None, Ok(_)) => _ = ui.label(tr("It goes away from the apps. Files that you made with it stay.")),
            }
        });
        let all = ui.area();
        ui.at(ui.id().with("buttons"), rect(all.min.x + 24.0, all.max.y - 60.0, all.width() - 48.0, 40.0), |ui| ui.row_right(|ui| self.buttons(ui)));
    }
}

impl Opener {
    /// The one that does it is at the right.
    fn buttons(&mut self, ui: &mut Ui) {
        let Ok(info) = &self.info else {
            if ui.add(Button::new(tr("Close")).prominent()).clicked {
                close_window("");
            }
            return;
        };
        let done = matches!(self.said, Some(Ok(_)));
        if ui.add(Button::new(if done { tr("Close") } else { tr("Cancel") })).clicked {
            close_window("");
        }
        if self.removes {
            if ui.add(Button::new(tr("Remove")).prominent()).clicked {
                match apps::remove(&self.path) {
                    Ok(()) => {
                        rt::println!("opener: removed {}", info.name);
                        close_window("");
                    }
                    Err(e) => self.said = Some(Err(e)),
                }
            }
        } else {
            let is_new = self.said.is_none();
            if is_new && ui.add(Button::new(tr("Add to the apps")).icon(icons::PLUS)).clicked {
                self.said = Some(match apps::add(&self.path) {
                    Ok(path) => {
                        rt::println!("opener: added {} {}", info.name, info.version);
                        self.path = path;
                        Ok(tr("It is among your apps now.").into())
                    }
                    Err(e) => Err(e),
                });
            }
            if ui.add(Button::new(tr("Open")).prominent()).clicked {
                apps::trust(&self.path);
                match rt::proc::spawn(&self.path, &[]) {
                    Ok(_) => {
                        rt::println!("opener: opened {}", info.name);
                        close_window("");
                    }
                    Err(e) if e == -rt::abi::err::ENOEXEC => self.said = Some(Err(tr("It is damaged, or made for another processor.").into())),
                    Err(e) => self.said = Some(Err(format!("{}: {}", tr("Cannot start the app"), rt::abi::err::name(e)))),
                }
            }
        }
    }
}

pub fn main() {
    let args = rt::args();
    let removes = args.first().is_some_and(|a| a == "--remove");
    let Some(path) = args.get(usize::from(removes)).cloned() else {
        rt::println!("usage: opener [--remove] FILE.oapp");
        return;
    };
    let info = AppInfo::read(&path);
    if let Err(e) = &info {
        rt::println!("opener: {path}: {e}");
    }
    let title = if removes { "Remove an app" } else { "Open an app" };
    App::new(title).size(480.0, 290.0).fixed_size().run_program(Opener { path, info, removes, said: None });
}
