//! Finds single settings, and shows where they are on their page.

use alovira::Id;
use alovira::prelude::*;

use crate::home::Goal;
use crate::place::Spot;
use crate::{Section, notes, rows};

/// A setting: its page, its title there, and more words to find it by.
type Entry = (Section, &'static str, &'static str);

/// All that has a title on a page. The test below looks for each title in the source.
#[rustfmt::skip]
pub const ENTRIES: [Entry; 102] = {
    use Section::*;
    [
        (Look, "Looks", "theme style preset"),
        (Look, "Mode", "dark light black white"),
        (Look, "Dark in the evening", "night automatic schedule"),
        (Look, "Accent color", "highlight colour"),
        (Look, "Take it from the picture", "accent wallpaper colour"),
        (Look, "Made of", "material glass paper ceramic fabric"),
        (Look, "Tint of glass", "transparency"),
        (Look, "Round corners", "radius"),
        (Look, "Font", "letters typeface"),
        (Look, "Text size", "scale zoom bigger dpi"),
        (Look, "Stronger lines and text", "contrast accessibility"),
        (Look, "Animations and transparency", "effects motion"),
        (Look, "Speed", "animation motion fast slow"),
        (Look, "Bounce", "animation spring"),
        (Desktop, "Picture", "wallpaper background"),
        (Desktop, "Only a color", "wallpaper background plain"),
        (Desktop, "Size of your picture", "wallpaper fit fill"),
        (Desktop, "Darker", "wallpaper dim"),
        (Desktop, "Another picture after", "slideshow wallpaper"),
        (Desktop, "Time", "clock"),
        (Desktop, "Files", "icons"),
        (Desktop, "Corners of the screen", "hot corner"),
        (Bar, "Edge of the screen", "taskbar top bottom"),
        (Bar, "Size", "taskbar height"),
        (Bar, "Apps in the bar", "taskbar center left"),
        (Bar, "Color", "taskbar dark"),
        (Bar, "Hide it while it is not used", "taskbar autohide"),
        (Bar, "Names of the apps", "taskbar labels"),
        (Bar, "Language of the keyboard", "taskbar layout"),
        (Bar, "Battery", "taskbar power"),
        (Bar, "Date", "taskbar clock"),
        (Bar, "Seconds", "taskbar clock"),
        (Windows, "Buttons of windows", "close minimize left right"),
        (Windows, "Shadows", ""),
        (Windows, "What is behind shines through", "transparency glass"),
        (Windows, "Fill a half when dragged to an edge", "snap tile"),
        (Windows, "The keyboard follows the pointer", "focus mouse"),
        (Display, "Brightness", "dark light"),
        (Display, "Warm colors", "night light blue"),
        (Display, "Warm colors are on", "night light schedule"),
        (Display, "Resolution", "pixels size monitor second screen order main"),
        (Display, "Draw on the 3D graphics card", "gpu 3d acceleration hardware"),
        (Sound, "Volume", "loud quiet mute"),
        (Sound, "Music when Ochre starts", "startup"),
        (Sound, "Listen", "test"),
        (Sound, "Sounds of the system", "events beep"),
        (Notifications, "Do not disturb", "quiet focus"),
        (Notifications, "How long they show", "seconds toast"),
        (Notifications, "Corner", "place toast"),
        (Notifications, "Sound", "toast tone"),
        (Network, "IPv4 address", "ip"),
        (Network, "Default gateway", "router"),
        (Network, "DNS server", "name"),
        (Network, "Physical address (MAC)", "hardware"),
        (Time, "Time zone", "utc city clock"),
        (Time, "12-hour clock", "am pm 24"),
        (Time, "Years in Thai", "era buddhist common"),
        (Time, "Language of the system", "thai english"),
        (Input, "Pointer speed", "mouse"),
        (Input, "Pointer size", "mouse cursor"),
        (Input, "Main button", "mouse left handed right"),
        (Input, "Wheel speed", "mouse scroll"),
        (Input, "The page follows the wheel", "natural scroll mouse"),
        (Input, "Layout", "keyboard thai kedmanee pattachote dvorak german french spanish japanese language"),
        (Input, "Layouts to change between", "keyboard language switch"),
        (Input, "A held key repeats after", "keyboard delay"),
        (Input, "How often in a second", "keyboard repeat rate"),
        (Input, "Shortcuts", "keyboard keys"),
        (Account, "Name that is shown", "user account"),
        (Account, "Your picture", "avatar photo user account"),
        (Account, "Password", "security change account"),
        (Account, "Lock after", "idle minutes screen security"),
        (Account, "Picture", "lock screen blur"),
        (Account, "A message for everybody who sees it", "lock screen text note"),
        (Account, "List of what was copied", "clipboard history paste win+v"),
        (Permissions, "Programs have to ask", "security privacy allow question"),
        (Programs, "Open files with", "default program"),
        (Machines, "Connect with other machines", "peer network visible service"),
        (Machines, "Name of this machine", "computer hostname"),
        (Machines, "Shared folder", "share network files"),
        (Machines, "Paired machines", "trust remove unpair"),
        (Machines, "Others on this network", "pair find nearby"),
        (Backup, "Back up your files", "save copy usb stick documents apps"),
        (Backup, "Bring files back", "restore backup recover"),
        (Backup, "Save all settings", "export backup file"),
        (Backup, "Take settings from a file", "import restore"),
        (Storage, "Space on the disks", "full free drive files kinds"),
        (Updates, "Check now", "look search new version update"),
        (Updates, "Look for updates every day", "automatic daily"),
        (Updates, "Go back to the previous version", "undo old downgrade"),
        (About, "Processor", "cpu cores"),
        (About, "Memory", "ram"),
        (About, "Graphics", "screen gpu display"),
        (About, "Disks", "drive ssd"),
        (About, "Versions", "kernel system"),
        (About, "Uptime", "time since start"),
        (About, "Processes", "programs running"),
        (About, "Licences", "license copyright open source gpl"),
        (About, "Restart", "reboot"),
        (About, "Shut down", "power off"),
        (About, "Repair & recovery", "fix"),
        (About, "Reset Ochre OS", "factory erase delete everything reinstall new"),
    ]
};

