//! The prompt: a band of joined pieces, and the sign in front of the line. See `docs/DESIGN.md`.

use abi::config;
use alovira::prelude::*;
use alovira::{icons, paint::Painter, rect, vec2};

use crate::shell::Shell;

/// What a prompt tells: where one is, and how the command before it went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Band {
    pub folder: String,
    pub took: u64,
    pub hour: u8,
    pub minute: u8,
    pub status: i32,
}

impl Band {
    pub fn of(shell: &Shell) -> Self {
        let (_, _, _, hour, minute, _) = rt::time::civil(rt::time::local_secs());
        Self { folder: shell.folder.clone(), took: shell.took, hour: hour as u8, minute: minute as u8, status: shell.status }
    }
}

/// A tip as high as the band, and a strip that lies on the piece it belongs to.
const TIP: Icon = Icon::solid("Next piece", "M2 0H4L13.5 12L4 24H2Z");
/// The ring of Ochre with its folds.
const LOGO: Icon = Icon::layers(
    "Ochre",
    &[
        alovira::Layer::line("M4.4 12A7.6 7.6 0 1 0 19.6 12A7.6 7.6 0 1 0 4.4 12Z").width(5.4),
        alovira::Layer::line("M12 1Q18.6 3.4 17.6 10.4").width(1.3).cut(),
        alovira::Layer::line("M23 12.6Q18.8 18.6 12.4 17.2").width(1.3).cut(),
        alovira::Layer::line("M4.6 20.4Q3.2 13.4 8 9.4").width(1.3).cut(),
    ],
);

/// Columns that the bolt takes, with the blank after it.
const BOLT: usize = 2;

/// What stands before the line, as text. The bolt and the arrows are drawn in its blanks.
pub fn sign(user: &str) -> String {
    format!("{}{user} {} ", " ".repeat(BOLT), " ".repeat(ARROWS))
}

const ARROWS: usize = 2;

/// A length of time for people.
pub fn time_taken(ms: u64) -> String {
    match ms {
        0..1000 => format!("{ms}ms"),
        1000..60_000 => format!("{}.{}s", ms / 1000, ms % 1000 / 100),
        60_000..3_600_000 => format!("{}m {}s", ms / 60_000, ms / 1000 % 60),
        _ => format!("{}h {}m", ms / 3_600_000, ms / 60_000 % 60),
    }
}

fn clock(hour: u8, minute: u8, halves: bool) -> String {
    if !halves {
        return format!("{hour:02}:{minute:02}");
    }
    let half = if hour < 12 { "AM" } else { "PM" };
    format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
}

/// What the piece for the place says. `None` is the house.
fn place(folder: &str) -> Option<&str> {
    match folder {
        "/home" => None,
        "/" => Some("/"),
        f => f.rsplit('/').next(),
    }
}

/// How large the prompt is drawn: everything follows the size of the text.
#[derive(Debug, Clone, Copy)]
pub struct Size {
    pub text: f32,
    pub cell: Vec2,
}

struct Piece {
    ground: Color,
    ink: Color,
    icons: Vec<Icon>,
    text: String,
    /// Which one goes first where there is no room.
    keep: u8,
}

/// The grounds of the pieces: from a deep shade of the system's accent color to a faint one, the same
/// on a light and on a dark window.
fn grounds(accent: Color) -> [Color; 5] {
    // An accent that is nearly black has no deeper shade.
    let first = if accent.relative_luminance() > 0.05 { Color::BLACK } else { Color::WHITE };
    let far = Color::hex(0xe6e7ec);
    [accent.lerp(first, 0.5), accent, accent.lerp(far, 0.32), accent.lerp(far, 0.56), accent.lerp(far, 0.76)]
}

/// White or nearly black, whatever is easier to read on `ground`.
fn ink_on(ground: Color) -> Color {
    let deep = Color::hex(0x101114);
    if Color::WHITE.contrast(ground) >= deep.contrast(ground) { Color::WHITE } else { deep }
}

