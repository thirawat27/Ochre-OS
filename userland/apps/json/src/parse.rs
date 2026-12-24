//! Reads JSON (RFC 8259) and keeps where everything stands in the text. Values are not copied out of
//! it, so numbers stay as they are written, and a large file takes little more than its text.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use notepad::buffer::Wanted;

/// How deep values may lie in each other. Nobody writes more, but a damaged file may.
pub const MOST_DEPTH: usize = 500;
/// How many values a text may have.
const MOST_VALUES: usize = 2_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Object,
    Array,
    Text,
    Number,
    True,
    False,
    Null,
}

impl Kind {
    pub fn holds_others(self) -> bool {
        matches!(self, Self::Object | Self::Array)
    }
}

/// A value. All that lies in it comes right after it.
#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub kind: Kind,
    /// Where it begins and ends in the text.
    from: u32,
    to: u32,
    /// The same for its name with the quotes, if it lies in an object.
    name: (u32, u32),
    pub parent: u32,
    /// The first one that does not lie in it any more.
    end: u32,
    /// How many lie directly in it.
    pub count: u32,
    /// Its place in the parent.
    index: u32,
}

impl Node {
    /// Whether it lies in an array, or in nothing at all, and so has no name.
    pub fn is_item(&self) -> bool {
        self.name.1 == 0
    }
}

/// Why a text is no JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub at: usize,
    /// In English, for `tr`.
    pub what: &'static str,
    /// What was opened and not closed.
    pub open: Option<usize>,
}

