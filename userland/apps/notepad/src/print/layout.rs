//! Puts a text on pages: lines, words that wrap (Thai ones too), tables, and the glyphs of each
//! word. Lengths are in points, and places count from the upper left corner.

use harfrust::{Buffer, ClusterLevel, Font, ShapeOptions, ShaperFont, shape};

use crate::words::{self, Dictionary};

const FOLDER: &str = "/sys/fonts";
/// The fonts of the system. The first three are chosen by the style, and the others have the letters
/// that those do not.
const FILES: [&str; 6] =
    ["NotoSans-Regular.ttf", "NotoSans-Bold.ttf", "NotoSansMono-Regular.ttf", "NotoSansThai-Regular.ttf", "NotoSansThai-Bold.ttf", "NotoSansCJK-Regular.otf"];

/// From the edge of the paper to the text.
const EDGE: f32 = 54.0;
/// From one line to the next, in heights of a letter. Thai has signs above signs.
const LINE: f32 = 1.45;
pub const BODY: f32 = 10.5;
const SMALL: f32 = 8.5;
/// More pages than this are a mistake.
pub const MOST_PAGES: usize = 2000;

pub struct Face {
    pub name: &'static str,
    pub data: Vec<u8>,
    pub font: Font,
}

/// Those of the fonts that are there.
pub struct Fonts(pub [Option<Face>; FILES.len()]);

impl Fonts {
    pub fn system() -> Self {
        Self::from(FOLDER)
    }

