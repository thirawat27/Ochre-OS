//! Where the pages are: groups in the side column, each with its own pigment, and the way that the
//! user went, to go back.

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Key, icons};

use crate::Section;
use crate::rows::badge;

/// A row of the side column. Sections that belong together share one, and are tabs of its page.
pub struct Place {
    pub title: &'static str,
    pub icon: Icon,
    pub sections: &'static [Section],
}

pub struct Group {
    pub title: &'static str,
    pub color: Color,
    pub places: &'static [Place],
}

const fn place(title: &'static str, icon: Icon, sections: &'static [Section]) -> Place {
    Place { title, icon, sections }
}

pub const GROUPS: [Group; 7] = {
    use Section::*;
    [
        Group { title: "", color: Color::hex(0x7a5c46), places: &[place("Home", icons::HOME_LINE, &[Home])] },
        Group {
            title: "Personal",
            color: Color::hex(0xc8741a),
            places: &[
                place("Personalize", icons::PALETTE, &[Look, Desktop, Bar, Windows]),
                place("Account and lock", icons::USER, &[Account]),
                place("Time and language", icons::CLOCK, &[Time]),
            ],
        },
        Group {
            title: "Devices",
            color: Color::hex(0x1b8580),
            places: &[place("Display", icons::DISPLAY, &[Display]), place("Sound", icons::SPEAKER, &[Sound]), place("Mouse and keys", icons::MOUSE, &[Input])],
        },
        Group {
            title: "Network and sharing",
            color: Color::hex(0x4f5bc4),
            places: &[place("Network", icons::ETHERNET, &[Network]), place("Other machines", icons::LAPTOP, &[Machines])],
        },
        Group {
            title: "Programs",
            color: Color::hex(0x5a8637),
            places: &[place("Apps", icons::APPS, &[Programs, Startup]), place("Notifications", icons::BELL, &[Notifications])],
        },
        Group {
            title: "Privacy and safety",
            color: Color::hex(0xb5473d),
            places: &[place("Program permissions", icons::SHIELD, &[Permissions]), place("Save and restore", icons::SAVE, &[Backup])],
        },
        Group {
            title: "System",
            color: Color::hex(0x6f675f),
            places: &[place("Storage", icons::DRIVE, &[Storage]), place("Updates", icons::REFRESH, &[Updates]), place("About", icons::INFO, &[About])],
        },
    ]
};

/// Every row of the side column with the color of its group.
pub fn all() -> impl Iterator<Item = (&'static Place, Color)> {
    GROUPS.iter().flat_map(|g| g.places.iter().map(|p| (p, g.color)))
}

/// The row that a section belongs to.
pub fn of(section: Section) -> (&'static Place, Color) {
    all().find(|p| p.0.sections.contains(&section)).unwrap_or((&GROUPS[0].places[0], GROUPS[0].color))
}

/// A page: its section, and the deeper page of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub section: Section,
    pub deep: Option<&'static str>,
}

/// The way that the user went.
pub struct Way {
    pub now: Spot,
    back: Vec<Spot>,
    ahead: Vec<Spot>,
}

impl Way {
    pub fn new(section: Section) -> Self {
        Self { now: Spot { section, deep: None }, back: Vec::new(), ahead: Vec::new() }
    }

    pub fn go(&mut self, to: Spot) {
        const MOST: usize = 50;
        if to != self.now {
            if self.back.len() == MOST {
                self.back.remove(0);
            }
            self.back.push(self.now);
            self.ahead.clear();
            self.now = to;
        }
    }

    pub fn can(&self, back: bool) -> bool {
        !if back { &self.back } else { &self.ahead }.is_empty()
    }

    pub fn step(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.back, &mut self.ahead) } else { (&mut self.ahead, &mut self.back) };
        if let Some(spot) = from.pop() {
            to.push(std::mem::replace(&mut self.now, spot));
        }
    }
}

/// The section that comes this many rows after the one of `now`, as far as there are some.
fn beside(now: Section, step: isize) -> Section {
    let rows: Vec<&Place> = all().map(|p| p.0).collect();
    let at = rows.iter().position(|p| p.sections.contains(&now)).unwrap_or(0);
    rows[at.saturating_add_signed(step).min(rows.len() - 1)].sections[0]
}