/// A text with its values. The first one holds all others.
#[derive(Debug)]
pub struct Doc {
    text: String,
    nodes: Vec<Node>,
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        let is = self.peek() == Some(c);
        self.at += usize::from(is);
        is
    }

    fn string(&mut self) -> Result<(), Fault> {
        let from = self.at;
        self.at += 1;
        loop {
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(());
                }
                Some(b'\\') => {
                    let good = match self.text.get(self.at + 1) {
                        Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => 2,
                        Some(b'u') if self.text.get(self.at + 2..self.at + 6).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) => 6,
                        _ => return fault(self.at, "This escape is not known. Write \\\\ for a backslash."),
                    };
                    self.at += good;
                }
                // Most likely the quote is missing, and that is easier to find at its start.
                None | Some(b'\n' | b'\r') => return fault(from, "The closing quote of this text is missing."),
                Some(..0x20) => return fault(self.at, "Tabs and other control characters are written as \\t or \\u0009."),
                Some(_) => self.at += 1,
            }
        }
    }

    fn digits(&mut self) -> bool {
        let from = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        self.at > from
    }

    fn number(&mut self) -> Result<(), Fault> {
        let from = self.at;
        self.eat(b'-');
        let first = self.at;
        if !self.digits() {
            return fault(from, "A digit is missing in this number.");
        }
        if self.text[first] == b'0' && self.at > first + 1 {
            return fault(from, "A number does not begin with 0.");
        }
        if self.eat(b'.') && !self.digits() {
            return fault(from, "A digit is missing in this number.");
        }
        if self.eat(b'e') || self.eat(b'E') {
            _ = self.eat(b'+') || self.eat(b'-');
            if !self.digits() {
                return fault(from, "A digit is missing in this number.");
            }
        }
        Ok(())
    }

    /// A word without quotes, which is one of three.
    fn word(&mut self) -> Result<Kind, Fault> {
        let len = self.text[self.at..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
        let kind = match &self.text[self.at..self.at + len] {
            b"true" => Kind::True,
            b"false" => Kind::False,
            b"null" => Kind::Null,
            _ => return fault(self.at, "This word is not known. Texts stand in double quotes."),
        };
        self.at += len;
        Ok(kind)
    }

    /// What is wrong where something else should stand.
    fn stray(&self, missing: &'static str) -> &'static str {
        match self.peek() {
            Some(b'/' | b'#') => "JSON has no comments.",
            Some(b'\'') => "Texts stand in double quotes, not in single ones.",
            _ => missing,
        }
    }
}

fn fault<T>(at: usize, what: &'static str) -> Result<T, Fault> {
    Err(Fault { at, what, open: None })
}

impl Doc {
    /// Reads a text, or tells the first place that is wrong.
    pub fn read(text: String) -> Result<Self, Fault> {
        let mut r = Reader { text: text.as_bytes(), at: 0 };
        let mut nodes: Vec<Node> = Vec::new();
        // The values that are open.
        let mut open: Vec<usize> = Vec::new();
        if text.len() > u32::MAX as usize / 2 {
            return fault(0, "There are too many values to show them.");
        }
        loop {
            // A value, or in an empty one its end.
            r.space();
            let parent = open.last().copied();
            let mut name = (0, 0);
            if let Some(p) = parent {
                let object = nodes[p].kind == Kind::Object;
                let first = nodes[p].count == 0;
                if first && r.eat(if object { b'}' } else { b']' }) {
                    if close(&mut r, &mut nodes, &mut open)? {
                        break;
                    }
                    continue;
                }
                if r.peek().is_none() {
                    return Err(unclosed(&nodes, p, r.at));
                }
                if !first && matches!(r.peek(), Some(b'}' | b']')) {
                    let comma = text[..r.at].rfind(',').unwrap_or(r.at);
                    return fault(comma, "There is a comma too many.");
                }
                if object {
                    if r.peek() != Some(b'"') {
                        return fault(r.at, r.stray("A name in double quotes is missing here."));
                    }
                    let from = r.at;
                    r.string()?;
                    name = (from as u32, r.at as u32);
                    r.space();
                    if !r.eat(b':') {
                        return fault(r.at, "A colon is missing after the name.");
                    }
                    r.space();
                }
            }
            let from = r.at;
            let kind = match r.peek() {
                Some(b'{') => Kind::Object,
                Some(b'[') => Kind::Array,
                Some(b'"') => r.string().map(|()| Kind::Text)?,
                Some(b'-' | b'0'..=b'9') => r.number().map(|()| Kind::Number)?,
                Some(c) if c.is_ascii_alphabetic() => r.word()?,
                None if parent.is_some() => return Err(unclosed(&nodes, parent.unwrap_or(0), r.at)),
                _ => return fault(from, r.stray("A value is missing here.")),
            };
            if nodes.len() == MOST_VALUES {
                return fault(from, "There are too many values to show them.");
            }
            let index = parent.map_or(0, |p| {
                nodes[p].count += 1;
                nodes[p].count - 1
            });
            let i = nodes.len();
            nodes.push(Node { kind, from: from as u32, to: r.at as u32, name, parent: parent.unwrap_or(0) as u32, end: i as u32 + 1, count: 0, index });
            if kind.holds_others() {
                if open.len() == MOST_DEPTH {
                    return fault(from, "Too many values lie in each other here.");
                }
                r.at += 1;
                open.push(i);
            } else if after(&mut r, &mut nodes, &mut open)? {
                break;
            }
        }
        r.space();
        if r.at < text.len() {
            return fault(r.at, r.stray("There is something after the end."));
        }
        Ok(Self { text, nodes })
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn node(&self, i: usize) -> &Node {
        &self.nodes[i]
    }

    /// Where a value stands in the text.
    pub fn place(&self, i: usize) -> Range<usize> {
        self.nodes[i].from as usize..self.nodes[i].to as usize
    }

    /// A value as it is written.
    pub fn raw(&self, i: usize) -> &str {
        &self.text[self.place(i)]
    }

    /// The name of a value with its quotes, as it is written.
    pub fn raw_name(&self, i: usize) -> Option<&str> {
        let (from, to) = self.nodes[i].name;
        (!self.nodes[i].is_item()).then(|| &self.text[from as usize..to as usize])
    }

    pub fn name(&self, i: usize) -> Option<Cow<'_, str>> {
        self.raw_name(i).map(plain)
    }

    /// What a value says: of a text what is meant by it, else as it is written.
    pub fn value(&self, i: usize) -> Cow<'_, str> {
        let raw = self.raw(i);
        if self.nodes[i].kind == Kind::Text { plain(raw) } else { raw.into() }
    }

    /// The values that lie directly in another one.
    pub fn inside(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.nodes[i].end as usize;
        let mut next = i + 1;
        std::iter::from_fn(move || {
            let now = next;
            (now < end).then(|| {
                next = self.nodes[now].end as usize;
                now
            })
        })
    }

    /// The value after all that lie in this one.
    pub fn end(&self, i: usize) -> usize {
        self.nodes[i].end as usize
    }

    /// The values that this one lies in, from the first one on, and itself.
    pub fn way(&self, i: usize) -> Vec<usize> {
        let mut way = vec![i];
        let mut at = i;
        while at > 0 {
            at = self.nodes[at].parent as usize;
            way.push(at);
        }
        way.reverse();
        way
    }

    /// The step to a value from the one that it lies in, as in JSONPath: `.name`, `["a name"]`, `[3]`.
    pub fn step(&self, i: usize) -> String {
        if i == 0 {
            return "$".into();
        }
        let Some(raw) = self.raw_name(i) else { return format!("[{}]", self.nodes[i].index) };
        let name = &raw[1..raw.len() - 1];
        let simple = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if simple { format!(".{name}") } else { format!("[{raw}]") }
    }

    /// The way to a value as JSONPath.
    pub fn path(&self, i: usize) -> String {
        self.way(i).into_iter().map(|i| self.step(i)).collect()
    }

    /// The value that stands at a place in the text, or the closest one that holds it.
    pub fn at(&self, place: usize) -> usize {
        let begins = |n: &Node| if n.is_item() { n.from } else { n.name.0 } as usize;
        let mut i = self.nodes.partition_point(|n| begins(n) <= place).saturating_sub(1);
        while i > 0 && self.nodes[i].to as usize <= place {
            i = self.nodes[i].parent as usize;
        }
        i
    }

    /// The values whose name or own text has these words.
    pub fn find(&self, words: &Wanted, most: usize) -> Vec<usize> {
        let has = |t: Cow<str>| words.find(&t, 0).is_some();
        let fits = |i: &usize| self.name(*i).is_some_and(has) || !self.nodes[*i].kind.holds_others() && has(self.value(*i));
        (0..self.nodes.len()).filter(fits).take(most).collect()
    }

    /// For values of an older text the ones at the same places in this one.
    pub fn follow(&self, old: &Self, of: &[usize]) -> HashMap<usize, usize> {
        // Names of a value that was asked for, once for each.
        let mut names: HashMap<usize, HashMap<Arc<str>, usize>> = HashMap::new();
        let mut known = HashMap::from([(0, 0)]);
        for i in of {
            for i in old.way(*i) {
                if known.contains_key(&i) {
                    continue;
                }
                let Some(parent) = known.get(&(old.nodes[i].parent as usize)).copied() else { break };
                let new = match old.name(i) {
                    _ if (self.nodes[parent].kind == Kind::Object) == old.nodes[i].is_item() => None,
                    Some(name) => {
                        let all = names.entry(parent).or_insert_with(|| self.inside(parent).filter_map(|c| Some((self.name(c)?.into(), c))).collect());
                        all.get(&*name).copied()
                    }
                    None => self.inside(parent).nth(old.nodes[i].index as usize),
                };
                match new {
                    Some(new) => known.insert(i, new),
                    None => break,
                };
            }
        }
        known
    }
}

