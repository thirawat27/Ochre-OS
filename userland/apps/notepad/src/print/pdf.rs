//! Writes pages as a PDF file. The letters bring their fonts along, cut down to what is used, and
//! what they stand for, so that the text can be found and copied.

use std::collections::BTreeMap;
use std::fmt::Write;

use miniz_oxide::deflate::compress_to_vec_zlib;
use subsetter::{GlyphRemapper, subset};

use super::layout::{Fonts, Page, Paper, Run};

/// The objects of a file. Their numbers start at 1.
#[derive(Default)]
struct Objects(Vec<Vec<u8>>);

impl Objects {
    fn add(&mut self, body: impl Into<Vec<u8>>) -> usize {
        self.0.push(body.into());
        self.0.len()
    }

    fn stream(&mut self, head: &str, data: &[u8]) -> usize {
        let data = compress_to_vec_zlib(data, 6);
        let mut body = format!("<< {head} /Filter /FlateDecode /Length {} >>\nstream\n", data.len()).into_bytes();
        body.extend(data);
        body.extend(b"\nendstream");
        self.add(body)
    }

    fn file(&self, root: usize, info: usize) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut places = Vec::new();
        for (i, body) in self.0.iter().enumerate() {
            places.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        }
        let table = out.len();
        let mut end = format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1);
        places.iter().for_each(|p| _ = writeln!(end, "{p:010} 00000 n "));
        _ = write!(end, "trailer\n<< /Size {} /Root {root} 0 R /Info {info} 0 R >>\nstartxref\n{table}\n%%EOF\n", places.len() + 1);
        out.extend(end.bytes());
        out
    }
}

/// A text for people, or for the table of letters.
fn hex(text: &str) -> String {
    text.encode_utf16().map(|u| format!("{u:04X}")).collect()
}

/// A table of an OpenType font.
fn table<'a>(font: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let two = |at: usize| Some(usize::from(u16::from_be_bytes(font.get(at..at + 2)?.try_into().ok()?)));
    let four = |at: usize| Some(u32::from_be_bytes(font.get(at..at + 4)?.try_into().ok()?) as usize);
    let entry = (0..two(4)?).map(|i| 12 + 16 * i).find(|at| font.get(*at..*at + 4) == Some(name))?;
    font.get(four(entry + 8)?..four(entry + 8)?.checked_add(four(entry + 12)?)?)
}

/// What is known about a font: which of its glyphs are used, and what they stand for.
#[derive(Default)]
struct Used {
    glyphs: GlyphRemapper,
    letters: BTreeMap<u16, String>,
    /// Thousandths of the size, for each used glyph.
    widths: Vec<f32>,
}

impl Used {
    fn add(&mut self, run: &Run, advance: impl Fn(u16) -> f32) {
        for g in &run.glyphs {
            let new = self.glyphs.remap(g.id);
            while self.widths.len() < usize::from(self.glyphs.num_gids()) {
                // The first one is the box for a missing letter.
                self.widths.push(advance(if self.widths.is_empty() { 0 } else { g.id }));
            }
            let text = run.text.get(g.text.0..g.text.1).unwrap_or("");
            if !text.is_empty() {
                self.letters.entry(new).or_insert_with(|| text.into());
            }
        }
    }