    pub fn from(folder: &str) -> Self {
        Self(FILES.map(|name| {
            let data = std::fs::read(format!("{folder}/{name}")).ok()?;
            Some(Face { name: name.split('.').next().unwrap_or(name), font: Font::new(data.clone(), 0)?, data })
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

impl Paper {
    pub const ALL: [(Self, &str); 2] = [(Self::A4, "A4"), (Self::Letter, "Letter")];

    pub fn size(self) -> (f32, f32) {
        match self {
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub size: f32,
    pub bold: bool,
    pub mono: bool,
    pub grey: bool,
}

impl Style {
    pub const TEXT: Self = Self { size: BODY, bold: false, mono: false, grey: false };
}

pub type Spans = Vec<(String, Style)>;

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text {
        spans: Spans,
        /// From the left edge.
        indent: f32,
        /// What stands in front of the first line.
        sign: String,
        before: f32,
    },
    /// The first row is the head.
    Table(Vec<Vec<Spans>>),
}

/// A glyph: its number, its place from the start of its run, and how far it goes on.
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub id: u16,
    pub x: f32,
    pub y: f32,
    /// The letters that it stands for, in the text of the run. Empty if another one has them.
    pub text: (usize, usize),
}

/// Glyphs of one font next to each other.
#[derive(Clone, Debug)]
pub struct Run {
    pub font: usize,
    pub size: f32,
    pub grey: bool,
    pub x: f32,
    /// Where the letters stand.
    pub y: f32,
    pub text: String,
    pub glyphs: Vec<Glyph>,
}

#[derive(Default)]
pub struct Page {
    pub runs: Vec<Run>,
    /// Thin lines: left, top and width.
    pub rules: Vec<(f32, f32, f32)>,
}

struct Shaper<'a> {
    fonts: [Option<(ShaperFont<'a, 'static>, f32)>; FILES.len()],
    words: &'a Dictionary,
}

/// Runs in a row and how wide they are.
#[derive(Default)]
struct Line {
    runs: Vec<Run>,
    width: f32,
    size: f32,
}

impl<'a> Shaper<'a> {
    fn new(fonts: &'a Fonts, words: &'a Dictionary) -> Self {
        Self { fonts: fonts.0.each_ref().map(|f| f.as_ref().map(|f| (ShaperFont::new(&f.font), f32::from(f.font.units_per_em()).max(1.0)))), words }
    }

    /// The font for a letter. Signs stay with the letter before them.
    fn font(&self, c: char, style: Style, before: Option<usize>) -> usize {
        let first = if style.mono { 2 } else { usize::from(style.bold) };
        let has = |i: &usize| self.fonts[*i].as_ref().is_some_and(|f| f.0.nominal_glyph(c.into()).is_some_and(|g| g.to_u32() != 0));
        let thai = if style.bold { [4, 3] } else { [3, 4] };
        let near = before.filter(|_| words::is_mark(c) || c == '\u{0e33}');
        near.into_iter().chain([first]).chain(thai).chain([0, 1, 5]).find(has).unwrap_or(if self.fonts[first].is_some() { first } else { 0 })
    }

    /// The glyphs of a word, at `x`.
    fn shape(&self, text: &str, style: Style, line: &mut Line) {
        let mut from = 0;
        let mut now = None;
        let mut parts = Vec::new();
        for (i, c) in text.char_indices() {
            let f = self.font(c, style, now);
            if now.is_some_and(|n| n != f) {
                parts.push((from, i, now));
                from = i;
            }
            now = Some(f);
        }
        parts.push((from, text.len(), now));
        for (a, b, font) in parts {
            let Some((index, (font, units))) = font.and_then(|i| Some((i, self.fonts[i].as_ref()?))) else { continue };
            let part = &text[a..b];
            let mut buffer = Buffer::new();
            // Each letter knows its glyph, also a sign above another one.
            buffer.set_cluster_level(ClusterLevel::Characters);
            buffer.push_str(part);
            buffer.guess_segment_properties();
            if shape(font, &mut buffer, ShapeOptions::default()).is_err() {
                continue;
            }
            let scale = style.size / units;
            let (mut glyphs, mut pen) = (Vec::new(), 0.0);
            let infos = buffer.glyph_infos();
            for (n, (info, place)) in infos.iter().zip(buffer.glyph_positions()).enumerate() {
                let start = info.cluster as usize;
                let is_first = infos[..n].iter().rev().take(8).all(|i| i.cluster != info.cluster);
                let end = part[start..].chars().next().map_or(start, |c| start + c.len_utf8());
                glyphs.push(Glyph {
                    id: u16::try_from(info.glyph_id).unwrap_or(0),
                    x: pen + place.x_offset as f32 * scale,
                    y: place.y_offset as f32 * scale,
                    text: if is_first { (start, end) } else { (end, end) },
                });
                pen += place.x_advance as f32 * scale;
            }
            line.runs.push(Run { font: index, size: style.size, grey: style.grey, x: line.width, y: 0.0, text: part.into(), glyphs });
            line.width += pen;
        }
        line.size = line.size.max(style.size);
    }

    fn width(&self, text: &str, style: Style) -> f32 {
        let mut l = Line::default();
        self.shape(text, style, &mut l);
        l.width
    }

    /// Parts of a text that stay together, with the spaces behind them.
    fn parts<'t>(&self, text: &'t str) -> Vec<&'t str> {
        let mut cuts = words::breaks(text, self.words);
        let mut before = ' ';
        for (i, c) in text.char_indices() {
            let is_wide = |c: char| ('\u{2e80}'..='\u{9fff}').contains(&c) || ('\u{ac00}'..='\u{d7af}').contains(&c) || ('\u{ff00}'..='\u{ffef}').contains(&c);
            let closes = matches!(c, '、' | '。' | '，' | '．' | '」' | '』' | '）' | '！' | '？' | '：' | '；');
            if i > 0 && (before == ' ' && c != ' ' || is_wide(before) && c != ' ' && !closes || matches!(before, '-' | '/') && c.is_alphabetic()) {
                cuts.push(i);
            }
            before = c;
        }
        cuts.sort_unstable();
        cuts.dedup();
        let mut from = 0;
        let mut out = Vec::new();
        for cut in cuts.into_iter().chain([text.len()]) {
            if cut > from {
                out.push(&text[from..cut]);
                from = cut;
            }
        }
        out
    }

    /// Lines that are not wider than `room`.
    fn wrap(&self, spans: &Spans, room: f32) -> Vec<Line> {
        let mut lines = vec![Line::default()];
        for (text, style) in spans {
            for part in self.parts(text) {
                let word = part.trim_end_matches(' ');
                let line = lines.last_mut().expect("there is always one");
                line.size = line.size.max(style.size);
                let wide = self.width(word, *style);
                if line.width + wide > room && line.width > 0.0 {
                    lines.push(Line::default());
                }
                if wide > room {
                    self.cut(word, *style, room, &mut lines);
                } else {
                    self.shape(word, *style, lines.last_mut().expect("there is always one"));
                }
                // Spaces at the end of a line may go over the edge.
                self.shape(&part[word.len()..], *style, lines.last_mut().expect("there is always one"));
            }
        }
        lines
    }

    /// A word without any place to wrap, letter by letter.
    fn cut(&self, word: &str, style: Style, room: f32, lines: &mut Vec<Line>) {
        let (mut from, mut wide) = (0, lines.last().map_or(0.0, |l| l.width));
        for (i, c) in word.char_indices() {
            let own = if words::is_mark(c) { 0.0 } else { self.width(c.encode_utf8(&mut [0; 4]), style) };
            if wide + own > room && i > from {
                self.shape(&word[from..i], style, lines.last_mut().expect("there is always one"));
                lines.push(Line::default());
                (from, wide) = (i, 0.0);
            }
            wide += own;
        }
        self.shape(&word[from..], style, lines.last_mut().expect("there is always one"));
    }
}

struct Sheets<'a> {
    shaper: Shaper<'a>,
    size: (f32, f32),
    pages: Vec<Page>,
    y: f32,
}

impl Sheets<'_> {
    fn bottom(&self) -> f32 {
        self.size.1 - EDGE - 12.0
    }

