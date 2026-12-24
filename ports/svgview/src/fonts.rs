//! The fonts of Ochre for the text in drawings. Ochre has no fontconfig: its fonts are a few files.

use std::sync::OnceLock;

use resvg::usvg::{Font, FontData, FontKey, FontResolver};
use skrifa::FontRef;
use skrifa::charmap::Charmap;

struct File {
    name: &'static str,
    /// All letters have one width.
    mono: bool,
    bold: bool,
    data: OnceLock<Option<&'static [u8]>>,
}

const fn file(name: &'static str, mono: bool, bold: bool) -> File {
    File { name, mono, bold, data: OnceLock::new() }
}

static FILES: [File; 6] = [
    file("NotoSans-Regular.ttf", false, false),
    file("NotoSans-Bold.ttf", false, true),
    file("NotoSansMono-Regular.ttf", true, false),
    file("NotoSansThai-Regular.ttf", false, false),
    file("NotoSansThai-Bold.ttf", false, true),
    file("NotoSansCJK-Regular.otf", false, false),
];

impl File {
    /// Read once, when a drawing needs it, and kept: every drawing uses the same ones.
    fn data(&self) -> Option<&'static [u8]> {
        *self.data.get_or_init(|| Some(std::fs::read(format!("/sys/fonts/{}", self.name)).ok()?.leak()))
    }

    fn has(&self, c: char) -> bool {
        self.data().and_then(|d| FontRef::from_index(d, 0).ok()).is_some_and(|f| Charmap::new(&f).map(c).is_some())
    }
}

pub struct Fonts;

/// Weights from here on are bold.
const BOLD: u16 = 600;

/// Names of families that stand for a font with letters of one width.
fn is_mono(family: &str) -> bool {
    let f = family.to_lowercase();
    ["mono", "courier", "consolas", "menlo", "code"].iter().any(|w| f.contains(w))
}

impl FontResolver for Fonts {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        // The name of a family that nobody has counts as well: "Fira Code, monospace".
        let mono = font.families().first().is_some_and(|f| is_mono(&f.to_string()));
        let bold = !mono && font.weight() >= BOLD;
        let place = FILES.iter().position(|f| (f.mono, f.bold) == (mono, bold))?;
        FILES[place].data().map(|_| FontKey(place as u64))
    }

    fn select_fallback(&self, c: char, font: &Font, used: &[FontKey]) -> Option<FontKey> {
        let bold = font.weight() >= BOLD;
        let free = |i: &usize| !used.contains(&FontKey(*i as u64)) && FILES[*i].has(c);
        // The large one for Chinese, Japanese and Korean is only read when the others do not help.
        let same = (0..FILES.len()).filter(|i| FILES[*i].bold == bold).find(free);
        same.or_else(|| (0..FILES.len()).find(free)).map(|i| FontKey(i as u64))
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        Some(FontData::new(FILES.get(usize::try_from(key.0).ok()?)?.data()?, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_for_code_are_known() {
        assert!(is_mono("Fira Code") && is_mono("monospace") && is_mono("Courier New"));
        assert!(!is_mono("Noto Sans") && !is_mono("serif"));
    }
}