    /// Writes the font. Returns the number of its object.
    fn write(&self, o: &mut Objects, name: &str, data: &[u8]) -> Option<usize> {
        let small = subset(data, 0, &self.glyphs).ok()?;
        let units = table(data, b"head").and_then(|h| h.get(18..20)).map_or(1000.0, |b| f32::from(u16::from_be_bytes([b[0], b[1]])).max(1.0));
        let number = |t: &[u8; 4], at: usize| {
            table(data, t).and_then(|h| h.get(at..at + 2)).map_or(0.0, |b| f32::from(i16::from_be_bytes([b[0], b[1]])) * 1000.0 / units)
        };
        let bounds = [36, 38, 40, 42].map(|at| format!("{:.0}", number(b"head", at))).join(" ");
        let (up, down) = (number(b"hhea", 4), number(b"hhea", 6));
        // Fonts with other curves are kept in another way.
        let (kind, key, file) = match table(&small, b"CFF ") {
            Some(cff) => ("CIDFontType0", "FontFile3", o.stream("/Subtype /CIDFontType0C", cff)),
            None => ("CIDFontType2", "FontFile2", o.stream(&format!("/Length1 {}", small.len()), &small)),
        };
        // Six letters tell that not all glyphs are there.
        let name = format!("OCHREP+{name}");
        let about = o.add(format!(
            "<< /Type /FontDescriptor /FontName /{name} /Flags 4 /FontBBox [{bounds}] /ItalicAngle 0 /Ascent {up:.0} /Descent {down:.0} /CapHeight {up:.0} /StemV 80 /{key} {file} 0 R >>"
        ));
        let widths: String = self.widths.iter().map(|w| format!("{w:.1} ")).collect();
        let map = if kind == "CIDFontType2" { "/CIDToGIDMap /Identity " } else { "" };
        let inner = o.add(format!(
            "<< /Type /Font /Subtype /{kind} /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> {map}/FontDescriptor {about} 0 R /DW 0 /W [0 [{widths}]] >>"
        ));
        let mut letters = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        let all: Vec<_> = self.letters.iter().collect();
        for part in all.chunks(100) {
            _ = writeln!(letters, "{} beginbfchar", part.len());
            part.iter().for_each(|(g, t)| _ = writeln!(letters, "<{g:04X}> <{}>", hex(t)));
            letters.push_str("endbfchar\n");
        }
        letters.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        let letters = o.stream("", letters.as_bytes());
        Some(
            o.add(format!("<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H /DescendantFonts [{inner} 0 R] /ToUnicode {letters} 0 R >>")),
        )
    }
}

/// The commands that draw a run.
fn draw(run: &Run, height: f32, used: &Used, out: &mut String) {
    if run.glyphs.is_empty() {
        return;
    }
    // Signs may stand in another order than they are written, as in น้ำ.
    let letters: String = run.glyphs.iter().filter_map(|g| used.letters.get(&used.glyphs.get(g.id)?)).map(String::as_str).collect();
    let differs = letters != run.text;
    if differs {
        _ = write!(out, "/Span << /ActualText <FEFF{}> >> BDC ", hex(&run.text));
    }
    let ink = if run.grey { "0.4 g" } else { "0 g" };
    _ = write!(out, "BT {ink} /F{} {:.2} Tf ", run.font, run.size);
    // Where the next glyph comes by itself, if there is a line of them.
    let mut pen: Option<(f32, f32)> = None;
    for g in &run.glyphs {
        let new = used.glyphs.get(g.id).unwrap_or(0);
        match pen {
            Some((x, y)) if y == g.y => {
                let away = (x - g.x) * 1000.0 / run.size;
                if away.abs() > 0.5 {
                    _ = write!(out, "{away:.1} ");
                }
            }
            _ => {
                if pen.is_some() {
                    out.push_str("] TJ ");
                }
                _ = write!(out, "1 0 0 1 {:.2} {:.2} Tm [", run.x + g.x, height - run.y + g.y);
            }
        }
        _ = write!(out, "<{new:04X}> ");
        let wide = used.widths.get(usize::from(new)).copied().unwrap_or(0.0);
        pen = Some((g.x + wide * run.size / 1000.0, g.y));
    }
    out.push_str(if differs { "] TJ ET EMC\n" } else { "] TJ ET\n" });
}

