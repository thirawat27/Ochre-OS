//! A font file: what it says about itself, the characters that it has, and pictures of its text.

use alovira::{TextEngine, TextStyle};
use ttf_parser::cmap::{Format, Subtable};
use ttf_parser::name_id;

/// Larger files are not read. The font of the system with all Chinese characters has 16 MB.
pub const MOST_BYTES: u64 = 64 << 20;
/// A picture is not wider or higher than this.
const MOST_SIDE: f32 = 4096.0;

/// Blocks of characters by name, first and last. In the order of the list in the window.
pub const BLOCKS: [(&str, u32, u32); 22] = [
    ("Basic Latin", 0x20, 0x7f),
    ("Latin-1", 0xa0, 0xff),
    ("Latin Extended", 0x100, 0x24f),
    ("Phonetic letters", 0x250, 0x2ff),
    ("Greek", 0x370, 0x3ff),
    ("Cyrillic", 0x400, 0x52f),
    ("Hebrew", 0x590, 0x5ff),
    ("Arabic", 0x600, 0x6ff),
    ("Devanagari", 0x900, 0x97f),
    ("Thai", 0xe00, 0xe7f),
    ("Lao", 0xe80, 0xeff),
    ("Vietnamese", 0x1ea0, 0x1eff),
    ("Punctuation", 0x2000, 0x206f),
    ("Currency", 0x20a0, 0x20cf),
    ("Arrows", 0x2190, 0x21ff),
    ("Math", 0x2200, 0x22ff),
    ("Box drawing and shapes", 0x2500, 0x25ff),
    ("Symbols", 0x2600, 0x27bf),
    ("Japanese kana", 0x3040, 0x30ff),
    ("Chinese characters", 0x4e00, 0x9fff),
    ("Korean Hangul", 0xac00, 0xd7af),
    ("Emoji", 0x1f300, 0x1faff),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub family: String,
    pub style: String,
    pub glyphs: u16,
    pub mono: bool,
    /// Name in English for `tr`, and the text.
    pub facts: Vec<(&'static str, String)>,
    /// Characters with a glyph, in order.
    pub chars: Vec<char>,
}

/// One line of a name, and not without an end.
fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(600).collect()
}

impl Info {
    pub fn read(data: &[u8]) -> Option<Self> {
        let face = ttf_parser::Face::parse(data, 0).ok()?;
        let name = |id: u16| {
            let all = || face.names().into_iter().filter(move |n| n.name_id == id);
            // English of the United States if there is one, else any.
            let best = all().filter(|n| n.language_id == 0x409).chain(all()).find_map(|n| n.to_string());
            best.map(|s| clean(&s)).filter(|s| !s.is_empty())
        };
        let family = name(name_id::TYPOGRAPHIC_FAMILY).or(name(name_id::FAMILY)).unwrap_or_default();
        let style = name(name_id::TYPOGRAPHIC_SUBFAMILY).or(name(name_id::SUBFAMILY)).unwrap_or_default();
        let known = [
            ("Version", name_id::VERSION),
            ("Designer", name_id::DESIGNER),
            ("Maker", name_id::MANUFACTURER),
            ("Copyright", name_id::COPYRIGHT_NOTICE),
            ("Licence", name_id::LICENSE),
            ("Address of the licence", name_id::LICENSE_URL),
        ];
        let facts = known.into_iter().filter_map(|(title, id)| Some((title, name(id)?))).collect();
        // Every character is asked for, and not the table for its list: a damaged one can claim
        // billions in a few bytes. The formats that no text font needs would be slow to ask.
        let is_plain = |t: &Subtable| t.is_unicode() && !matches!(t.format, Format::ManyToOneRangeMappings(_) | Format::UnicodeVariationSequences(_));
        let tables: Vec<_> = face.tables().cmap.into_iter().flat_map(|c| c.subtables).filter(is_plain).take(8).collect();
        let is_there = |c: &char| !c.is_control() && tables.iter().any(|t| t.glyph_index(u32::from(*c)).is_some_and(|g| g.0 != 0));
        // The planes behind these have no characters, or only private ones.
        let chars: Vec<char> = ('\0'..='\u{3ffff}').filter(is_there).collect();
        Some(Self { family, style, glyphs: face.number_of_glyphs(), mono: face.is_monospaced(), facts, chars })
    }