/// The side column. Returns the section that was chosen.
pub fn column(ui: &mut Ui, now: Section) -> Option<Section> {
    let mut to = None;
    ui.spacing = 0.0;
    ui.space(2.0);
    let size = ui.ctx.theme.body_size;
    let height = (size * 2.16).round();
    let mark = (height * 0.74).round();
    let start = 8.0 + mark + (0.6 * size).round();
    let mut here = None;
    for g in &GROUPS {
        if !g.title.is_empty() {
            let style = TextStyle::new(ui.ctx.theme.caption_size - 0.5).weight(Weight::Semibold).max_lines(1);
            let l = ui.layout_text(tr(g.title), &style, Some(ui.available_width() - 16.0));
            let (r, ink) = (ui.allocate(vec2(ui.available_width(), l.size.y + 11.0)), ui.surface.secondary());
            ui.painter().text(vec2(r.min.x + 8.0, r.max.y - l.size.y - 2.0), &l, ink);
            let id = ui.name(("group", g.title));
            ui.describe(|| AccessNode::new(id, Role::Heading, r, tr(g.title)));
        }
        for p in g.places {
            let chosen = p.sections.contains(&now);
            let id = ui.name(("place", p.title));
            let r = ui.allocate_response(id, vec2(ui.available_width(), height), Sense::Click);
            ui.focusable(&r);
            if chosen {
                here = Some(id);
            }
            let round = ui.ctx.theme.corners(9.0, r.rect.size());
            let t = ui.ctx.animate(id.with("on"), f32::from(chosen), Motion::new(0.22, 1.0));
            let (hover, ink) = (ui.surface.fill(), ui.surface.text());
            if r.hovered && !chosen {
                ui.painter().fill(r.rect.shrink(0.5), round, hover);
            }
            if t > 0.01 {
                let fill = if ui.ctx.theme.dark { Color::WHITE.alpha(0.1) } else { Color::WHITE };
                let line = ui.surface.separator();
                ui.painter().fill(r.rect.shrink(0.5), round, fill.fade(t.min(1.0)));
                ui.painter().stroke(r.rect.shrink(0.5), round, 1.0, line.fade(t.min(1.0)));
            }
            let y = r.rect.center().y;
            badge(ui, vec2(r.rect.min.x + 8.0 + 0.5 * mark, y), mark, p.icon, g.color);
            let weight = if chosen { Weight::Semibold } else { Weight::Regular };
            let l = ui.layout_text(tr(p.title), &TextStyle::new(size).weight(weight).max_lines(1), Some(r.rect.width() - start - 6.0));
            ui.painter().text(vec2(r.rect.min.x + start, y - 0.5 * l.size.y), &l, ink);
            ui.focus_ring(id, r.rect.shrink(3.0), 6.0);
            ui.describe(|| AccessNode::new(id, Role::Tab, r.rect, tr(p.title)).selected(chosen));
            if r.clicked {
                to = Some(p.sections[0]);
            }
            // The arrows go from row to row, as in every list.
            if r.focused || (chosen && ui.ctx.focus().is_none() && !ui.ctx.input.modifiers.alt) {
                for (key, step) in [(Key::Up, -1), (Key::Down, 1)] {
                    if ui.ctx.input.take_key(key) {
                        to = Some(beside(now, step));
                        ui.ctx.set(Id::new("arrow"), r.focused);
                    }
                }
            }
        }
    }
    // The focus goes with the page that an arrow has chosen.
    if to.is_none() && ui.ctx.take::<bool>(Id::new("arrow")) == Some(true) {
        ui.ctx.set_focus(here);
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_has_one_row() {
        for s in Section::ALL {
            assert_eq!(all().filter(|p| p.0.sections.contains(&s.0)).count(), 1, "{:?}", s.0);
        }
        assert_eq!(all().map(|p| p.0.sections.len()).sum::<usize>(), Section::ALL.len());
    }

    #[test]
    fn the_arrows_stop_at_the_ends() {
        assert_eq!(beside(Section::Home, -1), Section::Home);
        assert_eq!(beside(Section::Home, 1), Section::Look);
        assert_eq!(beside(Section::Windows, 1), Section::Account);
        assert_eq!(beside(Section::About, 1), Section::About);
    }

    #[test]
    fn back_and_forward_go_the_same_way() {
        let spot = |section| Spot { section, deep: None };
        let mut w = Way::new(Section::Home);
        w.step(true);
        assert_eq!(w.now, spot(Section::Home));
        w.go(spot(Section::Sound));
        w.go(spot(Section::Sound));
        w.go(Spot { section: Section::Input, deep: Some("Shortcuts") });
        w.step(true);
        assert_eq!((w.now, w.can(true), w.can(false)), (spot(Section::Sound), true, true));
        w.step(false);
        assert_eq!(w.now.deep, Some("Shortcuts"));
        w.step(true);
        // Another way from here on.
        w.go(spot(Section::Time));
        assert!(!w.can(false));
        for i in 0..200 {
            w.go(spot(if i % 2 == 0 { Section::Home } else { Section::Time }));
        }
        assert!(w.back.len() <= 50);
    }
}