/// The file with these pages.
pub fn write(title: &str, pages: &[Page], paper: Paper, fonts: &Fonts) -> Vec<u8> {
    let mut used: Vec<Used> = fonts.0.iter().map(|_| Used::default()).collect();
    for run in pages.iter().flat_map(|p| &p.runs) {
        let Some(face) = &fonts.0[run.font] else { continue };
        let (shaper, units) = (harfrust::ShaperFont::new(&face.font), f32::from(face.font.units_per_em()).max(1.0));
        used[run.font].add(run, |g| shaper.glyph_h_advance(u32::from(g).into()) as f32 * 1000.0 / units);
    }
    let mut o = Objects::default();
    let mut names = String::new();
    for (i, (u, face)) in used.iter().zip(&fonts.0).enumerate() {
        if let (false, Some(face)) = (u.widths.is_empty(), face)
            && let Some(n) = u.write(&mut o, face.name, &face.data)
        {
            _ = write!(names, "/F{i} {n} 0 R ");
        }
    }
    let (width, height) = paper.size();
    // The list of the pages comes after them: two objects for each.
    let list = o.0.len() + 2 * pages.len() + 1;
    let mut kids = String::new();
    for p in pages {
        let mut c = String::new();
        p.runs.iter().for_each(|r| draw(r, height, &used[r.font], &mut c));
        p.rules.iter().for_each(|(x, y, w)| _ = writeln!(c, "0.75 g {x:.2} {:.2} {w:.2} 0.5 re f", height - y));
        let content = o.stream("", c.as_bytes());
        let page =
            o.add(format!("<< /Type /Page /Parent {list} 0 R /MediaBox [0 0 {width} {height}] /Resources << /Font << {names}>> >> /Contents {content} 0 R >>"));
        _ = write!(kids, "{page} 0 R ");
    }
    let list = o.add(format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()));
    let root = o.add(format!("<< /Type /Catalog /Pages {list} 0 R >>"));
    let info = o.add(format!("<< /Title <FEFF{}> /Producer (Ochre OS) >>", hex(title)));
    o.file(root, info)
}

#[cfg(test)]
pub mod tests {
    use super::super::layout::{self, tests::fonts};
    use super::*;
    use crate::words::Dictionary;

    pub fn sample(text: &str) -> Vec<u8> {
        let f = fonts();
        let pages = layout::pages("ชื่อ", &layout::markdown(text), Paper::A4, &f, &Dictionary::new("")).unwrap();
        write("ชื่อ", &pages, Paper::A4, &f)
    }

    #[test]
    fn a_reader_opens_it_and_sees_ink() {
        let pdf = sample("# Hello\n\nที่นี่มีน้ำ and `code` and 漢字\n\n| a | b |\n|--|--|\n| c | d |");
        assert!(pdf.len() < 120_000, "{} bytes: the fonts are not cut down", pdf.len());
        if let Ok(p) = std::env::var("PRINT_SAMPLE") {
            std::fs::write(p, &pdf).unwrap();
        }
        let d = pdfview::document::Document::parse(pdf, "").ok().unwrap();
        let facts = d.facts();
        assert_eq!((facts.pages.len(), facts.title.as_deref()), (1, Some("ชื่อ")));
        assert!((facts.pages[0].0 - 595.28).abs() < 0.1);
    }

    #[test]
    fn letters_can_be_copied() {
        let f = fonts();
        let pages = layout::pages("", &layout::plain("Ab", false), Paper::A4, &f, &Dictionary::new("")).unwrap();
        let mut u = Used::default();
        u.add(pages[0].runs.iter().find(|r| r.text == "Ab").unwrap(), |_| 500.0);
        assert_eq!(u.letters.into_values().collect::<Vec<_>>(), ["A", "b"]);
        assert_eq!(u.widths, [500.0; 3]);
        assert_eq!(hex("Aก"), "00410E01");
    }

    #[test]
    fn signs_in_another_order_are_told() {
        let f = fonts();
        let commands = |t: &str| {
            let pages = layout::pages("", &layout::plain(t, false), Paper::A4, &f, &Dictionary::new("")).unwrap();
            let run = pages[0].runs.iter().find(|r| r.text == t).unwrap();
            let (mut u, mut out) = (Used::default(), String::new());
            u.add(run, |_| 500.0);
            draw(run, 800.0, &u, &mut out);
            out
        };
        assert!(commands("น้ำ").contains(&format!("/ActualText <FEFF{}>", hex("น้ำ"))));
        assert!(!commands("กา").contains("ActualText"));
    }

    #[test]
    fn the_table_of_the_objects_is_right() {
        let mut o = Objects::default();
        o.add("<< >>");
        o.stream("", b"abc");
        let f = o.file(1, 2);
        let text = String::from_utf8_lossy(&f);
        let at: usize = text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(f[at..].starts_with(b"xref\n0 3\n"));
        let second: usize = std::str::from_utf8(&f[at + 9 + 40..at + 9 + 50]).unwrap().parse().unwrap();
        assert!(f[second..].starts_with(b"2 0 obj"));
    }
}
