//! A document cut into parts that are shown on their own, so that only the visible ones are laid
//! out, however long it is.

use std::ops::Range;

use notepad::words;

use crate::outline::{heading, is_fence, plain};

/// Lines of text or code in one part. Longer ones are cut, to stay quick.
const MOST_LINES: usize = 200;
/// Signs that take no room, which [`words::spaced`] adds.
const GAP: char = '\u{200b}';

/// A part that is shown on its own.
pub struct Part {
    /// Markdown, ready to be shown.
    pub text: String,
    /// What one can find in it, in small letters.
    search: String,
}

pub struct Heading {
    pub level: u8,
    pub text: String,
    /// The name that links use.
    slug: String,
    pub part: usize,
}

#[derive(Default)]
pub struct Document {
    pub parts: Vec<Part>,
    pub headings: Vec<Heading>,
}

/// The name of a heading in links: small letters, and lines for spaces.
fn slug(text: &str) -> String {
    let kept = text.trim().chars().filter(|c| c.is_alphanumeric() || words::is_mark(*c) || " -_".contains(*c));
    kept.flat_map(char::to_lowercase).map(|c| if c == ' ' { '-' } else { c }).collect()
}

impl Document {
    pub fn new(source: &str) -> Self {
        let mut doc = Self::default();
        let mut lines: Vec<&str> = Vec::new();
        // The line that code began with, while it goes on.
        let mut code: Option<&str> = None;
        for line in source.lines() {
            if let Some(start) = code {
                lines.push(line);
                let end = is_fence(line) && line.trim().chars().all(|c| c == start.trim_start().chars().next().unwrap_or('`'));
                if end || lines.len() > MOST_LINES {
                    if !end {
                        lines.push(&start.trim_start()[..3]);
                    }
                    doc.add(&mut lines, true);
                    if !end {
                        lines.push(start);
                    }
                }
                code = code.filter(|_| !end);
            } else if is_fence(line) {
                doc.add(&mut lines, false);
                lines.push(line);
                code = Some(line);
            } else if let Some((level, text)) = heading(line) {
                doc.add(&mut lines, false);
                let text = plain(text);
                doc.headings.push(Heading { level, slug: slug(&text), text, part: doc.parts.len() });
                lines.push(line);
                doc.add(&mut lines, false);
            } else if line.trim().is_empty() || lines.len() >= MOST_LINES {
                doc.add(&mut lines, false);
                lines.push(line);
            } else {
                lines.push(line);
            }
        }
        doc.add(&mut lines, code.is_some());
        doc
    }

    fn add(&mut self, lines: &mut Vec<&str>, code: bool) {
        let text = std::mem::take(lines).join("\n");
        if text.trim().is_empty() {
            return;
        }
        let search = if code { text.to_lowercase() } else { plain(&text).to_lowercase() };
        let text = if code { text } else { words::spaced(&text).into_owned() };
        self.parts.push(Part { text, search });
    }

    /// The parts in which some words are.
    pub fn find(&self, words: &str) -> Vec<usize> {
        let words = words.trim().to_lowercase();
        if words.is_empty() {
            return Vec::new();
        }
        self.parts.iter().enumerate().filter(|(_, p)| p.search.contains(&words)).map(|(i, _)| i).collect()
    }

    /// The part that a link such as `#the-end` goes to.
    pub fn place_of(&self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        self.headings.iter().find(|h| h.slug == name).map(|h| h.part)
    }

    /// The last heading at or above a part.
    pub fn heading_at(&self, part: usize) -> Option<usize> {
        self.headings.partition_point(|h| h.part <= part).checked_sub(1)
    }
}

/// Where a link goes.
#[derive(Debug, PartialEq)]
pub enum Target {
    /// A heading of this document.
    Here(String),
    /// Another Markdown file, and a heading in it.
    Markdown(String, String),
    File(String),
    Web(String),
    Nowhere,
}

