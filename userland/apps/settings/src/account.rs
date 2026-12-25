//! The name and the picture that the user is shown with. The account of the system keeps its own
//! name.

use alovira::prelude::*;
use alovira::{FileDialog, ImageId, Picture, decode, files, icons};

pub const NAME: &str = "/home/.desktop/name";
/// The file that the desktop reads for the lock screen.
pub const MESSAGE: &str = "/home/.desktop/lock.txt";
const FACE: &str = "/home/.desktop/face.bmp";
pub const MOST_NAME: usize = 40;
pub const MOST_MESSAGE: usize = 200;
/// Of a file for the picture.
const MOST_BYTES: u64 = 32 << 20;
/// Width and height of the picture that is kept.
const SIDE: u32 = 192;

/// One line without odd signs, and not too long.
pub fn clean(text: &str, most: usize) -> String {
    let one: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(most).collect();
    one.trim().into()
}

fn read(file: &str, most: usize) -> String {
    std::fs::read_to_string(file).map(|t| clean(&t, most)).unwrap_or_default()
}

/// Empty if the user chose none.
pub fn shown_name() -> String {
    read(NAME, MOST_NAME)
}

pub fn message() -> String {
    read(MESSAGE, MOST_MESSAGE)
}

/// The middle of a picture as a small square one, in the format BMP.
fn square(p: &Picture) -> Option<Vec<u8>> {
    let (w, h) = (p.width as usize, p.height as usize);
    if w == 0 || h == 0 || p.rgba.len() < w * h * 4 {
        return None;
    }
    let (from, side) = (w.min(h), SIDE as usize);
    let (left, top) = ((w - from) / 2, (h - from) / 2);
    let size = (side * side * 3) as u32;
    let mut out = b"BM".to_vec();
    [54 + size, 0, 54, 40, SIDE, SIDE].iter().for_each(|v| out.extend(v.to_le_bytes()));
    out.extend([1, 0, 24, 0]);
    [0, size, 2835, 2835, 0, 0_u32].iter().for_each(|v| out.extend(v.to_le_bytes()));
    // The lowest row comes first. Each new point is the mean of those that it stands for.
    for y in (0..side).rev() {
        for x in 0..side {
            let span = |i: usize| (i * from / side, ((i + 1) * from).div_ceil(side).min(from));
            let ((x0, x1), (y0, y1)) = (span(x), span(y));
            let (mut sum, mut n) = ([0_u32; 3], 0);
            // A few points of a large picture are enough.
            for sy in (y0..y1).step_by((y1 - y0).div_ceil(8)) {
                for sx in (x0..x1).step_by((x1 - x0).div_ceil(8)) {
                    let at = ((top + sy) * w + left + sx) * 4;
                    let c = &p.rgba[at..at + 4];
                    // What is transparent becomes white.
                    let over = |v: u8| (u32::from(v) * u32::from(c[3]) + 255 * (255 - u32::from(c[3]))) / 255;
                    (0..3).for_each(|i| sum[i] += over(c[i]));
                    n += 1;
                }
            }
            out.extend([sum[2] / n, sum[1] / n, sum[0] / n].map(|v| v as u8));
        }
    }
    Some(out)
}

#[derive(Default)]
pub struct Person {
    name: Option<String>,
    /// The picture, once it was looked for.
    face: Option<Option<ImageId>>,
    pub wrong: Option<String>,
}

impl Person {
    /// Reads everything again.
    pub fn forget(&mut self, ctx: &mut Context) {
        self.name = None;
        if let Some(Some(old)) = self.face.take() {
            ctx.remove_image(old);
        }
    }

    fn picture(&mut self, ctx: &mut Context) -> Option<ImageId> {
        *self.face.get_or_insert_with(|| std::fs::read(FACE).ok().and_then(|f| decode(&f)).and_then(|p| p.upload(ctx)))
    }

    /// The name and the picture for other pages.
    pub fn shown(&mut self, ctx: &mut Context) -> (String, Option<ImageId>) {
        let face = self.picture(ctx);
        let name = self.name.get_or_insert_with(shown_name).trim();
        let account = || rt::user::name_of(rt::user::uid()).unwrap_or_else(|_| "ochre".into());
        (if name.is_empty() { account() } else { name.to_owned() }, face)
    }

