//! Screenshot: keeps a picture of the screen in /home/Pictures, with 16 bits per color, and shows
//! it in the corner for a moment. The window server starts it when Print Screen is pressed.
//! `shot [--delay seconds] [--window | --area]`, or `shot --choose` for a window with all of that.

pub mod pick;
mod wish;

use std::time::Duration;

use abi::{Rect as Area, config, win};
use alovira::prelude::*;
use alovira::{Command, Key, Picture, icons, sound};

use wish::{Part, Wish};

const FOLDER: &str = "/home/Pictures";

/// All screens as one picture.
struct Screen {
    /// Where it begins on the desktop.
    from: (i32, i32),
    width: usize,
    height: usize,
    pixels: Vec<u64>,
}

impl Screen {
    fn take() -> Result<Self, isize> {
        let screens = rt::win::screens();
        if screens.is_empty() {
            return Err(-abi::err::ENODEV);
        }
        let all = screens.iter().fold(Area::default(), |all, s| all.union(&s.rect));
        let (width, height) = (all.w as usize, all.h as usize);
        let mut pixels = vec![0u64; width * height];
        rt::win::screen_part(all, &mut pixels)?;
        // Nothing lies behind the screen, and what is below a low one is black.
        pixels.iter_mut().for_each(|p| *p |= 0xffff << 48);
        Ok(Self { from: (all.x, all.y), width, height, pixels })
    }

    fn cut(self, r: Area) -> Self {
        Self { from: (self.from.0 + r.x, self.from.1 + r.y), pixels: wish::cut(&self.pixels, self.width, r), width: r.w as usize, height: r.h as usize }
    }

    fn picture(&self) -> Picture {
        Picture::from_window((self.width as u32, self.height as u32, self.pixels.clone()))
    }

    /// Returns the name of the file.
    fn save(&self) -> Result<String, String> {
        _ = std::fs::create_dir_all(FOLDER);
        let (y, mo, d, h, mi, s) = rt::time::civil(rt::time::local_secs());
        let name = format!("{FOLDER}/Screenshot {y}-{mo:02}-{d:02} {h:02}{mi:02}{s:02}");
        let free = |n: &u32| !std::path::Path::new(&numbered(&name, *n)).exists();
        let path = numbered(&name, (1..100).find(free).unwrap_or(1));
        let png = image::encode_png16(self.width as u32, self.height as u32, &self.pixels);
        match std::fs::write(&path, &png) {
            Ok(()) => rt::println!("shot: saved {} ({} KB)", path, png.len() / 1024),
            Err(e) => {
                rt::println!("shot: cannot save {}: {}", path, e);
                return Err(e.to_string());
            }
        }
        Ok(path)
    }
}

fn numbered(name: &str, n: u32) -> String {
    if n == 1 { format!("{name}.png") } else { format!("{name} ({n}).png") }
}

/// The windows on the screen, from front to back.
fn windows(screen: &Screen) -> Vec<Area> {
    let size = (screen.width as i32, screen.height as i32);
    let shown = rt::win::windows().into_iter().rev().filter(|w| w.is_listed() && w.minimized == 0);
    shown
        .map(|w| w.rect.offset(-screen.from.0, -screen.from.1))
        .map(|r| wish::between((r.x, r.y), (r.right(), r.bottom()), size))
        .filter(|r| r.w > 0 && r.h > 0)
        .collect()
}

/// Asks what to take. Nothing when the user closes the window.
fn choose() -> Option<Wish> {
    let (mut part, mut delay) = (0, 0);
    let mut wish = None;
    const DELAYS: [u64; 4] = [0, 3, 5, 10];
    App::new("Screenshot").size(420.0, 232.0).fixed_size().run(|ui| {
        ui.padded(20.0, |ui| {
            let width = ui.available_width();
            ui.caption(tr("What to take"));
            ui.add(Segmented::new(&mut part, &[tr("Whole screen"), tr("Window"), tr("Area")]).width(width));
            ui.space(6.0);
            ui.caption(tr("Wait before"));
            let names = DELAYS.map(|d| if d == 0 { tr("No wait").to_owned() } else { format!("{d} {}", tr("sec")) });
            ui.add(Segmented::new(&mut delay, &names).width(width));
            ui.space(10.0);
            let go = ui.add(Button::new(tr("Take the picture")).icon(icons::CAMERA).prominent().large().width(width)).clicked;
            if go || ui.ctx.input.take_key(Key::Enter) {
                wish = Some(Wish { part: [Part::Screen, Part::Window, Part::Area][part], delay: DELAYS[delay], asks: false });
                ui.ctx.command(Command::Close);
            }
            if ui.ctx.take_escape() {
                ui.ctx.command(Command::Close);
            }
        });
    });
    wish
}

