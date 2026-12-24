//! Documents: from a file to pixels, with hayro.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::font::{FallbackFontQuery, FontData, FontQuery};
use hayro::hayro_interpret::hayro_cmap::CidFamily;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData};
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};

use crate::say;

/// Larger files are not read.
const MOST_BYTES: u64 = 256 << 20;
/// Most pixels of a page that is drawn as a whole.
pub const MOST_PIXELS: f32 = 6e6;
/// Longest side of a picture. The renderer counts pixels with 16 bits.
const MOST_SIDE: f32 = 16000.0;
/// Longest and shortest side of a page, in points. Others are made to fit.
const PAGE_SIDES: (f32, f32) = (1.0, 14400.0);

/// Why there is no document.
#[derive(Debug, PartialEq)]
pub enum Wrong {
    /// It needs a password, or another one.
    Password,
    Other(String),
}

/// What the window has to know of a document.
#[derive(Debug)]
pub struct Facts {
    /// Width and height of each page in points, 72 to an inch.
    pub pages: Vec<(f32, f32)>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub bytes: u64,
}

/// A part of a page: the page is drawn `scale` pixels to a point, and this rectangle cut out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub page: usize,
    pub scale: f32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Part {
    /// All of a page, as large as wanted if that is not too much.
    pub fn whole(page: usize, size: (f32, f32), wanted: f32) -> Self {
        let scale = wanted.min((MOST_PIXELS / (size.0 * size.1)).sqrt()).min(MOST_SIDE / size.0.max(size.1));
        let side = |v: f32| ((v * scale).round() as u32).max(1);
        Self { page, scale, x: 0, y: 0, width: side(size.0), height: side(size.1) }
    }

    pub fn pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }
}

pub struct Document {
    pdf: Pdf,
    password: String,
}

fn other(english: &'static str, thai: &'static str) -> Wrong {
    Wrong::Other(say(english, thai).into())
}

/// The bytes of a file, if it is not too large.
pub fn load(path: &str) -> Result<Vec<u8>, Wrong> {
    let cannot = |e: std::io::Error| Wrong::Other(format!("{}: {e}", say("Cannot read the file", "อ่านไฟล์ไม่ได้")));
    if std::fs::metadata(path).map_err(cannot)?.len() > MOST_BYTES {
        return Err(other("The file is too large.", "ไฟล์ใหญ่เกินไป"));
    }
    std::fs::read(path).map_err(cannot)
}

impl Document {
    pub fn parse(data: impl Into<PdfData>, password: &str) -> Result<Self, Wrong> {
        let data = data.into();
        let bytes = data.as_ref();
        if bytes.is_empty() {
            return Err(other("The file is empty.", "ไฟล์ว่างเปล่า"));
        }
        // Some files have something else before the document.
        let named = bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-");
        let pdf = Pdf::new_with_password(data, password).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Wrong::Password,
            LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm) => {
                other("The document is protected in a way that is not supported.", "เอกสารถูกป้องกันด้วยวิธีที่ไม่รองรับ")
            }
            LoadPdfError::Decryption(DecryptionError::InvalidEncryption) => other("The protection of the document is damaged.", "ข้อมูลการป้องกันของเอกสารเสียหาย"),
            LoadPdfError::Invalid if named => other("The document is damaged or not complete.", "เอกสารเสียหายหรือไม่สมบูรณ์"),
            LoadPdfError::Invalid => other("This is not a PDF document.", "ไฟล์นี้ไม่ใช่เอกสาร PDF"),
        })?;
        if pdf.pages().is_empty() {
            return Err(other("The document has no pages.", "เอกสารไม่มีหน้า"));
        }
        Ok(Self { pdf, password: password.into() })
    }

    /// The same document, without what was kept in memory while pages were drawn.
    pub fn again(&self) -> Result<Self, Wrong> {
        Self::parse(self.pdf.data().clone(), &self.password)
    }

    pub fn facts(&self) -> Facts {
        let about = self.pdf.metadata();
        Facts {
            pages: self.pdf.pages().iter().map(size).collect(),
            title: about.title.as_deref().and_then(text),
            author: about.author.as_deref().and_then(text),
            bytes: self.pdf.data().as_ref().len() as u64,
        }
    }

    /// Draws a part of a page. Also says whether something on the page could not be drawn.
    pub fn draw<'a>(&'a self, cache: &RenderCache<'a>, part: Part) -> Option<(Pixmap, bool)> {
        let page = self.pdf.pages().get(part.page)?;
        let (width, height) = (u16::try_from(part.width).ok()?, u16::try_from(part.height).ok()?);
        if width == 0 || height == 0 {
            return None;
        }
        let missing = Arc::new(AtomicBool::new(false));
        let (tell, tell_too) = (missing.clone(), missing.clone());
        let settings = InterpreterSettings {
            font_resolver: Arc::new(move |query| {
                let (data, all) = font(query);
                tell.fetch_or(!all, Ordering::Relaxed);
                Some((data, 0))
            }),
            warning_sink: Arc::new(move |_| tell_too.store(true, Ordering::Relaxed)),
            ..Default::default()
        };
        // A size that no page has was changed, so both directions have a scale of their own.
        let (is, shown) = (page.render_dimensions(), size(page));
        let scale = |shown: f32, is: f32| f64::from(part.scale) * f64::from(shown) / f64::from(is);
        let place = Affine::translate((-f64::from(part.x), -f64::from(part.y)))
            * Affine::scale_non_uniform(scale(shown.0, is.0), scale(shown.1, is.1))
            * page.initial_transform(true).to_kurbo();
        let mut ctx = RenderContext::new(width, height);
        render_into(page, cache, &settings, &RenderSettings::default(), &mut ctx, place);
        ctx.flush();
        let mut map = Pixmap::new(width, height);
        ctx.render_with(&mut map, &mut Resources::default(), RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() });
        Some((map, missing.load(Ordering::Relaxed)))
    }
}

