//! How everything looks: colors, materials, letters and motion.

use abi::config;
use alovira::prelude::*;
use alovira::{ACCENTS, FileDialog, OWN_FONT, icons};

use crate::find::group;
use crate::looks::{self, Kept};
use crate::rows::{self, Row};
use crate::{choose_long, colors, get, mini, row, set, slide, switch, times, undo};

pub struct Look {
    kept: Vec<Kept>,
    name: String,
    pub wrong: Option<String>,
}

impl Look {
    pub fn new() -> Self {
        Self { kept: looks::read(), name: String::new(), wrong: None }
    }

    pub fn page(&mut self, ui: &mut Ui) {
        mini::scene(ui, |ui| {
            group(ui, tr("Mode"));
            let theme = get(config::THEME);
            ui.grid(2, 12.0, |ui, i| {
                let value = theme & !1 | i as i64;
                let name = [tr("Light"), tr("Dark")][i];
                if mini::choice(ui, name, theme == value, |ui, r| mini::desk(ui, r, &mini::with(&[(config::THEME, value)]))) {
                    set("theme", value);
                }
            });
            ui.space(4.0);
            group(ui, tr("Accent color"));
            ui.caption(tr("Accent color"));
            ui.flow(1, |ui, _| _ = ui.row(accent));
        });
        group(ui, tr("Looks"));
        rows::section(ui, tr("Looks"), |ui| self.looks(ui));
        rows::section(ui, tr("Colors"), |ui| {
            times(ui, tr("Dark in the evening"), "dark_times", config::DARK_TIMES, tr("Off"), (19 * 60, 6 * 60));
            switch(ui, tr("Take it from the picture"), "accent_follows", config::ACCENT_FOLLOWS);
            rows::door(ui, "Surfaces", tr("What everything is made of, and how round it is."), tr(material()));
            let moves = get(config::EFFECTS) == 1;
            rows::door(ui, "Motion", tr("How fast things move, or not at all."), tr(if moves { "On" } else { "Off" }));
        });
        rows::section(ui, tr("Letters"), |ui| {
            let mut font = get(config::FONT) as usize;
            let own = std::path::Path::new(OWN_FONT).exists();
            let names = ["Noto Sans", "Noto Sans Mono", tr("Your font")];
            row(ui, tr("Font"), |ui| {
                if ui.combo_sized(tr("Font"), &mut font, &names[..if own { 3 } else { 2 }], 170.0) {
                    set("font", font as i64);
                }
                if ui.add(Button::icon_only(icons::FOLDER_OPEN)).tooltip(ui, tr("Use a font file…")).clicked {
                    ui.ctx.choose_files(FileDialog::open("font").title(tr("Use a font file")).kind(tr("Fonts"), &["ttf", "otf"]).starts_in("/home/Downloads"));
                }
            });
            slide(ui, tr("Text size"), "text_size", config::TEXT_SIZE, (80, 160), 5, "%");
            sample(ui);
            switch(ui, tr("Stronger lines and text"), "contrast", config::CONTRAST);
        });
        if let Some(file) = ui.ctx.chosen_files("font").and_then(|f| f.into_iter().next()) {
            match own_font(ui, &file) {
                Ok(()) => set("font", 2),
                Err(e) => self.wrong = Some(e),
            }
        }
    }

    /// Everything at once: looks that come with the system, and those that the user kept.
    fn looks(&mut self, ui: &mut Ui) {
        ui.caption(tr("Colors, surfaces, letters, the bar and windows, all at once."));
        let columns = if ui.available_width() < 420.0 { 2 } else { 4 };
        ui.spacing = 12.0;
        for line in 0..looks::MADE.len().div_ceil(columns) {
            ui.grid(columns, 14.0, |ui, i| {
                let Some((name, values)) = looks::MADE.get(line * columns + i) else { return };
                let now = looks::is_now(values.iter().copied());
                if mini::choice(ui, tr(name), now, |ui, r| mini::look(ui, r, values)) {
                    undo::call("Looks");
                    looks::first();
                    values.iter().for_each(|(name, v)| set(name, *v));
                }
            });
        }
        ui.spacing = 8.0;
        let mut gone = None;
        // An empty row would leave a gap.
        if !self.kept.is_empty() {
            ui.flow(self.kept.len(), |ui, i| {
                let k = &self.kept[i];
                let r =
                    ui.add(Chip::new(k.name.as_str()).icon(icons::STAR).selected(looks::is_now(k.values.iter().map(|(n, v)| (n.as_str(), *v)))).removable());
                if r.changed {
                    gone = Some(i);
                } else if r.clicked {
                    undo::call("Looks");
                    k.values.iter().for_each(|(name, v)| set(name, *v));
                }
            });
        }
        if let Some(i) = gone {
            looks::forget(&self.kept[i].name);
            self.kept = looks::read();
        }
        rows::fold(ui, "Keep the look you have now", tr("Under a name, to come back to it."), "", |ui| self.keep(ui));
    }

