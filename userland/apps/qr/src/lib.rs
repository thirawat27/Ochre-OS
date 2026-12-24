//! QR Maker: a text, an address or the access to a Wi-Fi as a code that telephones read, to show or
//! to save as a picture.

mod code;

use alovira::prelude::*;
use alovira::{FileDialog, icons, kit};

use code::{Code, Strength};

/// Pixels of a saved picture are at least this many in a row.
const SAVED: usize = 1000;
const FOLDER: &str = "/home/Pictures";

fn log(s: &str) {
    rt::log(&format!("qr: {s}"));
}

#[derive(Default)]
struct Wifi {
    name: String,
    password: String,
    /// WPA, WEP, or none.
    kind: usize,
    hidden: bool,
}

impl Wifi {
    /// What telephones know as the access to a network. Nothing without a name.
    fn text(&self) -> String {
        let safe = |t: &str| t.chars().flat_map(|c| r#"\;,:""#.contains(c).then_some('\\').into_iter().chain([c])).collect::<String>();
        if self.name.is_empty() {
            return String::new();
        }
        let kind = ["WPA", "WEP", "nopass"][self.kind];
        let password = if self.kind == 2 { String::new() } else { format!("P:{};", safe(&self.password)) };
        format!("WIFI:T:{kind};S:{};{password}{};", safe(&self.name), if self.hidden { "H:true;" } else { "" })
    }
}

/// An address as a telephone opens it: one without a beginning is a page of the web.
fn address(text: &str) -> String {
    let t = text.trim();
    let begins = t.split_once(':').is_some_and(|(b, rest)| {
        let letters = b.starts_with(|c: char| c.is_ascii_alphabetic()) && b.chars().all(|c| c.is_ascii_alphanumeric() || "+-".contains(c));
        // "localhost:80" has a port there, "tel:191" does not.
        letters && (rest.starts_with("//") || ["mailto", "tel", "sms", "geo"].contains(&b.to_ascii_lowercase().as_str()))
    });
    if t.is_empty() || begins { t.to_owned() } else { format!("https://{t}") }
}

struct Maker {
    kind: usize,
    text: String,
    link: String,
    wifi: Wifi,
    strength: usize,
    /// What the code was made of, the code, and its picture.
    made: Option<(String, usize)>,
    code: Option<Code>,
    image: Option<ImageId>,
    trouble: Option<String>,
}

impl Maker {
    fn contents(&self) -> String {
        match self.kind {
            0 => self.text.clone(),
            1 => address(&self.link),
            _ => self.wifi.text(),
        }
    }

    fn make(&mut self, ctx: &mut Context) {
        let wanted = (self.contents(), self.strength);
        if self.made.as_ref() == Some(&wanted) {
            return;
        }
        let strength = [Strength::Low, Strength::Medium, Strength::Quarter, Strength::High][wanted.1];
        self.code = if wanted.0.is_empty() { None } else { Code::new(&wanted.0, strength) };
        if let Some(code) = &self.code {
            // Large enough that it stays sharp when it is drawn in another size.
            let (side, dark) = code.pixels(800_usize.div_ceil(code.side + 8));
            let rgba = dark.iter().flat_map(|d| if *d { [0, 0, 0, 255] } else { [255; 4] }).collect();
            match self.image {
                Some(i) => _ = ctx.update_image(i, side as u32, side as u32, rgba),
                None => self.image = ctx.add_image(side as u32, side as u32, rgba),
            }
        }
        self.made = Some(wanted);
    }

    fn save(&mut self, ui: &mut Ui, path: &str) {
        let Some(code) = &self.code else { return };
        let (side, dark) = code.pixels(SAVED.div_ceil(code.side + 8));
        let pixels: Vec<u32> = dark.iter().map(|d| if *d { 0 } else { 0xff_ffff }).collect();
        match std::fs::write(path, image::encode_png(side as u32, side as u32, &pixels)) {
            Ok(()) => {
                log(&format!("saved {path}"));
                ui.toast(format!("{}: {path}", tr("Saved")));
            }
            Err(e) => {
                log(&format!("cannot save {path}: {e}"));
                self.trouble = Some(format!("{path}\n{e}"));
            }
        }
    }

    fn ask(&self, ctx: &mut Context) {
        let folder = if std::path::Path::new(FOLDER).is_dir() { FOLDER } else { "/home" };
        ctx.choose_files(FileDialog::save("png").title(tr("Save as…")).starts_in(folder).file_name("qr.png").kind("PNG", &["png"]));
    }