    /// Makes sure that there is so much room below.
    fn room(&mut self, height: f32) {
        if self.y + height > self.bottom() && self.y > EDGE + 20.0 {
            self.pages.push(Page::default());
            self.y = EDGE;
        }
    }

    fn put(&mut self, line: Line, x: f32, top: f32) {
        let high = line.size.max(1.0);
        let page = self.pages.last_mut().expect("there is always one");
        page.runs.extend(line.runs.into_iter().map(|r| Run { x: r.x + x, y: top + high * 1.1, ..r }));
    }

    fn text(&mut self, spans: &Spans, indent: f32, sign: &str, before: f32) {
        self.y += if self.y > EDGE { before } else { 0.0 };
        for (i, line) in self.shaper.wrap(spans, self.size.0 - 2.0 * EDGE - indent).into_iter().enumerate() {
            let size = if line.size > 0.0 { line.size } else { BODY };
            let high = size * LINE;
            // A title does not stay alone at the bottom.
            self.room(if size > BODY { high * 3.0 } else { high });
            if self.pages.len() > MOST_PAGES {
                return;
            }
            if i == 0 && !sign.is_empty() {
                let mut l = Line::default();
                self.shaper.shape(sign, Style { size, ..Style::TEXT }, &mut l);
                self.put(l, EDGE + indent - 14.0, self.y);
            }
            self.put(line, EDGE + indent, self.y);
            self.y += high;
        }
    }

