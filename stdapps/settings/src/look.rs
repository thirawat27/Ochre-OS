//! How everything looks: colors, materials, letters and motion.

use abi::config;
use alovira::prelude::*;
use alovira::{ACCENTS, FileDialog, OWN_FONT, icons};

use crate::find::group;
use crate::looks::{self, Kept};
use crate::{choose_long, colors, get, row, set, slide, switch, times, wide_row};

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
        group(ui, tr("Looks"));
        ui.section(tr("Looks"), |ui| self.looks(ui));
        ui.section(tr("Colors"), |ui| {
            let theme = get(config::THEME);
            let mut dark = (theme & 1) as usize;
            row(ui, tr("Mode"), |ui| {
                if ui.add(Segmented::new(&mut dark, &[tr("Light"), tr("Dark")]).fit()).changed {
                    set("theme", theme & !1 | dark as i64);
                }
            });
            times(ui, tr("Dark in the evening"), "dark_times", config::DARK_TIMES, tr("Off"), (19 * 60, 6 * 60));
            wide_row(ui, tr("Accent color"), 300.0, |ui| {
                let now = ui.ctx.theme.accent;
                match colors(ui, tr("A color of your own"), now, &ACCENTS, true) {
                    Some(Ok(i)) => {
                        set("accent_follows", 0);
                        set("accent", 0);
                        set("theme", theme & 1 | (i as i64) << 4);
                    }
                    Some(Err(own)) => {
                        set("accent_follows", 0);
                        set("accent", config::OWN_COLOR | own);
                    }
                    None => {}
                }
            });
            switch(ui, tr("Take it from the picture"), "accent_follows", config::ACCENT_FOLLOWS);
        });
        ui.section(tr("Surfaces"), |ui| {
            choose_long(ui, tr("Made of"), "material", config::MATERIAL, &Finish::ALL.map(|f| tr(f.0)));
            slide(ui, tr("Tint of glass"), "glass_tint", config::GLASS_TINT, (0, 100), 5, "%");
            slide(ui, tr("Round corners"), "roundness", config::ROUNDNESS, (0, 150), 10, "%");
        });
        ui.section(tr("Letters"), |ui| {
            let mut font = get(config::FONT) as usize;
            let own = std::path::Path::new(OWN_FONT).exists();
            let names = ["Noto Sans", "Noto Sans Mono", tr("Your font")];
            row(ui, tr("Font"), |ui| {
                if ui.combo_sized(tr("Font"), &mut font, &names[..if own { 3 } else { 2 }], 170.0) {
                    set("font", font as i64);
                }
            });
            slide(ui, tr("Text size"), "text_size", config::TEXT_SIZE, (80, 160), 5, "%");
            switch(ui, tr("Stronger lines and text"), "contrast", config::CONTRAST);
            if ui.add(Button::new(tr("Use a font file…")).icon(icons::FOLDER_OPEN)).clicked {
                ui.ctx.choose_files(FileDialog::open("font").title(tr("Use a font file")).kind(tr("Fonts"), &["ttf", "otf"]).starts_in("/home/Downloads"));
            }
        });
        if let Some(file) = ui.ctx.chosen_files("font").and_then(|f| f.into_iter().next()) {
            match own_font(ui, &file) {
                Ok(()) => set("font", 2),
                Err(e) => self.wrong = Some(e),
            }
        }
        ui.section(tr("Motion"), |ui| {
            switch(ui, tr("Animations and transparency"), "effects", config::EFFECTS);
            slide(ui, tr("Speed"), "motion_speed", config::MOTION_SPEED, (50, 300), 10, "%");
            slide(ui, tr("Bounce"), "bounce", config::BOUNCE, (0, 200), 10, "%");
        });
    }

    /// Everything at once: looks that come with the system, and those that the user kept.
    fn looks(&mut self, ui: &mut Ui) {
        ui.secondary(tr("Colors, surfaces, letters, the bar and windows, all at once."));
        ui.flow(looks::MADE.len(), |ui, i| {
            let (name, values) = looks::MADE[i];
            if ui.add(Chip::new(tr(name)).selected(looks::is_now(values.iter().copied()))).clicked {
                looks::first();
                values.iter().for_each(|(name, v)| set(name, *v));
            }
        });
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
                    k.values.iter().for_each(|(name, v)| set(name, *v));
                }
            });
        }
        if let Some(i) = gone {
            looks::forget(&self.kept[i].name);
            self.kept = looks::read();
        }
        ui.row(|ui| {
            let width = (ui.available_width() - 100.0).clamp(100.0, 260.0);
            let field = ui.add(TextField::new(tr("Name for the look you have now"), &mut self.name).width(width).max_length(40));
            let keep = ui.enabled(looks::is_name(&self.name), |ui| ui.add(Button::new(tr("Keep it"))).clicked);
            if keep || (field.submitted(ui) && looks::is_name(&self.name)) {
                match looks::keep(&std::mem::take(&mut self.name)) {
                    Ok(()) => self.kept = looks::read(),
                    Err(e) => self.wrong = Some(format!("{}: {e}", tr("Cannot keep it"))),
                }
            }
        });
    }
}

/// Keeps a copy of a font file, if it is one.
fn own_font(ui: &mut Ui, file: &std::path::Path) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", tr("Cannot read the font")))?;
    if ui.ctx.text.add_font(bytes.clone()).is_empty() {
        return Err(tr("This is not a font that Ochre can use. TTF and OTF files work.").into());
    }
    std::fs::write(OWN_FONT, bytes).map_err(|e| format!("{}: {e}", tr("Cannot keep the font")))
}
