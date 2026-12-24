//! Opening and saving, in the background.

use std::path::Path;

use alovira::prelude::*;
use alovira::{Command, FileDialog, waker};

use crate::Paint;
use crate::draw::{History, Image, MOST, State, mix};

/// Larger files are not read.
const MOST_BYTES: u64 = 256 << 20;
const FOLDER: &str = "/home/Pictures";

/// What the user wanted before the question whether to save.
pub enum After {
    New,
    Open,
    Close,
}

pub enum News {
    /// The picture, and whether it was made smaller.
    Read(String, Result<(Image, bool), String>),
    /// The file, the number of the state in it, and what went wrong.
    Written(String, u64, Result<(), String>),
}

fn load(path: &str) -> Result<(Image, bool), String> {
    let wrong = |e: &dyn std::fmt::Display| format!("{}: {e}", tr("Cannot open the file"));
    if rt::fs::stat(path).map_err(|e| wrong(&abi::err::name(e)))?.size > MOST_BYTES {
        return Err(tr("The picture is too large.").into());
    }
    let mut i = image::decode(&std::fs::read(path).map_err(|e| wrong(&e))?).map_err(|_| tr("Unsupported or damaged image"))?;
    let side = i.width.max(i.height);
    let large = side > MOST as u32;
    if large {
        let to = |v: u32| (u64::from(v) * MOST as u64 / u64::from(side)).max(1) as u32;
        i = i.scaled(to(i.width), to(i.height));
    }
    // The paper is white.
    let px = i.pixels.iter().map(|p| mix(0xff_ffff, *p, (p >> 24) as f32 / 255.0)).collect();
    Ok((Image { w: i.width as i32, h: i.height as i32, px }, large))
}

fn ending(path: &str) -> String {
    Path::new(path).extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase())
}

/// The bytes of a file whose name ends like this.
fn encode(image: &Image, ending: &str) -> Vec<u8> {
    let (w, h) = (image.w as u32, image.h as u32);
    if ending == "bmp" { image::encode_bmp(w, h, &image.px) } else { image::encode_png(w, h, &image.px) }
}

impl Paint {
    pub fn is_changed(&self) -> bool {
        self.now.number != self.saved
    }

    pub fn read(&mut self, path: String) {
        (self.busy, self.reads) = (true, true);
        let tell = self.news.0.clone();
        std::thread::spawn(move || {
            let got = load(&path);
            _ = tell.send(News::Read(path, got));
            waker().wake();
        });
    }

    /// Does something that ends the work on this picture, and asks first if that would be lost.
    pub fn begin(&mut self, ctx: &mut Context, what: After) {
        if self.is_changed() {
            (self.after, self.asks) = (Some(what), true);
        } else {
            self.go_on(ctx, what);
        }
    }

    fn go_on(&mut self, ctx: &mut Context, what: After) {
        match what {
            After::New => self.start(Image::new(800, 500, 0xff_ffff), None),
            After::Open => {
                ctx.choose_files(FileDialog::open("open").title(tr("Open")).kind(tr("Pictures"), &["png", "bmp", "jpg", "jpeg", "gif"]).starts_in(FOLDER))
            }
            After::Close => ctx.command(Command::Close),
        }
    }

    fn start(&mut self, image: Image, path: Option<String>) {
        self.settle();
        self.drag = None;
        self.count += 1;
        self.now = State { image, number: self.count };
        self.saved = self.count;
        self.history = History::default();
        self.path = path;
        self.wrong = None;
        self.view.reset();
    }