    pub fn title(&self) -> String {
        match (self.family.as_str(), self.style.as_str()) {
            ("", _) => String::new(),
            (f, "" | "Regular") => f.into(),
            (f, s) => format!("{f} {s}"),
        }
    }

    pub fn has(&self, text: &str) -> bool {
        text.chars().all(|c| c.is_whitespace() || self.chars.binary_search(&c).is_ok())
    }

    /// The characters of a block.
    pub fn block(&self, i: usize) -> &[char] {
        let Some((_, from, to)) = BLOCKS.get(i) else { return &self.chars };
        let from = self.chars.partition_point(|c| u32::from(*c) < *from);
        let to = self.chars.partition_point(|c| u32::from(*c) <= *to);
        &self.chars[from..to]
    }

    /// The blocks in which it has something.
    pub fn blocks(&self) -> Vec<usize> {
        (0..BLOCKS.len()).filter(|i| self.block(*i).iter().any(|c| !c.is_whitespace())).collect()
    }
}

/// White text on nothing: 8 bits for each of red, green, blue and opacity.
#[derive(Debug, PartialEq)]
pub struct Drawn {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Drawn {
    fn new(width: u32, height: u32) -> Self {
        Self { width, height, rgba: [255, 255, 255, 0].repeat(width as usize * height as usize) }
    }

    fn put(&mut self, x: i32, y: i32, color: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let at = (y as usize * self.width as usize + x as usize) * 4;
        // Letters that touch each other do not make holes.
        if color[3] >= self.rgba[at + 3] {
            self.rgba[at..at + 4].copy_from_slice(&color);
        }
    }
}

/// Draws with one font and no other.
pub struct Pen(TextEngine);

impl Pen {
    /// `None` if the file is no font that can be drawn.
    pub fn new(data: Vec<u8>) -> Option<Self> {
        let mut engine = TextEngine::from_fonts([]);
        let family = engine.add_font(data).into_iter().next()?;
        engine.set_family(family);
        Some(Self(engine))
    }

    fn write(&mut self, out: &mut Drawn, text: &str, size: f32, width: Option<f32>, scale: f32, place: impl Fn(f32, f32) -> (f32, f32)) {
        let l = self.0.layout(text, &TextStyle::new(size), width);
        let (x, y) = place(l.size.x, l.size.y);
        for g in &l.glyphs {
            let (key, [gx, gy]) = g.place(alovira::vec2(x * scale, y * scale), scale);
            let Some(i) = self.0.rasterize(key) else { continue };
            for row in 0..i.height as i32 {
                for col in 0..i.width as i32 {
                    let at = row as usize * i.width as usize + col as usize;
                    let color = if i.colored {
                        i.data.get(at * 4..at * 4 + 4).map_or([0; 4], |p| [p[0], p[1], p[2], p[3]])
                    } else {
                        [255, 255, 255, i.data.get(at).copied().unwrap_or(0)]
                    };
                    if color[3] > 0 {
                        out.put(gx + i.left + col, gy - i.top + row, color);
                    }
                }
            }
        }
    }

    /// Lines of text, at most so many points wide.
    pub fn text(&mut self, text: &str, size: f32, width: f32, scale: f32) -> Drawn {
        self.0.begin_frame(0.0, scale);
        let l = self.0.layout(text, &TextStyle::new(size), Some(width));
        // Some letters reach over the edges of their line.
        let pad = (0.3 * size).ceil();
        let side = |v: f32| ((v + 2.0 * pad) * scale).ceil().clamp(1.0, MOST_SIDE) as u32;
        let mut out = Drawn::new(side(l.size.x), side(l.size.y));
        self.write(&mut out, text, size, Some(width), scale, |_, _| (pad, pad));
        out
    }