/// The accent color, moved towards the ink as far as one needs to see it on the window.
fn visible(accent: Color, dark: bool) -> Color {
    let (window, ink) = if dark { (0x17191e, Color::WHITE) } else { (0xfafafa, Color::BLACK) };
    (0..=10).map(|i| accent.lerp(ink, 0.1 * i as f32)).find(|c| c.contrast(Color::hex(window)) >= 3.0).unwrap_or(ink)
}

fn pieces(b: &Band, accent: Color) -> Vec<Piece> {
    let halves = rt::config_get(config::CLOCK_12H) == 1;
    let g = grounds(accent);
    let place = place(&b.folder);
    let mut folder = vec![icons::FOLDER_SOLID, icons::ARROW_RIGHT];
    if place.is_none() {
        folder.push(icons::HOME);
    }
    let piece = |ground, icons, text: String, keep| Piece { ground, ink: ink_on(ground), icons, text, keep };
    vec![
        piece(g[0], vec![LOGO], "ochre".into(), 1),
        piece(g[1], folder, place.unwrap_or_default().into(), 9),
        piece(g[2], vec![icons::HOURGLASS], time_taken(b.took), 2),
        piece(g[3], vec![icons::CLOCK], clock(b.hour, b.minute, halves), 3),
        if b.status == 0 {
            piece(g[4], vec![icons::PULSE], String::new(), 9)
        } else {
            // Red in every color of the system: something went wrong.
            piece(Color::hex(0xc8323c), vec![icons::PULSE], b.status.to_string(), 9)
        },
    ]
}

/// Draws the band in the two rows that it takes, `at` the top left corner of them.
pub fn band(ui: &mut Ui, at: Vec2, width: f32, b: &Band, size: Size) {
    let h = (size.text * 1.9).min(size.cell.y * 1.5).round();
    let (icon, gap, side) = (size.text * 1.15, size.text * 0.4, size.text * 0.75);
    let tip = h * 9.5 / 24.0;
    let style = TextStyle::new(size.text * 0.95).weight(Weight::Semibold).max_lines(1);
    let mut all: Vec<_> = pieces(b, ui.ctx.theme.accent)
        .into_iter()
        .map(|p| {
            let text = (!p.text.is_empty()).then(|| ui.layout_text(&p.text, &style, Some((width * 0.42).max(40.0))));
            let icons = p.icons.len() as f32 * icon + (p.icons.len() - 1) as f32 * gap * 0.6;
            let wide = icons + text.as_ref().map_or(0.0, |t| gap + t.size.x);
            (p, text, wide)
        })
        .collect();
    // The number at the end is the last thing to go away, the clock the first one.
    let room = |all: &[(Piece, _, f32)]| all.iter().map(|p| p.2 + 2.0 * side + tip).sum::<f32>();
    for keep in [3, 2, 1] {
        if room(&all) > width {
            all.retain(|p| p.0.keep != keep);
        }
    }
    let y = (at.y + 2.0 * size.cell.y - h - size.cell.y * 0.2).round();
    let mid = y + 0.5 * h;
    // From the last to the first: each tip lies on the piece after it.
    let mut starts = Vec::with_capacity(all.len());
    let mut x = at.x;
    for (i, p) in all.iter().enumerate() {
        starts.push(x);
        x += p.2 + 2.0 * side + if i == 0 { 0.0 } else { tip };
    }
    let count = all.len();
    for (i, (p, text, wide)) in all.iter().enumerate().rev() {
        let from = starts[i];
        // The tip of the piece before covers the beginning.
        let inner = from + side + if i == 0 { 0.0 } else { tip };
        let end = inner + wide + side;
        let mut painter = ui.painter();
        if i + 1 == count {
            let round = 0.5 * h;
            painter.fill(rect(from, y, end - from, h), Corners::Round(round), p.ground);
            painter.fill(rect(from, y, (end - from - round).max(0.0), h), 0.0, p.ground);
        } else {
            painter.fill(rect(from, y, end - from, h), 0.0, p.ground);
            draw_tip(&mut painter, end, mid, h, p.ground);
        }
        let mut x = inner;
        for i in &p.icons {
            painter.icon(vec2(x + 0.5 * icon, mid), icon, *i, p.ink);
            x += icon + gap * 0.6;
        }
        if let Some(t) = text {
            painter.text(vec2(x - gap * 0.6 + gap, mid - 0.5 * t.size.y), t, p.ink);
        }
    }
}

