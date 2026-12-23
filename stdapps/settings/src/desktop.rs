//! What lies behind the windows, the bar, and the windows themselves.

use abi::config;
use alovira::prelude::*;
use alovira::{FileDialog, ImageId, WALLPAPERS, decode, icons};

use crate::find::group;
use crate::{choose, choose_long, colors, get, row, set, slide, switch, switch_bit, wide_row};

/// The number of the picture that the user chose.
pub const OWN: i64 = 100;
pub const OWN_FILE: &str = "/home/wallpaper.png";

/// Grounds without a picture.
const GROUNDS: [(&str, u32); 6] = [("Slate", 0x1e1a21), ("Umber", 0x5a4038), ("Ink", 0x1f3a5f), ("Pine", 0x1f4d45), ("Plum", 0x4d2d5c), ("Bone", 0xefe6d8)];

/// Minutes between two pictures.
const SLIDES: [i64; 7] = [0, 5, 15, 30, 60, 180, 1440];

#[derive(Default)]
pub struct Desktop {
    thumbs: Vec<Option<ImageId>>,
    own: Option<ImageId>,
    pub wrong: Option<String>,
}

impl Desktop {
    pub fn pictures(&mut self, ctx: &mut Context) {
        let read = |path: String| std::fs::read(path).ok().and_then(|f| decode(&f));
        if self.thumbs.is_empty() {
            self.thumbs = WALLPAPERS.iter().map(|n| read(format!("/sys/wallpapers/{}-thumb.png", n.to_lowercase()))?.upload(ctx)).collect();
        }
        if let Some(old) = self.own.take() {
            ctx.remove_image(old);
        }
        self.own = read(OWN_FILE.into()).and_then(|p| p.upload(ctx));
    }

    pub fn page(&mut self, ui: &mut Ui) {
        group(ui, tr("Picture"));
        ui.section(tr("Picture"), |ui| self.picture(ui));
        if let Some(file) = ui.ctx.chosen_files("wallpaper").and_then(|f| f.into_iter().next()) {
            match own_picture(&file) {
                Ok(()) => {
                    set("wallpaper", OWN);
                    self.pictures(ui.ctx);
                }
                Err(e) => self.wrong = Some(e),
            }
        }
        ui.section(tr("How it lies there"), |ui| {
            if get(config::WALLPAPER) == OWN {
                choose_long(
                    ui,
                    tr("Size of your picture"),
                    "picture_fit",
                    config::PICTURE_FIT,
                    &[tr("Fills the screen"), tr("Seen as a whole"), tr("Its own size"), tr("Repeats")],
                );
            }
            slide(ui, tr("Darker"), "picture_dim", config::PICTURE_DIM, (0, 80), 5, "%");
            let mut all = SLIDES.to_vec();
            if !all.contains(&get(config::SLIDES)) {
                all.push(get(config::SLIDES));
            }
            let names: Vec<String> = all
                .iter()
                .map(|m| match m {
                    0 => tr("Never").into(),
                    1440 => tr("Every day").into(),
                    m if m % 60 == 0 => format!("{} {}", m / 60, tr("h")),
                    m => format!("{m} {}", tr("min")),
                })
                .collect();
            let mut now = all.iter().position(|m| *m == get(config::SLIDES)).unwrap_or(0);
            row(ui, tr("Another picture after"), |ui| {
                if ui.combo_sized(tr("Another picture after"), &mut now, &names, 130.0) {
                    set("slides", all[now]);
                }
            });
        });
        ui.section(tr("On the desktop"), |ui| {
            choose_long(ui, tr("Time"), "desk_clock", config::DESK_CLOCK, &[tr("Hidden"), tr("Lower left"), tr("In the middle"), tr("Upper right")]);
            choose(ui, tr("Files"), "desk_icons", config::DESK_ICONS, &[tr("Hidden"), tr("Small"), tr("Medium"), tr("Large")]);
        });
        group(ui, tr("Corners of the screen"));
        ui.section(tr("Corners of the screen"), |ui| {
            ui.secondary(tr("What happens when the pointer goes into a corner."));
            let words = [tr("Nothing"), tr("Apps"), tr("Now"), tr("Show the desktop"), tr("Lock the screen")];
            for (i, title) in [tr("Upper left"), tr("Upper right"), tr("Lower left"), tr("Lower right")].into_iter().enumerate() {
                let all = get(config::CORNERS);
                let mut now = ((all >> (4 * i) & 0xf) as usize).min(words.len() - 1);
                row(ui, title, |ui| {
                    if ui.combo_sized(title, &mut now, &words, 170.0) {
                        set("corners", all & !(0xf << (4 * i)) | (now as i64) << (4 * i));
                    }
                });
            }
        });
    }

