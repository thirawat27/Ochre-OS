//! Asks before an app from outside starts for the first time, and puts apps in one file among the
//! others: `opener FILE.oapp`, `opener --remove FILE.oapp`. It asks in the same way about scripts:
//! `opener FILE.bas`. For any other file it says that no program here opens it, and where to get
//! one.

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

/// The picture of a file with its name, and how large it is and where it lies.
fn file_head(ui: &mut Ui, path: &str, name: &str) {
    ui.row(|ui| {
        ui.spacing = 16.0;
        let place = ui.allocate(vec2(52.0, 52.0));
        if let Some(icon) = program_icon(ui.ctx, files::icon_of(path), 52.0) {
            ui.painter().image(place, 0.0, icon);
        }
        let width = ui.available_width();
        ui.column(width, |ui| {
            ui.spacing = 3.0;
            let (title, small) = (ui.ctx.theme.title().max_lines(1), ui.ctx.theme.caption().max_lines(1));
            let (ink, quiet) = (ui.surface.text(), ui.surface.secondary());
            ui.text(name, &title, ink);
            let folder = path.rsplit_once('/').map_or("/", |p| if p.0.is_empty() { "/" } else { p.0 });
            let folder = apps::in_one_line(folder, 48);
            let detail = std::fs::metadata(path).map_or(folder.clone(), |m| format!("{}  ·  {folder}", files::size(m.len())));
            ui.text(&detail, &small, quiet);
        });
    });
    ui.space(14.0);
}

/// Asks whether a script runs, in a Terminal. It could also be read first.
fn script(path: String) {
    let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
    let mut failed = None;
    App::new("Run a script").size(480.0, 270.0).fixed_size().run(move |ui: &mut Ui| {
        ui.padded(24.0, |ui| {
            file_head(ui, &path, &name);
            match &failed {
                Some(text) => _ = Banner::error(String::as_str(text)).show(ui),
                None => {
                    _ = ui.secondary(tr(
                        "You open this script for the first time. It can read and change your files, so run it only if you trust where it comes from.",
                    ));
                }
            }
        });
        let all = ui.area();
        let mut begun = None;
        ui.at(ui.id().with("buttons"), rect(all.min.x + 24.0, all.max.y - 60.0, all.width() - 48.0, 40.0), |ui| {
            ui.row_right(|ui| {
                if ui.add(Button::new(tr("Cancel"))).clicked {
                    close_window("");
                }
                if ui.add(Button::new(tr("Edit")).icon(icons::PENCIL)).clicked {
                    begun = Some(files::start("notepad", &[&path]));
                }
                if ui.add(Button::new(tr("Run")).prominent()).clicked {
                    apps::trust(&path);
                    rt::println!("opener: runs {name}");
                    begun = Some(rt::proc::spawn("terminal", &["--run", &path]));
                }
            });
        });
        match begun {
            Some(Ok(_)) => close_window(""),
            Some(Err(e)) => failed = Some(rt::abi::err::name(e).to_owned()),
            None => {}
        }
    });
}

/// Tells that no program here knows this kind of file. The App Store may have an app for it.
fn unknown(path: String) {
    let name = apps::in_one_line(path.rsplit('/').next().unwrap_or(&path), 48);
    let ending = apps::ending_of(&path).map(|e| apps::in_one_line(&format!(".{e}"), 16));
    rt::println!("opener: no program for {path}");
    let mut failed = None;
    App::new("Open a file").size(520.0, 280.0).fixed_size().run(move |ui: &mut Ui| {
        ui.padded(24.0, |ui| {
            file_head(ui, &path, &name);
            match (&failed, &ending) {
                (Some(text), _) => _ = Banner::error(String::as_str(text)).show(ui),
                (None, Some(e)) => _ = ui.label(format!("{} {e}", tr("This computer has no app yet for files that end in"))),
                (None, None) => _ = ui.label(tr("No app on this computer knows this kind of file.")),
            }
            ui.secondary(tr("The App Store may have one. Install it there, and then open the file again."));
        });
        let all = ui.area();
        let mut begun = None;
        ui.at(ui.id().with("buttons"), rect(all.min.x + 24.0, all.max.y - 60.0, all.width() - 48.0, 40.0), |ui| {
            ui.row_right(|ui| {
                if ui.add(Button::new(tr("Cancel"))).clicked {
                    close_window("");
                }
                if ui.add(Button::new(tr("Open with Notepad"))).clicked {
                    begun = Some(files::start("notepad", &[&path]));
                }
                if ui.add(Button::new(tr("Open the App Store")).icon(icons::BAG).prominent()).clicked {
                    rt::println!("opener: opens the App Store");
                    begun = Some(match &ending {
                        Some(e) => rt::proc::spawn("store", &["--search", e]),
                        None => rt::proc::spawn("store", &[]),
                    });
                }
            });
        });
        match begun {
            Some(Ok(_)) => close_window(""),
            Some(Err(e)) => failed = Some(rt::abi::err::name(e).to_owned()),
            None => {}
        }
    });
}

pub fn main() {
    let args = rt::args();
    let removes = args.first().is_some_and(|a| a == "--remove");
    let Some(path) = args.get(usize::from(removes)).cloned() else {
        rt::println!("usage: opener [--remove] FILE.oapp | FILE");
        return;
    };
    if files::is_script(&path) {
        return script(path);
    }
    if !removes && archive::app::stem(&path).is_none() {
        return unknown(path);
    }
    let info = AppInfo::read(&path);
    if let Err(e) = &info {
        rt::println!("opener: {path}: {e}");
    }
    let title = if removes { "Remove an app" } else { "Open an app" };
    App::new(title).size(480.0, 290.0).fixed_size().run_program(Opener { path, info, removes, said: None });
}