pub fn place(section: Section) -> usize {
    Section::ALL.iter().position(|s| s.0 == section).unwrap_or(0)
}

/// What fits all words of a search: the page, and the title of the setting on it unless the page
/// itself is meant. The best ones come first.
pub fn search(text: &str) -> Vec<(usize, Option<&'static str>)> {
    let low = text.trim().to_lowercase();
    if low.is_empty() {
        return Vec::new();
    }
    // 0 is best: the title begins so, a word in it, or anything else that belongs to it.
    let rank = |title: &str, more: &str| {
        let titles = [tr(title).to_lowercase(), title.to_lowercase()];
        let all = format!("{} {} {}", titles[0], titles[1], more.to_lowercase());
        low.split_whitespace().all(|w| all.contains(w)).then(|| match () {
            () if titles.iter().any(|t| t.starts_with(&low)) => 0,
            () if titles.iter().any(|t| t.contains(&low)) => 1,
            () => 2,
        })
    };
    // A setting says more than a page that only has a word in common with the search.
    let pages = Section::ALL.iter().enumerate().filter_map(|(i, s)| Some((rank(s.2, s.4)? * 2, i, None)));
    let single = ENTRIES.iter().filter_map(|e| {
        let i = place(e.0);
        let page = Section::ALL[i].2;
        let thai = notes::note(e.0, e.1).map_or("", |n| n.thai);
        let holder = notes::holder(e.0, e.1).map_or("", |h| h.0);
        Some((rank(e.1, &format!("{} {page} {} {thai} {holder} {}", e.2, tr(page), tr(holder)))?, i, Some(e.1)))
    });
    let mut all: Vec<_> = pages.chain(single).collect();
    all.sort_by_key(|a| a.0);
    all.into_iter().map(|a| (a.1, a.2)).collect()
}

/// The page where a setting is, which may be a deeper one, and its title there.
pub fn way_to(section: Section, title: Option<&'static str>) -> Goal {
    let deep = title.and_then(|t| notes::holder(section, t)).filter(|h| h.1).map(|h| h.0);
    // A whole page is not marked.
    (Spot { section, deep }, title.filter(|t| deep != Some(t)))
}

/// Opens the part of a page that a setting is in, if that is closed.
pub fn open_for(ui: &mut Ui, section: Section, title: &str) {
    if let Some((holder, false)) = notes::holder(section, title) {
        rows::unfold(ui.ctx, holder, true);
    }
}

/// The setting that the user looked for, until it has been shown.
#[derive(Clone)]
struct Wanted {
    title: String,
    /// How far down it is on its page.
    down: Option<f32>,
    scrolled: bool,
    /// When its mark is gone.
    until: f64,
    frames: u32,
}

const SHOWN: f64 = 2.0;

fn id() -> Id {
    Id::new("wanted setting")
}