    fn keep(&mut self, ui: &mut Ui) {
        ui.row(|ui| {
            let width = (ui.available_width() - 100.0).clamp(100.0, 260.0);
            let field = ui.add(TextField::new(tr("Name for the look you have now"), &mut self.name).width(width).max_length(40));
            let keep = ui.enabled(looks::is_name(&self.name), |ui| ui.add(Button::new(tr("Keep it"))).clicked);
            if keep || (field.submitted(ui) && looks::is_name(&self.name)) {
                match looks::keep(&std::mem::take(&mut self.name)) {
                    Ok(()) => {
                        self.kept = looks::read();
                        rows::unfold(ui.ctx, "Keep the look you have now", false);
                    }
                    Err(e) => self.wrong = Some(format!("{}: {e}", tr("Cannot keep it"))),
                }
            }
        });
    }
}

/// What everything is made of, in English.
fn material() -> &'static str {
    Finish::ALL.get(get(config::MATERIAL) as usize).unwrap_or(&Finish::ALL[0]).0
}

fn accent(ui: &mut Ui) {
    let now = ui.ctx.theme.accent;
    let theme = get(config::THEME);
    match colors(ui, tr("A color of your own"), now, &ACCENTS, true) {
        Some(Ok(i)) => {
            undo::call("Accent color");
            set("accent_follows", 0);
            set("accent", 0);
            set("theme", theme & 1 | (i as i64) << 4);
        }
        Some(Err(own)) => {
            undo::call("Accent color");
            set("accent_follows", 0);
            set("accent", config::OWN_COLOR | own);
        }
        None => {}
    }
}

/// The deeper pages: what surfaces are made of, and how things move.
pub fn deeper(ui: &mut Ui, which: &str) {
    if which == "Motion" {
        rows::section(ui, tr("Animations and transparency"), |ui| {
            switch(ui, tr("Animations and transparency"), "effects", config::EFFECTS);
            slide(ui, tr("Speed"), "motion_speed", config::MOTION_SPEED, (50, 300), 10, "%");
            slide(ui, tr("Bounce"), "bounce", config::BOUNCE, (0, 200), 10, "%");
            moving(ui);
        });
        return;
    }
    mini::scene(ui, |ui| {
        choose_long(ui, tr("Made of"), "material", config::MATERIAL, &Finish::ALL.map(|f| tr(f.0)));
        slide(ui, tr("Tint of glass"), "glass_tint", config::GLASS_TINT, (0, 100), 5, "%");
        slide(ui, tr("Round corners"), "roundness", config::ROUNDNESS, (0, 150), 10, "%");
    });
    rows::section(ui, tr("So it looks"), |ui| {
        ui.space(4.0);
        ui.flow(4, |ui, i| match i {
            0 => _ = ui.add(Button::new(tr("Button"))),
            1 => _ = ui.add(Button::new(tr("Continue")).prominent()),
            2 => _ = ui.add(Chip::new(tr("Chosen")).selected(true)),
            _ => {
                let mut now = 0;
                ui.add(Segmented::new(&mut now, &[tr("Small"), tr("Medium"), tr("Large")]).fit());
            }
        });
        ui.space(4.0);
    });
}

/// Letters in the size and the font that programs have now, also Thai ones.
fn sample(ui: &mut Ui) {
    let (body, fill, ink) = (ui.ctx.theme.body(), ui.surface.fill(), ui.surface.text());
    let l = ui.layout_text("Ochre  ·  Aa Bb Cc 123  ·  สวัสดี กขค ๑๒๓", &body, Some(ui.available_width() - 24.0));
    let r = ui.allocate(vec2(ui.available_width(), l.size.y + 18.0));
    let round = ui.ctx.theme.corners(9.0, r.size());
    ui.painter().fill(r, round, fill);
    ui.painter().text(vec2(r.min.x + 12.0, r.min.y + 9.0), &l, ink);
}

/// Something that moves as everything does, whenever the speed changes or when it is clicked.
fn moving(ui: &mut Ui) {
    Row::new(tr("Try it")).help(tr("A click moves it.")).show(ui, |ui| {
        let id = Id::new("moving");
        let r = ui.allocate_response(id, vec2(200.0, 36.0), Sense::Click);
        ui.focusable(&r);
        let now = (get(config::MOTION_SPEED), get(config::BOUNCE), get(config::EFFECTS));
        let (mut there, before) = ui.ctx.try_get::<(bool, (i64, i64, i64))>(id).unwrap_or((false, now));
        there ^= r.clicked || before != now;
        ui.ctx.set(id, (there, now));
        let t = ui.ctx.animate(id.with("at"), f32::from(there), Motion::new(0.5, 0.55));
        let (fill, accent) = (ui.surface.fill(), ui.ctx.theme.accent);
        let round = ui.ctx.theme.corners(10.0, r.rect.size());
        let at = rect(r.rect.min.x + 26.0 + t * (r.rect.width() - 80.0), r.rect.min.y + 4.0, 28.0, 28.0);
        let mut p = ui.painter();
        p.fill(r.rect, round, fill);
        p.fill(at, 8.0, accent);
        ui.focus_ring(id, r.rect, round);
        ui.describe(|| alovira::access::AccessNode::new(id, alovira::access::Role::Button, r.rect, tr("Try it")));
    });
}

/// Keeps a copy of a font file, if it is one.
fn own_font(ui: &mut Ui, file: &std::path::Path) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", tr("Cannot read the font")))?;
    if ui.ctx.text.add_font(bytes.clone()).is_empty() {
        return Err(tr("This is not a font that Ochre can use. TTF and OTF files work.").into());
    }
    std::fs::write(OWN_FONT, bytes).map_err(|e| format!("{}: {e}", tr("Cannot keep the font")))
}