    /// How far the text of [`Pen::text`] stands from the edges of its picture.
    pub fn pad(size: f32) -> f32 {
        (0.3 * size).ceil()
    }

    /// A row of characters, each in the middle of its cell.
    pub fn cells(&mut self, chars: &[char], cell: f32, size: f32, scale: f32) -> Drawn {
        self.0.begin_frame(0.0, scale);
        let side = |v: f32| (v * scale).round().clamp(1.0, MOST_SIDE) as u32;
        let mut out = Drawn::new(side(cell * chars.len() as f32), side(cell));
        for (i, c) in chars.iter().enumerate() {
            let left = cell * i as f32;
            self.write(&mut out, c.encode_utf8(&mut [0; 4]), size, None, scale, |w, h| (left + 0.5 * (cell - w), 0.5 * (cell - h)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THAI: &[u8] = include_bytes!("../../../../assets/fonts/NotoSansThai-Regular.ttf");

    #[test]
    fn a_font() {
        let i = Info::read(THAI).unwrap();
        assert_eq!((i.title().as_str(), i.mono), ("Noto Sans Thai", false));
        assert!(i.has("สวัสดี ครับ") && !i.has("Ж"));
        assert!(i.facts.iter().any(|f| f.0 == "Licence" && f.1.contains("Open Font License")));
        let thai = BLOCKS.iter().position(|b| b.0 == "Thai").unwrap();
        assert!(i.blocks().contains(&thai) && i.block(thai).len() == 87);
        assert_eq!(i.block(usize::MAX), i.chars);
        assert!(i.chars.is_sorted() && i.chars.len() <= i.glyphs.into());
    }

    #[test]
    fn pictures() {
        let mut p = Pen::new(THAI.to_vec()).unwrap();
        let inked = |d: &Drawn| d.rgba.chunks(4).filter(|p| p[3] > 100).count();
        let (small, large) = (p.text("ที่นี่", 12.0, 500.0, 1.0), p.text("ที่นี่", 48.0, 500.0, 1.0));
        assert!(large.height > 3 * small.height && inked(&large) > 8 * inked(&small));
        assert_eq!(small.rgba.len(), (small.width * small.height * 4) as usize);
        let row = p.cells(&['ก', 'ข'], 40.0, 24.0, 1.5);
        assert_eq!((row.width, row.height), (120, 60));
        assert!(inked(&row) > 50);
        // Nothing to draw, and far too much.
        assert_eq!(inked(&p.text("", 20.0, 100.0, 1.0)), 0);
        assert!(p.text(&"ก ".repeat(5000), 200.0, 50.0, 2.0).height <= MOST_SIDE as u32);
    }

    #[test]
    fn no_fonts() {
        for bad in [&b""[..], b"hello", &THAI[..200], &[0; 5000]] {
            assert_eq!(Info::read(bad).map(|i| i.chars.len()).unwrap_or(0), 0);
            assert!(Pen::new(bad.to_vec()).is_none());
        }
        // Damaged anywhere, also in the lists of tables and characters.
        let mut seed = 7u32;
        for round in 0..400 {
            let mut b = THAI.to_vec();
            for _ in 0..4 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let room = if round % 2 == 0 { 400 } else { b.len() };
                b[(seed >> 8) as usize % room] = seed as u8;
            }
            if let (Some(i), Some(mut p)) = (Info::read(&b), Pen::new(b)) {
                assert!(i.chars.len() < 0x11_0000);
                _ = p.cells(&i.chars[..i.chars.len().min(6)], 20.0, 14.0, 1.0);
            }
        }
    }
}