    fn picture(&mut self, ui: &mut Ui) {
        let now = get(config::WALLPAPER);
        let columns = if ui.available_width() < 420.0 { 2 } else { 3 };
        let own = self.own.map(|i| (OWN, "Your picture", Some(i)));
        let all: Vec<_> = WALLPAPERS.iter().enumerate().map(|(i, n)| (i as i64, *n, self.thumbs.get(i).copied().flatten())).chain(own).collect();
        for line in 0..all.len().div_ceil(columns) {
            ui.grid(columns, 12.0, |ui, i| {
                let Some((number, name, image)) = all.get(line * columns + i) else { return };
                if thumbnail(ui, tr(name), *image, now == *number) {
                    set("wallpaper", *number);
                }
            });
        }
        wide_row(ui, tr("Only a color"), 300.0, |ui| {
            let ground = Color::hex(get(config::GROUND) as u32);
            let color = match colors(ui, tr("A color of your own"), ground, &GROUNDS, now == config::PLAIN) {
                Some(Ok(i)) => i64::from(GROUNDS[i].1),
                Some(Err(own)) => own,
                None => return,
            };
            set("ground", color);
            if now != config::PLAIN {
                set("wallpaper", config::PLAIN);
            }
        });
        ui.row(|ui| {
            if ui.add(Button::new(tr("Choose a picture…")).icon(icons::FOLDER_OPEN)).clicked {
                ui.ctx.choose_files(
                    FileDialog::open("wallpaper").title(tr("Choose a picture")).kind(tr("Pictures"), &["png", "bmp"]).starts_in("/home/Pictures"),
                );
            }
        });
    }
}

pub fn bar(ui: &mut Ui) {
    use config::show;
    ui.section(tr("Place"), |ui| {
        choose(ui, tr("Edge of the screen"), "bar_top", config::BAR_TOP, &[tr("Below"), tr("Above")]);
        choose(ui, tr("Size"), "bar_size", config::BAR_SIZE, &[tr("Small"), tr("Medium"), tr("Large")]);
        choose(ui, tr("Apps in the bar"), "bar_centered", config::BAR_CENTERED, &[tr("At the left"), tr("In the middle")]);
        choose(ui, tr("Color"), "bar_follows", config::BAR_FOLLOWS, &[tr("Always dark"), tr("Like the apps")]);
        switch(ui, tr("Hide it while it is not used"), "bar_hides", config::BAR_HIDES);
    });
    ui.section(tr("What it shows"), |ui| {
        for (title, bit) in [
            ("Names of the apps", show::NAMES),
            ("Language of the keyboard", show::KEYBOARD),
            ("Network", show::NETWORK),
            ("Sound", show::SOUND),
            ("Battery", show::BATTERY),
            ("Date", show::DATE),
            ("Seconds", show::SECONDS),
        ] {
            switch_bit(ui, tr(title), "bar_shows", config::BAR_SHOWS, bit);
        }
    });
}

pub fn windows(ui: &mut Ui) {
    ui.section(tr("Look"), |ui| {
        choose(ui, tr("Buttons of windows"), "buttons_left", config::BUTTONS_LEFT, &[tr("At the right"), tr("At the left")]);
        slide(ui, tr("Shadows"), "shadows", config::SHADOWS, (0, 200), 10, "%");
        switch(ui, tr("What is behind shines through"), "window_glass", config::WINDOW_GLASS);
        ui.caption(tr("That is for windows you open from now on. They take a little longer to draw."));
    });
    ui.section(tr("Behavior"), |ui| {
        switch(ui, tr("Fill a half when dragged to an edge"), "snap", config::SNAP);
        switch(ui, tr("The keyboard follows the pointer"), "focus_follows", config::FOCUS_FOLLOWS);
    });
}

/// Keeps a copy of the picture, so that it stays when the file goes away.
fn own_picture(file: &std::path::Path) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", tr("Cannot read the picture")))?;
    if decode(&bytes).is_none() {
        return Err(tr("Ochre cannot show this picture. PNG and BMP files work.").into());
    }
    std::fs::write(OWN_FILE, bytes).map_err(|e| format!("{}: {e}", tr("Cannot keep the picture")))
}

/// A small picture with its name below it.
fn thumbnail(ui: &mut Ui, name: &str, image: Option<ImageId>, chosen: bool) -> bool {
    let id = ui.name(("thumbnail", name));
    let width = ui.available_width();
    let r = ui.allocate_response(id, vec2(width, (width * 0.58).round() + 24.0), Sense::Click);
    ui.focusable(&r);
    let picture = rect(r.rect.min.x, r.rect.min.y, width, r.rect.height() - 24.0);
    let (fill, accent, ink) = (ui.surface.fill(), ui.ctx.theme.accent, if chosen { ui.surface.text() } else { ui.surface.secondary() });
    let round = ui.ctx.theme.corners(10.0, picture.size());
    match image {
        Some(i) => ui.painter().image(picture, round, i),
        None => ui.painter().fill(picture, round, fill),
    }
    if chosen || r.hovered {
        ui.painter().stroke(picture.expand(if chosen { 2.0 } else { 0.0 }), round, if chosen { 2.5 } else { 1.0 }, if chosen { accent } else { ink });
    }
    let style = ui.ctx.theme.caption();
    let l = ui.layout_text(name, &style.max_lines(1), Some(width));
    ui.painter().text_centered(rect(picture.min.x, picture.max.y + 4.0, width, 20.0), &l, ink, 1.0);
    ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Button, r.rect, name).selected(chosen));
    r.clicked
}