/// Width and height of a page in points, turned as it is shown.
fn size(page: &Page) -> (f32, f32) {
    sane(page.render_dimensions())
}

fn sane((width, height): (f32, f32)) -> (f32, f32) {
    let (least, most) = PAGE_SIDES;
    let shrink = (most / width.max(height)).min(1.0);
    let side = |v: f32| if v.is_finite() { (v * shrink).clamp(least, most) } else { most };
    (side(width), side(height))
}

/// Text of a document: UTF-16 or UTF-8 with a mark at the start, else one byte for each letter.
fn text(bytes: &[u8]) -> Option<String> {
    let all = match bytes {
        [0xfe, 0xff, rest @ ..] => {
            char::decode_utf16(rest.as_chunks::<2>().0.iter().map(|b| u16::from_be_bytes(*b))).map(|c| c.unwrap_or('\u{fffd}')).collect()
        }
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|b| char::from(*b)).collect::<String>(),
    };
    let all: String = all.chars().filter(|c| !c.is_control()).take(300).collect();
    Some(all.trim().to_owned()).filter(|t| !t.is_empty())
}

/// Fonts that a document names and does not bring along. Those that every reader has to have come
/// with hayro and only know Latin letters: for the others there are the fonts of Ochre. Also says
/// whether the font has the letters that are to be expected; the one for Thai has no Latin ones.
fn font(query: &FontQuery) -> (FontData, bool) {
    static CJK: OnceLock<Option<&'static [u8]>> = OnceLock::new();
    static THAI: OnceLock<Option<&'static [u8]>> = OnceLock::new();
    let read = |kept: &OnceLock<Option<&'static [u8]>>, name: &str| *kept.get_or_init(|| Some(std::fs::read(format!("/sys/fonts/{name}")).ok()?.leak()));
    let f = match query {
        FontQuery::Standard(s) => return (s.get_font_data().0, true),
        FontQuery::Fallback(f) => f,
    };
    let (own, all) = match (is_cjk(f), is_thai_font(f)) {
        (true, _) => (read(&CJK, "NotoSansCJK-Regular.otf"), true),
        (_, true) => (read(&THAI, "NotoSansThai-Regular.ttf"), false),
        _ => return (f.pick_standard_font().get_font_data().0, true),
    };
    match own {
        Some(data) => (Arc::new(data), all),
        None => (f.pick_standard_font().get_font_data().0, false),
    }
}

fn is_cjk(f: &FallbackFontQuery) -> bool {
    use CidFamily::{AdobeCNS1, AdobeGB1, AdobeJapan1, AdobeKorea1};
    f.character_collection.as_ref().is_some_and(|c| matches!(c.family, AdobeGB1 | AdobeCNS1 | AdobeJapan1 | AdobeKorea1))
}