/// Goes to a setting once its page is there. The title is the one on the screen.
pub fn want(ui: &mut Ui, title: &str) {
    ui.ctx.set(id(), Wanted { title: title.into(), down: None, scrolled: false, until: 0.0, frames: 0 });
    ui.ctx.request_repaint();
}

/// Call it before the page is drawn, with the key of its [`Scroll`].
pub fn before_page(ui: &mut Ui, key: &str) {
    let Some(mut w) = ui.ctx.try_get::<Wanted>(id()) else { return };
    w.frames += 1;
    if let Some(down) = w.down.filter(|_| !w.scrolled) {
        w.scrolled = true;
        Scroll::vertical().id(("page", key)).scroll_to(ui, vec2(0.0, down - 40.0));
    }
    let over = if w.down.is_some() { ui.ctx.time() > w.until } else { w.frames > 4 };
    if over {
        ui.ctx.take::<Wanted>(id());
    } else {
        ui.ctx.set(id(), w);
        ui.ctx.request_repaint();
    }
}

/// The page begins here.
pub fn top(ui: &mut Ui) {
    let y = ui.cursor().y;
    ui.ctx.set(id(), y);
}

/// A row of a page, or the title of a group, that [`want`] can find.
pub fn mark(ui: &mut Ui, title: &str, from: f32, height: f32) {
    let Some(mut w) = ui.ctx.try_get::<Wanted>(id()).filter(|w| w.title == title) else { return };
    let (now, top) = (ui.ctx.time(), ui.ctx.try_get::<f32>(id()).unwrap_or(from));
    if w.down.is_none() {
        (w.down, w.until) = (Some(from - top), now + SHOWN);
        ui.ctx.set(id(), w.clone());
        ui.ctx.request_repaint();
    }
    let strength = ((w.until - now) / 0.6).clamp(0.0, 1.0) as f32;
    let place = rect(ui.area().min.x - 8.0, from, ui.area().width() + 16.0, height);
    let (accent, corners) = (ui.ctx.theme.accent, ui.ctx.theme.corners(10.0, place.size()));
    ui.painter().fill(place, corners, accent.alpha(0.2 * strength));
}

/// A setting with its title and its controls.
pub fn row<R>(ui: &mut Ui, title: &str, controls: impl FnOnce(&mut Ui) -> R) -> R {
    wide_row(ui, title, 0.0, controls)
}

/// The same for controls that need some width: without room next to the title they go below it.
pub fn wide_row<R>(ui: &mut Ui, title: &str, need: f32, controls: impl FnOnce(&mut Ui) -> R) -> R {
    let from = ui.cursor().y;
    let r = rows::row(ui, title, need, controls);
    mark(ui, title, from, ui.cursor().y - from - ui.spacing);
    r
}

/// The title of a group of settings comes next.
pub fn group(ui: &mut Ui, title: &str) {
    let from = ui.cursor().y;
    mark(ui, title, from, 40.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_title_is_on_a_page() {
        let source = [
            include_str!("look.rs"),
            include_str!("desktop.rs"),
            include_str!("system.rs"),
            include_str!("backup.rs"),
            include_str!("copies.rs"),
            include_str!("permissions.rs"),
            include_str!("startup.rs"),
            include_str!("machines.rs"),
            include_str!("account.rs"),
            include_str!("lib.rs"),
            include_str!("updates.rs"),
            include_str!("about.rs"),
            include_str!("home.rs"),
        ]
        .concat();
        for (_, title, _) in ENTRIES {
            assert!(source.contains(&format!("\"{title}\"")), "{title}");
        }
    }

    #[test]
    fn the_title_counts_more_than_other_words() {
        let first = |t: &str| search(t).first().map(|f| (Section::ALL[f.0].1, f.1));
        assert_eq!(first("volume"), Some(("sound", Some("Volume"))));
        assert_eq!(first("  TIME zone "), Some(("time", Some("Time zone"))));
        assert_eq!(first("network"), Some(("network", None)));
        assert_eq!(first("wallpaper slideshow"), Some(("desktop", Some("Another picture after"))));
        assert_eq!(first("autostart"), Some(("startup", None)));
        // By the name of the deeper page that it is on.
        assert_eq!(first("surfaces"), Some(("look", Some("Made of"))));
        assert_eq!(first("motion"), Some(("look", Some("Animations and transparency"))));
    }

    #[test]
    fn a_search_without_words_or_results_is_empty() {
        assert!(search("  ").is_empty() && search("xyzzy").is_empty() && search("volume xyzzy").is_empty());
    }
}