    pub fn ui(&mut self, ui: &mut Ui, account: &str, rights: &str) {
        let face = self.picture(ui.ctx);
        let name = self.name.get_or_insert_with(shown_name);
        let shown = if name.trim().is_empty() { account } else { name.trim() }.to_owned();
        crate::rows::card(ui, |ui| {
            ui.space(4.0);
            ui.row(|ui| {
                ui.spacing = 14.0;
                let avatar = Avatar::new(shown.as_str()).diameter(48.0);
                ui.add(match face {
                    Some(i) => avatar.image(i),
                    None => avatar,
                });
                let room = ui.available_width();
                ui.column(room, |ui| {
                    ui.spacing = 2.0;
                    ui.subheading(shown.as_str());
                    ui.secondary(rights);
                });
            });
            ui.space(4.0);
        });
        let mut gone = false;
        crate::rows::section(ui, tr("How you are shown"), |ui| {
            crate::row(ui, tr("Name that is shown"), |ui| {
                let width = ui.available_width().clamp(100.0, 220.0);
                let r = ui.add(TextField::new(account, name).max_length(MOST_NAME).width(width));
                if r.changed
                    && let Err(e) = files::replace(NAME, clean(name, MOST_NAME))
                {
                    self.wrong = Some(format!("{}: {e}", tr("Cannot keep it")));
                }
            });
            crate::row(ui, tr("Your picture"), |ui| {
                if ui.add(Button::new(tr("Choose…")).small()).clicked {
                    ui.ctx
                        .choose_files(FileDialog::open("face").title(tr("Choose a picture")).kind(tr("Pictures"), &["png", "bmp"]).starts_in("/home/Pictures"));
                }
                gone = face.is_some() && ui.add(Button::icon_only(icons::TRASH).plain().small()).tooltip(ui, tr("Remove the picture")).clicked;
            });
            ui.caption(format!("{} {account}", tr("The account itself keeps its name:")));
        });
        let chosen = ui.ctx.chosen_files("face").and_then(|f| f.into_iter().next());
        let end = match chosen {
            Some(file) => keep_face(&file),
            None if gone => std::fs::remove_file(FACE).map_err(|e| e.to_string()),
            None => return,
        };
        match end {
            Ok(()) => self.forget(ui.ctx),
            Err(e) => self.wrong = Some(e),
        }
        ui.ctx.request_repaint();
    }
}

fn keep_face(file: &std::path::Path) -> Result<(), String> {
    let cannot = |e: std::io::Error| format!("{}: {e}", tr("Cannot read the picture"));
    let no_picture = || tr("Ochre cannot show this picture. PNG and BMP files work.").to_owned();
    if std::fs::metadata(file).map_err(cannot)?.len() > MOST_BYTES {
        return Err(tr("The file is too large.").into());
    }
    let picture = decode(&std::fs::read(file).map_err(cannot)?).ok_or_else(no_picture)?;
    files::replace(FACE, square(&picture).ok_or_else(no_picture)?).map_err(|e| format!("{}: {e}", tr("Cannot keep the picture")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_short_line() {
        assert_eq!(clean("  ก\nข\t ", 40), "ก ข");
        assert_eq!(clean(&"ก".repeat(90), 40).chars().count(), 40);
    }

    #[test]
    fn the_middle_of_a_picture_is_kept() {
        // Red at the left and the right, blue in the middle.
        let rgba = (0..400 * 200).flat_map(|i| if (100..300).contains(&(i % 400)) { [0, 0, 255, 255] } else { [255, 0, 0, 255] }).collect();
        let bmp = square(&Picture { width: 400, height: 200, rgba }).unwrap();
        let back = decode(&bmp).unwrap();
        assert_eq!((back.width, back.height), (SIDE, SIDE));
        assert!(back.rgba.chunks(4).all(|c| c == [0, 0, 255, 255]));
    }

    #[test]
    fn small_and_broken_pictures_do_no_harm() {
        let one = Picture { width: 1, height: 1, rgba: vec![9, 8, 7, 0] };
        assert!(decode(&square(&one).unwrap()).unwrap().rgba.chunks(4).all(|c| c == [255; 4]));
        assert!(square(&Picture { width: 0, height: 5, rgba: Vec::new() }).is_none());
        assert!(square(&Picture { width: 5, height: 5, rgba: vec![0; 4] }).is_none());
    }
}