fn draw_tip(p: &mut Painter, x: f32, mid: f32, h: f32, color: Color) {
    // The point of the icon where the piece ends is 4 of 24.
    p.icon(vec2(x + h * (12.0 - 4.0) / 24.0, mid), h, TIP, color);
}

/// Draws the bolt, the user and the arrows in the row at `at`.
pub fn draw_sign(ui: &mut Ui, at: Vec2, user: &str, size: Size) {
    let Vec2 { x: cw, y: ch } = size.cell;
    let mid = at.y + 0.5 * ch;
    let style = TextStyle::new(size.text).monospace().weight(Weight::Bold).max_lines(1);
    let name = ui.layout_text(user, &style, None);
    let accent = visible(ui.ctx.theme.accent, ui.ctx.theme.dark);
    let text = ui.surface.text();
    let after = at.x + (BOLT + crate::screen::columns(user) + 1) as f32 * cw;
    let mut p = ui.painter();
    p.icon(vec2(at.x + 0.75 * cw, mid), size.text * 1.15, icons::BOLT, accent);
    p.text(vec2(at.x + BOLT as f32 * cw, mid - 0.5 * name.size.y), &name, text);
    let arrow = size.text * 1.25;
    for (i, color) in [accent.alpha(0.55), accent].into_iter().enumerate() {
        p.icon(vec2(after + (0.5 + 0.9 * i as f32) * cw, mid + 0.5), arrow, ARROW, color);
    }
}

/// A heavy `❯`.
const ARROW: Icon = Icon::layers("Prompt", &[alovira::Layer::line("M8.5 5L15 12L8.5 19").width(3.2)]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_short() {
        assert_eq!([0, 999, 1000, 1250, 59_999, 61_000, 3_725_000].map(time_taken), ["0ms", "999ms", "1.0s", "1.2s", "59.9s", "1m 1s", "1h 2m"]);
    }

    #[test]
    fn the_clock_has_halves_or_not() {
        assert_eq!([(22, 28), (0, 5), (12, 0), (9, 30)].map(|(h, m)| clock(h, m, true)), ["10:28 PM", "12:05 AM", "12:00 PM", "9:30 AM"]);
        assert_eq!([(22, 28), (0, 5)].map(|(h, m)| clock(h, m, false)), ["22:28", "00:05"]);
    }

    #[test]
    fn any_accent_color_can_be_read() {
        for accent in [0x000000, 0xffffff, 0x5b5bd6, 0xe8a020, 0xffff00, 0x808080, 0xc42b1c].map(Color::hex) {
            let g = grounds(accent);
            assert!(g.iter().all(|c| ink_on(*c).contrast(*c) >= 4.4), "{accent:?}");
            assert_ne!(g[0], g[1], "{accent:?}");
            for dark in [true, false] {
                let window = Color::hex(if dark { 0x17191e } else { 0xfafafa });
                assert!(visible(accent, dark).contrast(window) >= 3.0, "{accent:?}");
            }
        }
    }

    #[test]
    fn home_is_a_house() {
        assert_eq!(["/home", "/", "/home/Documents", "/sys/apps"].map(place), [None, Some("/"), Some("Documents"), Some("apps")]);
    }

    #[test]
    fn the_sign_has_room_for_what_is_drawn() {
        assert_eq!(crate::screen::columns(&sign("me")), 2 + 2 + 1 + 2 + 1);
    }
}