fn unclosed(nodes: &[Node], open: usize, at: usize) -> Fault {
    let what = if nodes[open].kind == Kind::Object { "The text ends before the closing }." } else { "The text ends before the closing ]." };
    Fault { at, what, open: Some(nodes[open].from as usize) }
}

/// Ends the innermost value that is open. Returns whether it was the last one.
fn close(r: &mut Reader, nodes: &mut [Node], open: &mut Vec<usize>) -> Result<bool, Fault> {
    if let Some(i) = open.pop() {
        (nodes[i].to, nodes[i].end) = (r.at as u32, nodes.len() as u32);
    }
    after(r, nodes, open)
}

/// Goes on behind a value, to the next one or out of all that end here. Returns whether that was
/// all.
fn after(r: &mut Reader, nodes: &mut [Node], open: &mut Vec<usize>) -> Result<bool, Fault> {
    while let Some(i) = open.last().copied() {
        r.space();
        if r.eat(b',') {
            return Ok(false);
        }
        let object = nodes[i].kind == Kind::Object;
        if !r.eat(if object { b'}' } else { b']' }) {
            if r.peek().is_none() {
                return Err(unclosed(nodes, i, r.at));
            }
            return fault(r.at, r.stray(if object { "A comma or } is missing here." } else { "A comma or ] is missing here." }));
        }
        open.pop();
        (nodes[i].to, nodes[i].end) = (r.at as u32, nodes.len() as u32);
    }
    Ok(true)
}