    pub fn save(&mut self, ctx: &mut Context, asks: bool) {
        // One at a time. What was wanted after it asks again if there is something new.
        if self.busy {
            return;
        }
        self.settle();
        // Only these two can be written.
        match self.path.clone().filter(|p| !asks && matches!(ending(p).as_str(), "png" | "bmp")) {
            Some(path) => self.write(path),
            None => {
                let name = self.path.as_deref().and_then(|p| Path::new(p).file_stem()).map_or("Untitled".into(), |n| n.to_string_lossy());
                let folder = self.path.as_deref().and_then(|p| Path::new(p).parent()).unwrap_or(Path::new(FOLDER));
                let ask = FileDialog::save("save").title(tr("Save as…")).kind("PNG", &["png"]).kind("BMP", &["bmp"]);
                ctx.choose_files(ask.starts_in(folder).file_name(format!("{name}.png")));
            }
        }
    }

    fn write(&mut self, path: String) {
        self.busy = true;
        let (state, tell) = (self.now.clone(), self.news.0.clone());
        std::thread::spawn(move || {
            // The old file stays until the new one is whole.
            let part = format!("{path}.new");
            let done = std::fs::write(&part, encode(&state.image, &ending(&path))).and_then(|()| std::fs::rename(&part, &path));
            if done.is_err() {
                _ = std::fs::remove_file(&part);
            }
            _ = tell.send(News::Written(path, state.number, done.map_err(|e| format!("{}: {e}", tr("Cannot save file")))));
            waker().wake();
        });
    }

    pub fn hear(&mut self, ctx: &mut Context) {
        if let Some(file) = ctx.chosen_files("open").and_then(|f| f.into_iter().next()) {
            self.read(file.to_string_lossy().into_owned());
        }
        if let Some(files) = ctx.chosen_files("save") {
            match files.into_iter().next().map(|f| f.to_string_lossy().into_owned()) {
                Some(p) if matches!(ending(&p).as_str(), "png" | "bmp") => self.write(p),
                Some(p) => self.write(format!("{p}.png")),
                None => self.after = None,
            }
        }
        while let Ok(n) = self.news.1.try_recv() {
            (self.busy, self.reads) = (false, false);
            match n {
                News::Read(path, Ok((image, smaller))) => {
                    // A smaller copy must not take the place of the file.
                    self.start(image, (!smaller).then_some(path));
                    if smaller {
                        self.wrong = Some(tr("The picture was made smaller, to 4096 pixels.").into());
                    }
                }
                News::Read(_, Err(e)) => self.wrong = Some(e),
                News::Written(path, number, Ok(())) => {
                    (self.path, self.saved, self.wrong) = (Some(path), number, None);
                    if let Some(a) = self.after.take() {
                        self.begin(ctx, a);
                    }
                }
                News::Written(_, _, Err(e)) => (self.wrong, self.after) = (Some(e), None),
            }
        }
        let name = self.path.as_deref().and_then(|p| p.rsplit('/').next()).unwrap_or(tr("Untitled"));
        let title = format!("{}{name}", if self.is_changed() { "• " } else { "" });
        if title != self.title {
            ctx.command(Command::SetTitle(title.clone()));
            self.title = title;
        }
    }

    /// The question whether to save.
    pub fn question(&mut self, ui: &mut Ui) {
        let answers = [tr("Cancel"), tr("Don't save"), tr("Save")];
        let asked = self.asks;
        match ui.alert(&mut self.asks, tr("Save this picture?"), tr("Your changes are lost otherwise."), &answers) {
            Some(2) => self.save(ui.ctx, false),
            Some(1) => {
                if let Some(a) = self.after.take() {
                    self.go_on(ui.ctx, a);
                }
            }
            Some(_) => self.after = None,
            None if asked && !self.asks => self.after = None,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_survive_a_file() {
        let mut i = Image::new(5, 3, 0x123456);
        i.px[7] = 0xfedcba;
        for e in ["png", "bmp"] {
            let back = image::decode(&encode(&i, e)).unwrap();
            assert!((back.width, back.height) == (5, 3) && back.pixels.iter().zip(&i.px).all(|(a, b)| a & 0xff_ffff == *b), "{e}");
        }
        assert_eq!((ending("/a/B.BMP"), ending("/a.x/b")), ("bmp".into(), String::new()));
    }
}
