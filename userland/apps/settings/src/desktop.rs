//! What lies behind the windows, the bar, and the windows themselves.

use abi::config;
use alovira::prelude::*;
use alovira::{FileDialog, ImageId, WALLPAPERS, decode, icons};

use crate::find::group;
use crate::rows;
use crate::{choose, choose_long, colors, get, mini, row, set, slide, switch, switch_bit, undo};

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
        let own = read(OWN_FILE.into()).and_then(|p| {
            let shape = p.width as f32 / p.height.max(1) as f32;
            Some((p.upload(ctx)?, shape))
        });
        self.own = own.map(|o| o.0);
        mini::keep(mini::Pictures { thumbs: self.thumbs.clone(), own });
    }

    pub fn page(&mut self, ui: &mut Ui) {
        mini::scene(ui, |ui| {
            let now = get(config::WALLPAPER);
            ui.strong(tr(mini::name_of(now)));
            slide(ui, tr("Darker"), "picture_dim", config::PICTURE_DIM, (0, 80), 5, "%");
            group(ui, tr("Only a color"));
            ui.caption(tr("Only a color"));
            ui.row(|ui| {
                let ground = Color::hex(get(config::GROUND) as u32);
                let color = match colors(ui, tr("A color of your own"), ground, &GROUNDS, now == config::PLAIN) {
                    Some(Ok(i)) => i64::from(GROUNDS[i].1),
                    Some(Err(own)) => own,
                    None => return,
                };
                undo::call("Only a color");
                set("ground", color);
                if now != config::PLAIN {
                    set("wallpaper", config::PLAIN);
                }
            });
        });
        group(ui, tr("Picture"));
        rows::section(ui, tr("Picture"), |ui| self.picture(ui));
        if let Some(file) = ui.ctx.chosen_files("wallpaper").and_then(|f| f.into_iter().next()) {
            match own_picture(&file) {
                Ok(()) => {
                    set("wallpaper", OWN);
                    self.pictures(ui.ctx);
                }
                Err(e) => self.wrong = Some(e),
            }
        }
        rows::section(ui, tr("On the desktop"), |ui| {
            choose_long(ui, tr("Time"), "desk_clock", config::DESK_CLOCK, &[tr("Hidden"), tr("Lower left"), tr("In the middle"), tr("Upper right")]);
            choose(ui, tr("Files"), "desk_icons", config::DESK_ICONS, &[tr("Hidden"), tr("Small"), tr("Medium"), tr("Large")]);
            rows::door(ui, "Corners of the screen", tr("What happens when the pointer goes into a corner."), "");
        });
    }

    fn picture(&mut self, ui: &mut Ui) {
        let now = get(config::WALLPAPER);
        let columns = if ui.available_width() < 420.0 { 2 } else { 4 };
        let own = self.own.map(|_| (OWN, "Your picture"));
        let all: Vec<_> = WALLPAPERS.iter().enumerate().map(|(i, n)| (i as i64, *n)).chain(own).collect();
        ui.spacing = 12.0;
        ui.space(4.0);
        for line in 0..(all.len() + 1).div_ceil(columns) {
            ui.grid(columns, 14.0, |ui, i| match all.get(line * columns + i) {
                Some((number, name)) => {
                    if mini::choice(ui, tr(name), now == *number, |ui, r| thumbnail(ui, r, *number)) {
                        set("wallpaper", *number);
                    }
                }
                None if line * columns + i == all.len() => {
                    if mini::choice(ui, tr("Choose a picture…"), false, other) {
                        ui.ctx.choose_files(
                            FileDialog::open("wallpaper").title(tr("Choose a picture")).kind(tr("Pictures"), &["png", "bmp"]).starts_in("/home/Pictures"),
                        );
                    }
                }
                None => {}
            });
        }
        ui.spacing = 8.0;
        if now == OWN {
            choose_long(
                ui,
                tr("Size of your picture"),
                "picture_fit",
                config::PICTURE_FIT,
                &[tr("Fills the screen"), tr("Seen as a whole"), tr("Its own size"), tr("Repeats")],
            );
        }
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
    }
}

/// What each corner of the screen does.
pub fn corners(ui: &mut Ui) {
    group(ui, tr("Corners of the screen"));
    rows::card(ui, |ui| {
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
    ui.caption(tr("What happens when the pointer goes into a corner."));
}

pub fn bar(ui: &mut Ui) {
    use config::show;
    mini::scene(ui, |ui| {
        group(ui, tr("Edge of the screen"));
        ui.caption(tr("Edge of the screen"));
        mini::choices(ui, "bar_top", config::BAR_TOP, &[(tr("Below"), 0), (tr("Above"), 1)], 2);
    });
    rows::section(ui, tr("Place"), |ui| {
        choose(ui, tr("Size"), "bar_size", config::BAR_SIZE, &[tr("Small"), tr("Medium"), tr("Large")]);
        choose(ui, tr("Apps in the bar"), "bar_centered", config::BAR_CENTERED, &[tr("At the left"), tr("In the middle")]);
        choose(ui, tr("Color"), "bar_follows", config::BAR_FOLLOWS, &[tr("Always dark"), tr("Like the apps")]);
        switch(ui, tr("Hide it while it is not used"), "bar_hides", config::BAR_HIDES);
    });
    rows::section(ui, tr("What it shows"), |ui| {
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
    mini::scene(ui, |ui| {
        group(ui, tr("Buttons of windows"));
        ui.caption(tr("Buttons of windows"));
        mini::choices(ui, "buttons_left", config::BUTTONS_LEFT, &[(tr("At the left"), 1), (tr("At the right"), 0)], 2);
    });
    rows::section(ui, tr("Look"), |ui| {
        slide(ui, tr("Shadows"), "shadows", config::SHADOWS, (0, 200), 10, "%");
        switch(ui, tr("What is behind shines through"), "window_glass", config::WINDOW_GLASS);
    });
    rows::section(ui, tr("Behavior"), |ui| {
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

/// One of the pictures, as it would fill the screen.
fn thumbnail(ui: &mut Ui, r: Rect, number: i64) {
    let round = ui.ctx.theme.corners(r.width().sqrt() * 0.62, r.size());
    let fill = ui.surface.fill();
    match mini::picture(number) {
        Some((image, shape)) => ui.painter().image_part(r, round, image, mini::cover(r.size(), shape), Color::WHITE),
        None => ui.painter().fill(r, round, fill),
    }
}

/// The place where another picture could be.
fn other(ui: &mut Ui, r: Rect) {
    let round = ui.ctx.theme.corners(r.width().sqrt() * 0.62, r.size());
    let (fill, line, ink) = (ui.surface.fill(), ui.surface.separator(), ui.surface.secondary());
    ui.painter().fill(r, round, fill);
    ui.painter().stroke(r, round, 1.0, line);
    ui.painter().icon(r.center(), 22.0, icons::PLUS, ink);
}