/// Shows in the corner what became of it. A click opens the picture.
fn tell(saved: &Result<String, String>, picture: Picture) {
    const SIZE: Vec2 = vec2(340.0, 112.0);
    let s = rt::win::screen_info();
    let bar = if rt::config_get(config::BAR_TOP) == 1 { 0 } else { win::bar_height(rt::config_get(config::BAR_SIZE)) };
    let (x, y) = (s.width as i32 - SIZE.x as i32 - 16, s.height as i32 - bar - SIZE.y as i32 - 12);
    let mut picture = Some(picture.smaller(264));
    let shape = picture.as_ref().map_or(Vec2::splat(1.0), Picture::size);
    let shape = shape * (132.0 / shape.x).min(88.0 / shape.y).min(1.0);
    let (mut image, mut left, mut last) = (None, 4.5, 0.0);
    let flags = win::TOPMOST | win::NO_TASKBAR | win::NO_FOCUS | win::POPUP | win::GLASS;
    App::new("Screenshot").size(SIZE.x, SIZE.y).position(x, y).frameless().transparent().flags(flags).run(|ui| {
        if let Some(p) = picture.take() {
            image = p.upload(ui.ctx);
            last = ui.ctx.time();
            rt::win::set_glass(alovira::handle(ui.ctx), Area::new(0, 0, SIZE.x as i32, SIZE.y as i32), 14);
        }
        let all = ui.area();
        let ground = Color::hex(if ui.ctx.theme.dark { 0x1b1b20 } else { 0xf5f5f8 }).alpha(0.8);
        ui.painter().fill(all, Corners::Round(14.0), ground);
        let r = ui.interact(ui.id().with("open"), all, Sense::Click);
        // It stays while the pointer is on it.
        let now = ui.ctx.time();
        if ui.ctx.input.pointer.is_none() {
            left -= now - last;
        } else {
            left = f64::max(left, 1.5);
        }
        last = now;
        ui.ctx.request_repaint_after(Duration::from_secs_f64(left.clamp(0.05, 0.5)));
        let place = Rect::from_center_size(vec2(78.0, all.center().y), shape);
        ui.painter().shadow(place, 4.0, 6.0, Color::BLACK.alpha(0.3));
        if let Some(i) = image {
            ui.painter().image(place, 4.0, i);
        }
        ui.at(ui.id().with("text"), rect(158.0, 20.0, all.width() - 170.0, all.height() - 28.0), |ui| {
            ui.spacing = 3.0;
            ui.strong(if saved.is_ok() { tr("Screenshot saved") } else { tr("Screenshot failed") });
            match saved {
                Ok(path) => {
                    ui.caption(path.rsplit('/').next().unwrap_or(path));
                    let ink = if r.hovered { ui.ctx.theme.accent } else { ui.surface.secondary() };
                    let style = ui.ctx.theme.caption();
                    ui.text(tr("Click to open"), &style, ink);
                }
                Err(e) => _ = ui.caption(e),
            }
        });
        if r.clicked
            && let Ok(path) = saved
        {
            _ = rt::proc::spawn("imageview", &[path]);
        }
        if r.clicked || left <= 0.0 {
            ui.ctx.command(Command::Close);
        }
    });
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut wish = wish::parse(&args);
    if wish.asks {
        let Some(w) = choose() else { return };
        wish = w;
        // Its own window has to be gone.
        std::thread::sleep(Duration::from_millis(400));
    }
    std::thread::sleep(Duration::from_secs(wish.delay));
    let mut screen = match Screen::take() {
        Ok(s) => s,
        Err(e) => {
            rt::println!("shot: capture failed: {}", abi::err::name(e));
            std::process::exit(1);
        }
    };
    if wish.part != Part::Screen {
        let windows = (wish.part == Part::Window).then(|| windows(&screen));
        let Some(r) = pick::pick(&mut Some(screen.picture()), screen.from, windows) else { return };
        screen = screen.cut(r);
    }
    sound::play("camera");
    let saved = screen.save();
    tell(&saved, screen.picture());
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_second_picture_gets_a_number() {
        assert_eq!([1, 2].map(|n| super::numbered("a", n)), ["a.png", "a (2).png"]);
    }
}