/// Finds out where a link in the file at `path` goes.
pub fn target(path: &str, address: &str) -> Target {
    let address: String = address.chars().filter(|c| *c != GAP).collect();
    if ["http://", "https://"].iter().any(|s| address.starts_with(s)) {
        return Target::Web(address);
    }
    let (file, name) = address.split_once('#').unwrap_or((&address, ""));
    let (Some(file), Some(name)) = (decoded(file), decoded(name)) else { return Target::Nowhere };
    if file.is_empty() {
        return if name.is_empty() { Target::Nowhere } else { Target::Here(name) };
    }
    // Something like `mailto:`.
    if file.split('/').next().is_some_and(|f| f.contains(':')) {
        return Target::Nowhere;
    }
    let mut whole: Vec<&str> = if file.starts_with('/') { Vec::new() } else { path.rsplit_once('/').map_or("", |p| p.0).split('/').collect() };
    for step in file.split('/') {
        match step {
            "" | "." => {}
            ".." => _ = whole.pop(),
            step => whole.push(step),
        }
    }
    let whole = format!("/{}", whole.join("/").trim_start_matches('/'));
    let ending = whole.rsplit_once('.').map(|e| e.1.to_ascii_lowercase());
    if matches!(ending.as_deref(), Some("md" | "markdown")) { Target::Markdown(whole, name) } else { Target::File(whole) }
}

/// Text with `%20` and the like replaced, unless that is broken.
fn decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let digits: Range<usize> = i + 1..i + 3;
            out.push(u8::from_str_radix(text.get(digits)?, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().filter(|t| !t.contains('\0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "Intro\ngoes on\n\n# The End!\nafter\n\n```\ncode\n\n# no\n```\n## ภาษาไทย กับ Rust\n- a\n- b\n\n  more\n";

    #[test]
    fn code_stays_in_one_piece() {
        let doc = Document::new(TEXT);
        let texts: Vec<String> = doc.parts.iter().map(|p| p.text.trim_matches('\n').replace(GAP, "")).collect();
        assert_eq!(texts, ["Intro\ngoes on", "# The End!", "after", "```\ncode\n\n# no\n```", "## ภาษาไทย กับ Rust", "- a\n- b", "  more"]);
        let headings: Vec<_> = doc.headings.iter().map(|h| (h.level, h.text.as_str(), h.part)).collect();
        assert_eq!(headings, [(1, "The End!", 1), (2, "ภาษาไทย กับ Rust", 4)]);
        assert_eq!((doc.heading_at(0), doc.heading_at(3), doc.heading_at(6)), (None, Some(0), Some(1)));
    }

    #[test]
    fn links_find_headings() {
        let doc = Document::new(TEXT);
        assert_eq!((doc.place_of("the-end"), doc.place_of("ภาษาไทย-กับ-rust"), doc.place_of("no")), (Some(1), Some(4), None));
    }

    #[test]
    fn finds_words_in_any_case() {
        let doc = Document::new(TEXT);
        assert_eq!((doc.find("GOES ON"), doc.find("ไทย"), doc.find(" "), doc.find("absent")), (vec![0], vec![4], vec![], vec![]));
    }

    #[test]
    fn long_code_is_cut_into_pieces_that_are_code() {
        let doc = Document::new(&format!("```rs\n{}```\nend", "x\n".repeat(1000)));
        let (last, code) = doc.parts.split_last().unwrap();
        assert_eq!(last.text, "end");
        assert!(code.len() > 3 && code.iter().all(|p| p.text.starts_with("```rs") && p.text.ends_with("```")));
        assert_eq!(code.iter().map(|p| p.text.matches('x').count()).sum::<usize>(), 1000);
    }

    #[test]
    fn links_go_to_files_beside_the_document() {
        let to = |a| target("/home/docs/a.md", a);
        assert_eq!(to("b%20c.md#Top"), Target::Markdown("/home/docs/b c.md".into(), "Top".into()));
        assert_eq!(to("../pic/x.png"), Target::File("/home/pic/x.png".into()));
        assert_eq!(to("/sys/help/en.txt"), Target::File("/sys/help/en.txt".into()));
        assert_eq!(to("../../../../etc"), Target::File("/etc".into()));
        assert_eq!(to("#the-end"), Target::Here("the-end".into()));
        assert_eq!(to("https://a.example/x#y"), Target::Web("https://a.example/x#y".into()));
        for none in ["mailto:a@b.example", "%zz", "%", "#", "", "x%00.md", "javascript:x"] {
            assert_eq!(to(none), Target::Nowhere, "{none}");
        }
    }
}