/// Families that are made for Thai.
fn is_thai_font(f: &FallbackFontQuery) -> bool {
    const NAMES: [&str; 8] = ["thai", "sarabun", "angsana", "browallia", "cordia", "dillenia", "eucrosia", "leelawadee"];
    let all = [&f.post_script_name, &f.font_name, &f.font_family];
    all.into_iter().flatten().map(|n| n.to_lowercase()).any(|n| NAMES.iter().any(|t| n.contains(t)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{self, Sample};

    fn whole(d: &Document, page: usize, scale: f32) -> (Pixmap, bool) {
        let size = d.facts().pages[page];
        d.draw(&RenderCache::new(), Part::whole(page, size, scale)).unwrap()
    }

    fn at(map: &Pixmap, x: u16, y: u16) -> [u8; 4] {
        let p = map.sample(x, y);
        [p.r, p.g, p.b, p.a]
    }

    /// How many pixels are not white.
    fn ink(map: &Pixmap) -> usize {
        map.data().iter().filter(|p| (p.r, p.g, p.b) != (255, 255, 255)).count()
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const WHITE: [u8; 4] = [255; 4];

    #[test]
    fn a_page_is_drawn() {
        // A red square of 50 points at the lower left corner.
        let d = Document::parse(Sample::new(&[(200, 100, "1 0 0 rg 0 0 50 50 re f")]).pdf(), "").unwrap();
        assert_eq!(d.facts().pages, [(200.0, 100.0)]);
        let (map, missing) = whole(&d, 0, 2.0);
        assert_eq!((map.width(), map.height(), missing), (400, 200, false));
        assert_eq!([at(&map, 5, 195), at(&map, 95, 105), at(&map, 105, 195), at(&map, 5, 95)], [RED, RED, WHITE, WHITE]);
    }

    #[test]
    fn text_is_drawn_with_the_fonts_that_every_reader_has() {
        let d = Document::parse(Sample::new(&[(200, 100, "BT /F1 24 Tf 20 40 Td (Hello) Tj ET")]).pdf(), "").unwrap();
        let (map, missing) = whole(&d, 0, 1.0);
        assert!(ink(&map) > 100 && !missing);
        assert_eq!(at(&map, 5, 5), WHITE);
    }

    #[test]
    fn a_part_is_the_same_as_in_the_whole() {
        let d = Document::parse(Sample::new(&[(200, 100, "1 0 0 rg 20 20 50 50 re f 0 0 1 rg 100 10 30 80 re f")]).pdf(), "").unwrap();
        let (all, _) = whole(&d, 0, 3.0);
        let part = Part { page: 0, scale: 3.0, x: 150, y: 60, width: 200, height: 120 };
        let (map, _) = d.draw(&RenderCache::new(), part).unwrap();
        for (x, y) in [(0, 0), (59, 100), (61, 100), (149, 60), (151, 60), (199, 119)] {
            assert_eq!(at(&map, x, y), at(&all, x + 150, y + 60), "{x} {y}");
        }
    }

    #[test]
    fn pages_have_their_own_sizes_and_turns() {
        let mut s = Sample::new(&[(200, 100, ""), (300, 400, "1 0 0 rg 0 0 50 50 re f")]);
        s.turn = 90;
        let d = Document::parse(s.pdf(), "").unwrap();
        assert_eq!(d.facts().pages, [(100.0, 200.0), (400.0, 300.0)]);
        // Turned clockwise, the lower left corner is the upper left one.
        let (map, _) = whole(&d, 1, 1.0);
        assert_eq!([at(&map, 5, 5), at(&map, 5, 295), at(&map, 395, 5)], [RED, WHITE, WHITE]);
        assert!(d.draw(&RenderCache::new(), Part::whole(2, (10.0, 10.0), 1.0)).is_none(), "there is no third page");
    }

    #[test]
    fn pictures_have_limits() {
        for size in [(612.0, 792.0), (14400.0, 14400.0), (1.0, 14400.0), (14400.0, 1.0), (1.0, 1.0)] {
            for wanted in [0.01, 1.0, 64.0] {
                let p = Part::whole(0, size, wanted);
                assert!(p.pixels() as f32 <= MOST_PIXELS * 1.01 && p.width.max(p.height) <= 16000 && p.scale <= wanted, "{p:?}");
                assert!(p.width > 0 && p.height > 0);
            }
        }
        assert_eq!(sane((1e9, 1e9)), (14400.0, 14400.0));
        assert_eq!(sane((0.0, 50.0)), (1.0, 50.0));
        assert_eq!(sane((f32::NAN, f32::INFINITY)).0, 14400.0);
        // A page of a size that nobody has is still drawn.
        let d = Document::parse(Sample::new(&[(2_000_000_000, 5, "1 0 0 rg 0 0 2000000000 5 re f")]).pdf(), "").unwrap();
        assert_eq!(at(&whole(&d, 0, 1.0).0, 50, 0), RED);
    }

    #[test]
    fn passwords() {
        let locked = include_bytes!("../tests/locked.pdf").to_vec();
        assert_eq!(Document::parse(locked.clone(), "").err(), Some(Wrong::Password));
        assert_eq!(Document::parse(locked.clone(), "Ochre").err(), Some(Wrong::Password));
        for password in ["ochre", "owner"] {
            let d = Document::parse(locked.clone(), password).unwrap();
            assert!(ink(&whole(&d, 0, 1.0).0) > 100);
            assert!(d.again().is_ok(), "the password is kept");
        }
        // The old way, with RC4.
        let old = include_bytes!("../tests/locked-old.pdf").to_vec();
        assert_eq!(Document::parse(old.clone(), "").err(), Some(Wrong::Password));
        assert!(ink(&whole(&Document::parse(old, "ochre").unwrap(), 0, 1.0).0) > 100);
        // One that only restricts what can be done with it opens by itself.
        assert!(Document::parse(include_bytes!("../tests/limited.pdf").to_vec(), "").is_ok());
    }

    #[test]
    fn what_is_no_document_is_refused_with_a_reason() {
        let says = |data: &[u8]| match Document::parse(data.to_vec(), "") {
            Err(Wrong::Other(e)) => e,
            Err(e) => panic!("{e:?}"),
            Ok(d) => panic!("{} pages", d.facts().pages.len()),
        };
        assert_eq!(says(b""), "The file is empty.");
        assert_eq!(says(b"hello"), "This is not a PDF document.");
        assert_eq!(says(b"\x89PNG\r\n\x1a\n and so on"), "This is not a PDF document.");
        assert_eq!(says(b"%PDF-1.7\n"), "The document is damaged or not complete.");
        assert_eq!(says(&Sample::new(&[]).pdf()), "The document has no pages.");
        assert!(load("no/such/file").is_err());
    }

    /// Opens and draws whatever comes, and has to come back.
    fn try_all(data: Vec<u8>) -> usize {
        let Ok(d) = Document::parse(data, "") else { return 0 };
        let pages = d.facts().pages;
        for (i, size) in pages.iter().enumerate().take(4) {
            _ = d.draw(&RenderCache::new(), Part::whole(i, *size, 0.3));
        }
        pages.len()
    }

    #[test]
    fn a_file_that_was_cut_off_does_no_harm() {
        let all = sample::three_pages();
        let shown = (0..all.len()).step_by(7).filter(|n| try_all(all[..*n].to_vec()) > 0).count();
        assert!(shown > 0, "without its end, a document is put together again");
        assert_eq!(try_all(all), 3);
    }

    #[test]
    fn random_bytes_do_no_harm() {
        let mut random = sample::Random(7);
        for n in 0..300 {
            let mut data: Vec<u8> = (0..random.next() % 3000).map(|_| random.next() as u8).collect();
            try_all(data.clone());
            data.splice(0..0, *b"%PDF-1.7\n");
            try_all(data);
            // A good document with some bytes changed.
            let mut data = sample::three_pages();
            for _ in 0..=n % 20 {
                let at = random.next() as usize % data.len();
                data[at] = random.next() as u8;
            }
            try_all(data);
        }
    }

    #[test]
    fn rings_come_to_an_end() {
        // A form that draws itself, and pages that hold themselves.
        let mut s = Sample::new(&[(100, 100, "/X1 Do")]);
        s.form = "/X1 Do 1 0 0 rg 0 0 9 9 re f".into();
        assert_eq!(try_all(s.pdf()), 1);
        let ring = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj 2 0 obj<</Type/Pages/Kids[2 0 R 2 0 R]/Count 9>>endobj trailer<</Root 1 0 R>>";
        assert_eq!(try_all(ring.to_vec()), 0);
    }

    #[test]
    fn names_in_documents() {
        assert_eq!(text(b"\xfe\xff\x0e\x01\x00a").as_deref(), Some("กa"));
        assert_eq!(text("\u{feff}ก".as_bytes()).as_deref(), Some("ก"));
        assert_eq!(text(b"caf\xe9\n").as_deref(), Some("café"));
        assert_eq!(text(b" \0 "), None);
        let mut s = Sample::new(&[(9, 9, "")]);
        s.title = "Report".into();
        assert_eq!(Document::parse(s.pdf(), "").unwrap().facts().title.as_deref(), Some("Report"));
    }
}