    fn table(&mut self, rows: &[Vec<Spans>]) {
        const GAP: f32 = 12.0;
        let count = rows.iter().map(Vec::len).max().unwrap_or(0);
        let whole = self.size.0 - 2.0 * EDGE;
        let long = |spans: &Spans| spans.iter().map(|(t, s)| self.shaper.width(t, *s)).sum::<f32>();
        let mut wide: Vec<f32> = (0..count).map(|c| rows.iter().filter_map(|r| r.get(c)).map(&long).fold(20.0, f32::max) + GAP).collect();
        // Those that are too wide share what the others leave.
        let fair = whole / count.max(1) as f32;
        let (small, large): (Vec<f32>, Vec<f32>) = wide.iter().partition(|w| **w <= fair);
        if wide.iter().sum::<f32>() > whole {
            let (left, all) = (whole - small.iter().sum::<f32>(), large.iter().sum::<f32>());
            wide.iter_mut().filter(|w| **w > fair).for_each(|w| *w *= left / all);
        }
        self.y += 6.0;
        for row in rows {
            let cells: Vec<Vec<Line>> = row.iter().zip(&wide).map(|(c, w)| self.shaper.wrap(c, (w - GAP).max(10.0))).collect();
            let high = cells.iter().map(|c| c.iter().map(|l| l.size.max(1.0) * LINE).sum::<f32>()).fold(0.0, f32::max);
            self.room(high + 6.0);
            if self.pages.len() > MOST_PAGES {
                return;
            }
            let mut x = EDGE;
            for (cell, w) in cells.into_iter().zip(&wide) {
                let mut y = self.y + 2.0;
                for line in cell {
                    let next = y + line.size.max(1.0) * LINE;
                    self.put(line, x, y);
                    y = next;
                }
                x += w;
            }
            self.y += high + 5.0;
            let rule = (EDGE, self.y, wide.iter().sum::<f32>().min(whole));
            self.pages.last_mut().expect("there is always one").rules.push(rule);
        }
        self.y += 6.0;
    }
}

/// Puts blocks on pages, with the title above and the number below. `None`: there are too many.
pub fn pages(title: &str, blocks: &[Block], paper: Paper, fonts: &Fonts, words: &Dictionary) -> Option<Vec<Page>> {
    let mut s = Sheets { shaper: Shaper::new(fonts, words), size: paper.size(), pages: vec![Page::default()], y: EDGE };
    for b in blocks {
        match b {
            Block::Text { spans, indent, sign, before } => s.text(spans, *indent, sign, *before),
            Block::Table(rows) => s.table(rows),
        }
        if s.pages.len() > MOST_PAGES {
            return None;
        }
    }
    let grey = Style { size: SMALL, grey: true, ..Style::TEXT };
    let count = s.pages.len();
    for (i, page) in s.pages.iter_mut().enumerate() {
        let mut put = |text: String, y: f32, right: bool| {
            // One line has to be enough for a name.
            let line = s.shaper.wrap(&vec![(text, grey)], s.size.0 - 2.0 * EDGE).into_iter().next().unwrap_or_default();
            let x = if right { s.size.0 - EDGE - line.width } else { EDGE };
            page.runs.extend(line.runs.into_iter().map(|r| Run { x: r.x + x, y, ..r }));
        };
        put(title.into(), EDGE - 20.0, false);
        put(format!("{} / {count}", i + 1), s.size.1 - EDGE + 18.0, true);
    }
    Some(s.pages)
}

/// The lines of a plain text.
pub fn plain(text: &str, mono: bool) -> Vec<Block> {
    let line = |l: &str| {
        let mut out = String::with_capacity(l.len());
        let mut column = 0;
        for c in l.chars().filter(|c| *c == '\t' || !c.is_control()) {
            let n = if c == '\t' { 4 - column % 4 } else { 1 };
            column += if words::is_mark(c) { 0 } else { n };
            if c == '\t' { out.extend(std::iter::repeat_n(' ', n)) } else { out.push(c) }
        }
        Block::Text { spans: vec![(out, Style { mono, ..Style::TEXT })], indent: 0.0, sign: String::new(), before: 0.0 }
    };
    text.lines().map(line).collect()
}