    fn form(&mut self, ui: &mut Ui) {
        ui.spacing = 10.0;
        let width = ui.available_width();
        ui.add(Segmented::new(&mut self.kind, &[tr("Text"), tr("Link"), "Wi-Fi"]).width(width));
        match self.kind {
            0 => _ = ui.add(TextField::new(tr("Type or paste a text"), &mut self.text).name(tr("Text")).rows(6).width(width).max_length(8000)),
            1 => _ = ui.add(TextField::new("example.com", &mut self.link).name(tr("Link")).icon(icons::LINK).width(width).max_length(4000)),
            _ => {
                ui.add(TextField::new(tr("Name of the network"), &mut self.wifi.name).icon(icons::WIFI).width(width).max_length(64));
                ui.add(Segmented::new(&mut self.wifi.kind, &["WPA", "WEP", tr("No password")]).width(width));
                if self.wifi.kind != 2 {
                    ui.add(TextField::new(tr("Password"), &mut self.wifi.password).password().width(width).max_length(128));
                }
                ui.setting(tr("The network hides its name"), |ui| ui.add(Toggle::new(tr("The network hides its name"), &mut self.wifi.hidden).hide_label()));
            }
        }
        ui.space(6.0);
        ui.label(tr("Strength"));
        ui.add(Segmented::new(&mut self.strength, &["7%", "15%", "25%", "30%"]).width(width));
        ui.caption(tr("So much of the code may be dirty or covered. A stronger code is larger."));
        ui.space(6.0);
        ui.row(|ui| {
            if ui.enabled(self.code.is_some(), |ui| {
                ui.add(Button::new(tr("Save as a picture…")).icon(icons::DOWNLOAD).prominent()).tooltip(ui, "Ctrl+S").clicked
            }) {
                self.ask(ui.ctx);
            }
        });
    }

    /// The code as large as the place allows, on white in every theme, because cameras need it so.
    fn picture(&self, ui: &mut Ui, r: Rect) {
        match (&self.code, self.image) {
            (Some(_), Some(image)) => {
                let side = r.width().min(r.height()).min(440.0);
                ui.painter().image(Rect::from_center_size(r.center(), Vec2::splat(side)), Corners::Smooth(16.0), image);
            }
            _ => {
                let long = self.made.as_ref().is_some_and(|m| !m.0.is_empty());
                let (title, text) = if long {
                    (tr("This is too much for a code"), tr("Make it shorter, or choose less strength."))
                } else {
                    (tr("Nothing to show yet"), tr("The code appears as soon as something is written."))
                };
                let id = ui.id().with("nothing");
                ui.at(id, r, |ui| _ = kit::empty(ui, if long { icons::WARNING } else { icons::QR_CODE }, title, text, None));
            }
        }
    }
}

impl Program for Maker {
    fn ui(&mut self, ui: &mut Ui) {
        if let Some(p) = ui.ctx.chosen_files("png").and_then(|p| p.into_iter().next()) {
            self.save(ui, &p.to_string_lossy());
        }
        if self.code.is_some() && ui.ctx.input.take_shortcut('s') {
            self.ask(ui.ctx);
        }
        self.make(ui.ctx);
        let (all, id) = (ui.area(), ui.id());
        if kit::is_narrow(ui) {
            Scroll::vertical().id("narrow").show(ui, |ui| {
                ui.padded(16.0, |ui| {
                    let r = ui.allocate(vec2(ui.available_width(), 240.0));
                    self.picture(ui, r);
                    self.form(ui);
                })
            });
        } else {
            let side = 340.0;
            ui.at(id.with("form"), rect(all.min.x, all.min.y, side, all.height()), |ui| {
                Scroll::vertical().id("form").show(ui, |ui| ui.padded(20.0, |ui| self.form(ui)));
            });
            self.picture(ui, rect(all.min.x + side + 20.0, all.min.y + 20.0, all.width() - side - 40.0, all.height() - 40.0));
        }
        if let Some(text) = self.trouble.take() {
            let mut open = true;
            if ui.alert(&mut open, tr("Cannot save file"), &text, &[tr("OK")]).is_none() && open {
                self.trouble = Some(text);
            }
        }
        // What was typed in this frame has its code in the next.
        if self.made.as_ref() != Some(&(self.contents(), self.strength)) {
            ui.ctx.request_repaint();
        }
    }
}

pub fn main() {
    alovira::add_words(include_str!("th.txt"));
    let text = rt::args().join(" ");
    let maker = Maker { kind: 0, text, link: String::new(), wifi: Wifi::default(), strength: 1, made: None, code: None, image: None, trouble: None };
    App::new("QR Maker").size(800.0, 500.0).run_program(maker);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telephones_understand_the_network() {
        let mut w = Wifi { name: r#"My "Home"; 5G"#.into(), password: r"a:b,c\d".into(), ..Wifi::default() };
        assert_eq!(w.text(), r#"WIFI:T:WPA;S:My \"Home\"\; 5G;P:a\:b\,c\\d;;"#);
        (w.kind, w.hidden) = (2, true);
        assert_eq!(w.text(), r#"WIFI:T:nopass;S:My \"Home\"\; 5G;H:true;;"#);
        w.name.clear();
        assert_eq!(w.text(), "");
    }

    #[test]
    fn addresses_have_a_beginning() {
        for (t, a) in [
            ("example.com/a", "https://example.com/a"),
            (" http://a.b ", "http://a.b"),
            ("localhost:80", "https://localhost:80"),
            ("mailto:a@b.c", "mailto:a@b.c"),
            ("tel:191", "tel:191"),
            (" ", ""),
        ] {
            assert_eq!(address(t), a);
        }
    }
}