/// What a text in quotes means. It has been read before, so its escapes are right.
fn plain(raw: &str) -> Cow<'_, str> {
    let inner = &raw[1..raw.len() - 1];
    if !inner.contains('\\') {
        return inner.into();
    }
    let mut out = String::with_capacity(inner.len());
    let mut rest = inner;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let (c, mut used) = (rest.as_bytes()[i + 1], i + 2);
        out.push(match c {
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let unit = |at: usize| u32::from_str_radix(rest.get(at..at + 4)?, 16).ok();
                let high = unit(used).unwrap_or(0);
                used += 4;
                // Letters outside of the first 65536 come in two halves.
                let low = Some(used).filter(|_| (0xd800..0xdc00).contains(&high) && rest[used..].starts_with("\\u")).and_then(|u| unit(u + 2));
                match low.filter(|l| (0xdc00..0xe000).contains(l)) {
                    Some(low) => {
                        used += 6;
                        char::from_u32(0x10000 + ((high - 0xd800) << 10) + low - 0xdc00)
                    }
                    None => char::from_u32(high),
                }
                .unwrap_or(char::REPLACEMENT_CHARACTER)
            }
            c => c.into(),
        });
        rest = &rest[used..];
    }
    out.push_str(rest);
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &str) -> Doc {
        Doc::read(t.into()).unwrap_or_else(|f| panic!("{t}: {f:?}"))
    }

    #[test]
    fn values_and_ways_to_them() {
        let d = read(r#" {"a": [1, {"b c": null}], "x_1": "é\u00e9\ud83d\ude00\n", "": -1.50e+3} "#);
        assert_eq!(d.len(), 7);
        let paths: Vec<String> = (0..d.len()).map(|i| d.path(i)).collect();
        assert_eq!(paths, ["$", "$.a", "$.a[0]", "$.a[1]", "$.a[1][\"b c\"]", "$.x_1", "$[\"\"]"]);
        assert_eq!((d.value(5), d.value(6)), ("éé😀\n".into(), "-1.50e+3".into()));
        assert_eq!(d.inside(0).collect::<Vec<_>>(), [1, 5, 6]);
        assert_eq!((d.raw(3), d.node(1).count, d.end(1)), (r#"{"b c": null}"#, 2, 5));
    }

    #[test]
    fn all_kinds_may_stand_alone() {
        for (t, kind) in [
            ("0", Kind::Number),
            ("true", Kind::True),
            ("false", Kind::False),
            ("null", Kind::Null),
            ("\"\"", Kind::Text),
            ("[]", Kind::Array),
            ("{}", Kind::Object),
        ] {
            assert_eq!(read(t).node(0).kind, kind, "{t}");
        }
    }

    #[test]
    fn mistakes_are_told_where_they_are() {
        for (t, at, what) in [
            ("", 0, "A value"),
            ("[1, 2", 5, "ends before the closing ]"),
            ("{\"a\": ", 6, "ends before the closing }"),
            ("{\"a\"", 4, "A colon"),
            ("[1,]", 2, "comma too many"),
            ("{\"a\":1 , }", 7, "comma too many"),
            ("[1 2]", 3, "A comma or ]"),
            ("{\"a\":1 \"b\":2}", 7, "A comma or }"),
            ("[1}", 2, "A comma or ]"),
            ("{a:1}", 1, "A name in double"),
            ("{'a':1}", 1, "single"),
            ("{,}", 1, "A name in double"),
            ("[,]", 1, "A value"),
            ("[01]", 1, "begin with 0"),
            ("[-]", 1, "digit"),
            ("[1.]", 1, "digit"),
            ("[1e]", 1, "digit"),
            ("[.5]", 1, "A value"),
            ("[True]", 1, "word"),
            ("[NaN]", 1, "word"),
            ("[nullx]", 1, "word"),
            ("[\"a]", 1, "quote"),
            ("[\"a\nb\"]", 1, "quote"),
            ("[\"a\tb\"]", 3, "control"),
            ("[\"\\x\"]", 2, "escape"),
            ("[\"\\u12g4\"]", 2, "escape"),
            ("[1] 2", 4, "after the end"),
            ("[1] // x", 4, "comments"),
            ("// x\n[1]", 0, "comments"),
            ("]", 0, "A value"),
        ] {
            let f = Doc::read(t.into()).expect_err(t);
            assert!(f.at == at && f.what.contains(what), "{t}: {f:?}");
        }
        assert_eq!(Doc::read("[1, {\"a\": 2".into()).unwrap_err().open, Some(4));
    }

    #[test]
    fn deep_texts_do_no_harm() {
        let deep = |n: usize| "[".repeat(n) + &"]".repeat(n);
        assert!(Doc::read(deep(MOST_DEPTH)).is_ok());
        assert_eq!(Doc::read(deep(1_000_000)).unwrap_err().at, MOST_DEPTH);
    }

    #[test]
    fn halves_of_letters_become_a_sign() {
        assert_eq!(read(r#""\ud83dx""#).value(0), "\u{fffd}x");
        assert_eq!(read(r#""\ud83d\u0041""#).value(0), "\u{fffd}A");
        assert_eq!(read(r#""\ud83d\\""#).value(0), "\u{fffd}\\");
    }

    #[test]
    fn a_place_belongs_to_the_closest_value() {
        let d = read(r#"{"a": [10, 20], "b": 3}"#);
        assert_eq!([0, 1, 6, 7, 12, 14, 16, 22].map(|p| d.at(p)), [0, 1, 1, 2, 3, 0, 4, 0]);
    }

    #[test]
    fn words_are_found_in_names_and_values() {
        let d = read(r#"{"Name": "x", "b": ["my name", 12], "c": "ไทย"}"#);
        let find = |words, most| d.find(&Wanted::new(words, false, false), most);
        assert_eq!(find("NAME", 9), [1, 3]);
        assert_eq!((find("12", 9), find("ไท", 9), find("", 9), find("name", 1)), (vec![4], vec![5], vec![], vec![1]));
    }

    #[test]
    fn places_are_kept_when_the_text_changes() {
        let old = read(r#"{"a": [1, {"b": 2}], "c": {"d": []}}"#);
        let new = read(r#"{"z": 0, "c": {"d": [5]}, "a": [{}, {"b": 2}]}"#);
        let to = new.follow(&old, &[3, 4, 6]);
        assert_eq!(new.path(to[&3]), "$.a[1]");
        assert_eq!(new.path(to[&4]), "$.a[1].b");
        assert_eq!(new.path(to[&6]), "$.c.d");
        let gone = read("[7]").follow(&old, &[4]);
        assert_eq!(gone.len(), 1);
    }
}