/// `**bold**` and `` `code` `` in a line.
fn marked(text: &str, base: Style) -> Spans {
    let mut out = Spans::new();
    let (mut style, mut from) = (base, 0);
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let long = if rest.starts_with('`') {
            1
        } else if rest.starts_with("**") && !style.mono {
            2
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        if i > from {
            out.push((text[from..i].into(), style));
        }
        if long == 1 {
            style.mono = !style.mono
        } else {
            style.bold = !style.bold
        }
        i += long;
        from = i;
    }
    if from < text.len() {
        out.push((text[from..].into(), style));
    }
    out
}

/// The part of Markdown that the pages of Help use: titles, lists, tables, code and paragraphs.
pub fn markdown(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(l) = lines.next() {
        let t = l.trim_start();
        let deep = (l.len() - t.len()) as f32 * 7.0;
        let hashes = t.len() - t.trim_start_matches('#').len();
        let block = |spans, indent, sign: &str, before| Block::Text { spans, indent, sign: sign.into(), before };
        if t.is_empty() {
            continue;
        }
        if t.starts_with("```") {
            out.extend(lines.by_ref().take_while(|l| !l.trim_start().starts_with("```")).map(|l| match plain(l, true).pop() {
                Some(Block::Text { spans, .. }) => block(spans, 12.0, "", 0.0),
                _ => block(Spans::new(), 12.0, "", 0.0),
            }));
        } else if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            let size = [17.0, 14.0, 12.0][hashes.min(3) - 1];
            out.push(block(marked(t[hashes..].trim(), Style { size, bold: true, ..Style::TEXT }), 0.0, "", size * 0.8));
        } else if t.starts_with('|') {
            let mut rows = Vec::new();
            let mut next = Some(t);
            while let Some(row) = next {
                let cells = row.trim().trim_matches('|');
                if !cells.chars().all(|c| matches!(c, '-' | ':' | '|' | ' ')) {
                    let style = Style { bold: rows.is_empty(), size: BODY - 1.0, ..Style::TEXT };
                    rows.push(cells.split('|').map(|c| marked(c.trim(), style)).collect());
                }
                next = lines.next_if(|l| l.trim_start().starts_with('|'));
            }
            out.push(Block::Table(rows));
        } else {
            let number = t.find(". ").filter(|i| t[..*i].bytes().all(|b| b.is_ascii_digit()) && *i > 0);
            let (sign, rest) = match (t.strip_prefix("- ").or(t.strip_prefix("* ")), number) {
                (Some(rest), _) => ("•", rest),
                (_, Some(i)) => (&t[..=i], &t[i + 2..]),
                _ => ("", t),
            };
            let mut whole = rest.to_owned();
            // The next lines go on with it, unless they start something.
            while let Some(more) = lines.next_if(|l| {
                let l = l.trim_start();
                !l.is_empty() && !l.starts_with(['#', '|', '`', '-', '*']) && !l.starts_with(|c: char| c.is_ascii_digit())
            }) {
                whole.push(' ');
                whole.push_str(more.trim());
            }
            let indent = if sign.is_empty() { 0.0 } else { 18.0 + deep };
            out.push(block(marked(&whole, Style::TEXT), indent, sign, if sign.is_empty() { 5.0 } else { 2.0 }));
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn fonts() -> Fonts {
        Fonts::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../assets/fonts"))
    }

    fn lines(page: &Page) -> Vec<String> {
        let mut out: Vec<(f32, String)> = Vec::new();
        for r in &page.runs {
            match out.iter_mut().find(|l| l.0 == r.y) {
                Some(l) => l.1.push_str(&r.text),
                None => out.push((r.y, r.text.clone())),
            }
        }
        out.into_iter().map(|l| l.1.trim_end().to_owned()).collect()
    }

    fn laid(text: &str) -> Vec<Page> {
        pages("t", &plain(text, false), Paper::A4, &fonts(), &Dictionary::new("สวัสดี\nครับ\nวันนี้\nอากาศ\nดี")).unwrap()
    }

    #[test]
    fn nothing_is_wider_than_the_paper() {
        let texts = ["word ".repeat(200), "x".repeat(500), "สวัสดีครับวันนี้อากาศดี".repeat(30), "ที่นี่".repeat(100), "漢字かな".repeat(60)];
        let pages = laid(&texts.join("\n"));
        for p in &pages {
            for r in &p.runs {
                let end = r.glyphs.last().map_or(0.0, |g| r.x + g.x);
                assert!(r.x >= EDGE - 0.01 && end < Paper::A4.size().0 - EDGE + 1.0, "{end}: {}", r.text);
                assert!(r.y > 20.0 && r.y < Paper::A4.size().1 - 20.0);
                assert!(r.glyphs.iter().all(|g| g.id != 0), "{}", r.text);
            }
        }
        // Everything is there, in its order.
        let all: String = pages.iter().flat_map(lines).filter(|l| l != "t" && !l.contains(" / ")).collect();
        let bare = |s: &str| s.replace(' ', "");
        assert_eq!(bare(&all), bare(&texts.concat()));
    }

    #[test]
    fn thai_wraps_between_words() {
        let page = laid(&"สวัสดีครับวันนี้อากาศดี".repeat(30)).remove(0);
        let all = lines(&page);
        for l in all.iter().filter(|l| l.starts_with(words::is_thai)) {
            assert!(["สวัสดี", "ครับ", "วันนี้", "อากาศ", "ดี"].iter().any(|w| l.starts_with(w)), "{l}");
        }
    }

    #[test]
    fn signs_stand_above_their_letter() {
        // The tone is above the vowel, which is above the letter: neither moves the pen.
        let page = laid("ที่").remove(0);
        let run = page.runs.iter().find(|r| r.text == "ที่").unwrap();
        assert_eq!((run.font, run.glyphs.len()), (3, 3));
        let (f, d) = (fonts(), Dictionary::new(""));
        let wide = |t: &str| Shaper::new(&f, &d).width(t, Style::TEXT);
        assert!((wide("ที่") - wide("ท")).abs() < 0.01 && wide("ทก") > wide("ท"));
        assert!(run.glyphs[1].x <= wide("ท") + 0.1 && run.glyphs[2].x <= wide("ท") + 0.1);
        assert_eq!(run.glyphs[0].text.0, 0);
    }

    #[test]
    fn long_texts_go_on_and_have_an_end() {
        let pages = laid(&"a\n".repeat(200));
        assert!(pages.len() > 2 && pages.len() < 8);
        assert!(lines(&pages[1]).contains(&format!("2 / {}", pages.len())));
        assert!(super::pages("t", &plain(&"a\n".repeat(200_000), false), Paper::A4, &fonts(), &Dictionary::new("")).is_none());
        assert_eq!(laid("").len(), 1);
    }

    #[test]
    fn markdown_loses_its_signs() {
        let m = markdown("## A **title**\nSome `code` and\nmore.\n\n- one\n- two\n1. first\n\n| A | B |\n|---|---|\n| x | `y` |\n```\n a  b\n```\n");
        let text = |b: &Block| match b {
            Block::Text { spans, sign, .. } => format!("{sign}{}", spans.iter().map(|s| s.0.as_str()).collect::<String>()),
            Block::Table(rows) => format!("{} rows", rows.len()),
        };
        assert_eq!(m.iter().map(text).collect::<Vec<_>>(), ["A title", "Some code and more.", "•one", "•two", "1.first", "2 rows", " a  b"]);
        assert!(pages("t", &m, Paper::Letter, &fonts(), &Dictionary::new("")).is_some());
    }

    #[test]
    fn tabs_go_to_their_columns() {
        let Block::Text { spans, .. } = &plain("a\tb\t\u{7}c", true)[0] else { panic!() };
        assert_eq!(spans[0].0, "a   b   c");
    }
}
