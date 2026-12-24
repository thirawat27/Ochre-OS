//! Regular expressions: patterns compiled to instructions for a backtracking
//! matcher with an explicit stack (no recursion on the input) and a step
//! limit (a pattern that would backtrack for ages fails instead).
//!
//! Text is matched by UTF-16 units, or by code points with the `u` flag.
//! Everything of ES2023 is supported but the `v` flag; `\p{...}` knows the
//! general categories L, M, N, P, S, Z and their usual parts, Alphabetic,
//! White_Space, the emoji properties and the scripts in `script`.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::unidata;
use crate::value::{Flat, JsStr};

/// Most steps one search may take.
pub const STEP_LIMIT: usize = 8_000_000;
/// Largest repetition count expanded by `{n,m}`.
const MAX_REPEAT: u32 = 1000;
/// Most instructions in a compiled pattern.
const MAX_PROGRAM: usize = 100_000;
const UNSET: usize = usize::MAX;

/// Group spans of a match, in UTF-16 units.
pub type Groups = Vec<Option<(usize, usize)>>;

#[derive(Debug, Clone)]
enum Item {
    Range(u32, u32),
    Digit(bool),
    Word(bool),
    Space(bool),
    Prop(Prop, bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Prop {
    Any,
    Ascii,
    Alphabetic,
    Letter,
    Upper,
    Lower,
    OtherLetter,
    Mark,
    Number,
    Digit,
    Punct,
    Symbol,
    Separator,
    Control,
    White,
    Emoji,
    Pictographic,
    Script(&'static [(u32, u32)]),
}

#[derive(Debug)]
enum Node {
    Char(u32),
    Any,
    Class(Vec<Item>, bool),
    Start,
    End,
    WordB(bool),
    Group(Box<Node>, Option<usize>),
    Alt(Vec<Node>),
    Concat(Vec<Node>),
    /// Body, least, most, greedy, the groups inside (first, count).
    Repeat(Box<Node>, u32, Option<u32>, bool, (usize, usize)),
    BackRef(usize),
    NamedRef(String),
    Look(Box<Node>, bool, bool),
}

#[derive(Debug)]
enum Inst {
    Char(u32),
    Any,
    Class(usize),
    Start,
    End,
    WordB(bool),
    /// Try the first way, then the second.
    Split(usize, usize),
    Jmp(usize),
    /// As many as possible of the single-character instruction that follows.
    Run(usize, usize),
    Save(usize),
    /// Forget the groups first..end of an earlier round.
    Reset(usize, usize),
    BackRef(usize),
    /// Lookaround: its program up to `.0`, ahead or behind, negated.
    Look(usize, bool, bool),
    /// Remember the position in a register / fail unless it moved since.
    Mark(usize),
    Progress(usize),
    Match,
}

#[derive(Debug)]
struct Class {
    items: Vec<Item>,
    neg: bool,
    /// The answers for ASCII.
    ascii: u128,
}

#[derive(Debug)]
pub struct Regex {
    prog: Vec<Inst>,
    classes: Vec<Class>,
    pub groups: usize,
    pub names: Vec<(String, usize)>,
    regs: usize,
    pub global: bool,
    pub ignore_case: bool,
    pub sticky: bool,
    pub unicode: bool,
    pub indices: bool,
    multiline: bool,
    dot_all: bool,
    /// Every match starts with this unit.
    first: Option<u16>,
    pub source: JsStr,
    pub flags: JsStr,
}

// ---- character properties -----------------------------------------------------------

fn within(t: &[(u32, u32)], c: u32) -> bool {
    let i = t.partition_point(|r| r.1 < c);
    t.get(i).is_some_and(|r| r.0 <= c)
}

fn is_word(c: u32) -> bool {
    c < 128 && (c as u8).is_ascii_alphanumeric() || c == 95
}

fn is_space(c: u32) -> bool {
    char::from_u32(c).is_some_and(|c| c.is_whitespace() && c != '\u{85}') || c == 0xfeff
}

/// Emoji shown as pictures (close to Extended_Pictographic).
const PICTURES: &[(u32, u32)] = &[
    (0xa9, 0xa9),
    (0xae, 0xae),
    (0x203c, 0x203c),
    (0x2049, 0x2049),
    (0x2122, 0x2122),
    (0x2139, 0x2139),
    (0x2194, 0x21aa),
    (0x231a, 0x231b),
    (0x2328, 0x2328),
    (0x23cf, 0x23cf),
    (0x23e9, 0x23fa),
    (0x24c2, 0x24c2),
    (0x25aa, 0x25ab),
    (0x25b6, 0x25b6),
    (0x25c0, 0x25c0),
    (0x25fb, 0x25fe),
    (0x2600, 0x27bf),
    (0x2934, 0x2935),
    (0x2b05, 0x2b07),
    (0x2b1b, 0x2b1c),
    (0x2b50, 0x2b50),
    (0x2b55, 0x2b55),
    (0x3030, 0x3030),
    (0x303d, 0x303d),
    (0x3297, 0x3297),
    (0x3299, 0x3299),
    (0x1f000, 0x1f1e5),
    (0x1f200, 0x1f3fa),
    (0x1f400, 0x1fbef),
];

fn script(name: &str) -> Option<&'static [(u32, u32)]> {
    Some(match name {
        "Thai" => &[(0xe01, 0xe3a), (0xe40, 0xe5b)],
        "Lao" | "Laoo" => &[(0xe81, 0xedf)],
        "Latin" | "Latn" => &[
            (0x41, 0x5a),
            (0x61, 0x7a),
            (0xaa, 0xaa),
            (0xba, 0xba),
            (0xc0, 0xd6),
            (0xd8, 0xf6),
            (0xf8, 0x2b8),
            (0x1e00, 0x1eff),
            (0x2c60, 0x2c7f),
            (0xa722, 0xa787),
            (0xff21, 0xff3a),
            (0xff41, 0xff5a),
        ],
        "Greek" | "Grek" => &[(0x370, 0x373), (0x375, 0x37d), (0x37f, 0x3e1), (0x3f0, 0x3ff), (0x1f00, 0x1ffe)],
        "Cyrillic" | "Cyrl" => &[(0x400, 0x52f), (0x1c80, 0x1c88), (0x2de0, 0x2dff), (0xa640, 0xa69f)],
        "Hebrew" | "Hebr" => &[(0x591, 0x5f4), (0xfb1d, 0xfb4f)],
        "Arabic" | "Arab" => {
            &[(0x600, 0x604), (0x606, 0x60b), (0x60d, 0x61a), (0x61c, 0x61e), (0x620, 0x6ff), (0x750, 0x77f), (0xfb50, 0xfdff), (0xfe70, 0xfefc)]
        }
        "Devanagari" | "Deva" => &[(0x900, 0x950), (0x955, 0x963), (0x966, 0x97f)],
        "Han" | "Hani" => &[(0x2e80, 0x2fd5), (0x3005, 0x3007), (0x3021, 0x3029), (0x3038, 0x303b), (0x3400, 0x9fff), (0xf900, 0xfad9), (0x20000, 0x323af)],
        "Hiragana" | "Hira" => &[(0x3041, 0x3096), (0x309d, 0x309f)],
        "Katakana" | "Kana" => &[(0x30a1, 0x30fa), (0x30fd, 0x30ff), (0x31f0, 0x31ff), (0xff66, 0xff9d)],
        "Hangul" | "Hang" => &[(0x1100, 0x11ff), (0x3131, 0x318e), (0xac00, 0xd7a3)],
        "Khmer" | "Khmr" => &[(0x1780, 0x17f9), (0x19e0, 0x19ff)],
        "Myanmar" | "Mymr" => &[(0x1000, 0x109f)],
        _ => return None,
    })
}

impl Prop {
    fn named(s: &str) -> Option<Prop> {
        if let Some((k, v)) = s.split_once('=') {
            return match k {
                "Script" | "sc" | "Script_Extensions" | "scx" => script(v).map(Prop::Script),
                "General_Category" | "gc" => Prop::named(v),
                _ => None,
            };
        }
        Some(match s {
            "Any" => Prop::Any,
            "ASCII" => Prop::Ascii,
            "Alphabetic" | "Alpha" => Prop::Alphabetic,
            "L" | "Letter" => Prop::Letter,
            "Lu" | "Uppercase_Letter" | "Uppercase" | "Upper" => Prop::Upper,
            "Ll" | "Lowercase_Letter" | "Lowercase" | "Lower" => Prop::Lower,
            "Lo" | "Other_Letter" => Prop::OtherLetter,
            "M" | "Mark" | "Combining_Mark" | "Mn" | "Nonspacing_Mark" => Prop::Mark,
            "N" | "Number" => Prop::Number,
            "Nd" | "Decimal_Number" | "digit" => Prop::Digit,
            "P" | "Punctuation" | "punct" => Prop::Punct,
            "S" | "Symbol" => Prop::Symbol,
            "Z" | "Separator" | "Zs" | "Space_Separator" => Prop::Separator,
            "Cc" | "Control" | "cntrl" => Prop::Control,
            "White_Space" | "space" => Prop::White,
            "Emoji" => Prop::Emoji,
            "Emoji_Presentation" | "EPres" | "Extended_Pictographic" | "ExtPict" => Prop::Pictographic,
            "Regional_Indicator" | "RI" => Prop::Script(&[(0x1f1e6, 0x1f1ff)]),
            "Emoji_Modifier" | "EMod" => Prop::Script(&[(0x1f3fb, 0x1f3ff)]),
            "Emoji_Component" | "EComp" => Prop::Script(&[
                (0x23, 0x23),
                (0x2a, 0x2a),
                (0x30, 0x39),
                (0x200d, 0x200d),
                (0x20e3, 0x20e3),
                (0xfe0f, 0xfe0f),
                (0x1f1e6, 0x1f1ff),
                (0x1f3fb, 0x1f3ff),
                (0x1f9b0, 0x1f9b3),
                (0xe0020, 0xe007f),
            ]),
            _ => return None,
        })
    }
    fn has(self, c: u32) -> bool {
        let ch = char::from_u32(c);
        let is = |f: fn(char) -> bool| ch.is_some_and(f);
        match self {
            Prop::Any => true,
            Prop::Ascii => c < 128,
            Prop::Alphabetic => is(char::is_alphabetic),
            Prop::Letter => is(|c| c.is_alphabetic() && !c.is_numeric()) && !within(unidata::MARK, c) && !within(unidata::SYMBOL, c),
            Prop::Upper => is(char::is_uppercase),
            Prop::Lower => is(char::is_lowercase),
            Prop::OtherLetter => Prop::Letter.has(c) && !is(|c| c.is_uppercase() || c.is_lowercase()),
            Prop::Mark => within(unidata::MARK, c),
            Prop::Number => is(char::is_numeric),
            Prop::Digit => within(unidata::DIGIT, c),
            Prop::Punct => within(unidata::PUNCT, c),
            Prop::Symbol => within(unidata::SYMBOL, c),
            Prop::Separator => is(char::is_whitespace) && !matches!(c, 9..=13 | 0x85),
            Prop::Control => is(char::is_control),
            Prop::White => is(char::is_whitespace),
            Prop::Emoji => within(PICTURES, c) || matches!(c, 0x23 | 0x2a | 0x30..=0x39 | 0x1f1e6..=0x1f1ff | 0x1f3fb..=0x1f3ff),
            Prop::Pictographic => within(PICTURES, c),
            Prop::Script(t) => within(t, c),
        }
    }
}

impl Item {
    fn has(&self, c: u32) -> bool {
        match self {
            Item::Range(a, b) => *a <= c && c <= *b,
            Item::Digit(p) => (48..58).contains(&c) == *p,
            Item::Word(p) => is_word(c) == *p,
            Item::Space(p) => is_space(c) == *p,
            Item::Prop(x, p) => x.has(c) == *p,
        }
    }
}

/// The form in which characters are compared when case is ignored.
fn fold(c: u32) -> u32 {
    if c < 128 {
        return if (97..123).contains(&c) { c - 32 } else { c };
    }
    let Some(ch) = char::from_u32(c) else { return c };
    let mut u = ch.to_uppercase();
    match (u.next(), u.next()) {
        // A letter outside ASCII never equals one inside.
        (Some(x), None) if x as u32 >= 128 => x as u32,
        _ => c,
    }
}

// ---- parser -----------------------------------------------------------------------

struct Parser {
    s: Vec<u32>,
    i: usize,
    groups: usize,
    names: Vec<(String, usize)>,
    depth: usize,
    unicode: bool,
    /// Whether `\k` is a reference (there are named groups, or `u`).
    named: bool,
}

type P<T> = Result<T, String>;

impl Parser {
    fn peek(&self) -> Option<u32> {
        self.s.get(self.i).copied()
    }
    fn eat(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(c as u32);
        self.i += hit as usize;
        hit
    }

    fn alt(&mut self) -> P<Node> {
        self.depth += 1;
        if self.depth > 200 {
            return Err(String::from("nested too deeply"));
        }
        let first = self.concat()?;
        let mut alts = vec![first];
        while self.eat('|') {
            alts.push(self.concat()?);
        }
        self.depth -= 1;
        Ok(if alts.len() == 1 { alts.swap_remove(0) } else { Node::Alt(alts) })
    }

    fn concat(&mut self) -> P<Node> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' as u32 || c == ')' as u32 {
                break;
            }
            let before = self.groups;
            let atom = self.atom()?;
            items.push(self.quant(atom, before)?);
        }
        Ok(Node::Concat(items))
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.i;
        let mut v = 0u32;
        while let Some(c @ 48..=57) = self.peek() {
            v = v.saturating_mul(10).saturating_add(c - 48);
            self.i += 1;
        }
        (self.i > start).then_some(v)
    }

    fn quant(&mut self, atom: Node, before: usize) -> P<Node> {
        let save = self.i;
        let (min, max) = if self.eat('*') {
            (0, None)
        } else if self.eat('+') {
            (1, None)
        } else if self.eat('?') {
            (0, Some(1))
        } else if self.eat('{') {
            let a = self.number();
            let b = if self.eat(',') { self.number() } else { a };
            match a {
                Some(a) if self.eat('}') => {
                    if b.is_some_and(|b| b < a) {
                        return Err(String::from("numbers out of order in {} quantifier"));
                    }
                    let open = self.s[self.i - 2] == ',' as u32;
                    (a.min(MAX_REPEAT), if open { None } else { b.map(|b| b.min(MAX_REPEAT)) })
                }
                _ if self.unicode => return Err(String::from("incomplete quantifier")),
                _ => {
                    // Not a quantifier: a literal brace.
                    self.i = save;
                    return Ok(atom);
                }
            }
        } else {
            return Ok(atom);
        };
        if matches!(atom, Node::Start | Node::End | Node::WordB(_)) || matches!(atom, Node::Look(_, false, _)) || self.unicode && matches!(atom, Node::Look(..))
        {
            return Err(String::from("nothing to repeat"));
        }
        let greedy = !self.eat('?');
        Ok(Node::Repeat(Box::new(atom), min, max, greedy, (before + 1, self.groups - before)))
    }

    fn name(&mut self) -> P<String> {
        let mut name = String::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            if c == '>' as u32 {
                break;
            }
            let ch = char::from_u32(c).filter(|c| c.is_alphanumeric() || *c == '_' || *c == '$');
            name.push(ch.ok_or("invalid capture group name")?);
        }
        if name.is_empty() || name.as_bytes()[0].is_ascii_digit() || self.s[self.i - 1] != '>' as u32 {
            return Err(String::from("invalid capture group name"));
        }
        Ok(name)
    }

    fn atom(&mut self) -> P<Node> {
        let c = self.peek().ok_or("unexpected end")?;
        self.i += 1;
        Ok(match char::from_u32(c).unwrap_or('\0') {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '(' => {
                let mut cap = None;
                let mut look = None;
                if self.eat('?') {
                    if self.eat(':') {
                    } else if self.eat('=') || self.eat('!') {
                        look = Some((true, self.s[self.i - 1] == '!' as u32));
                    } else if self.eat('<') {
                        if self.eat('=') || self.eat('!') {
                            look = Some((false, self.s[self.i - 1] == '!' as u32));
                        } else {
                            let name = self.name()?;
                            if self.names.iter().any(|n| n.0 == name) {
                                return Err(String::from("duplicate capture group name"));
                            }
                            self.groups += 1;
                            self.names.push((name, self.groups));
                            cap = Some(self.groups);
                        }
                    } else {
                        return Err(String::from("invalid group"));
                    }
                } else {
                    self.groups += 1;
                    cap = Some(self.groups);
                }
                let inner = Box::new(self.alt()?);
                if !self.eat(')') {
                    return Err(String::from("unterminated group"));
                }
                match look {
                    Some((ahead, neg)) => Node::Look(inner, ahead, neg),
                    None => Node::Group(inner, cap),
                }
            }
            '[' => self.class()?,
            '*' | '+' | '?' => return Err(String::from("nothing to repeat")),
            '{' | '}' | ']' if self.unicode => return Err(String::from("lone quantifier brackets")),
            '\\' => self.escape(false)?,
            _ => Node::Char(c),
        })
    }

    fn hex(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for k in 0..n {
            v = v * 16 + self.s.get(self.i + k).and_then(|c| char::from_u32(*c)).and_then(|c| c.to_digit(16))?;
        }
        self.i += n;
        Some(v)
    }

    fn escape(&mut self, in_class: bool) -> P<Node> {
        let c = self.peek().ok_or("\\ at end of pattern")?;
        self.i += 1;
        let one = |i: Item| Node::Class(vec![i], false);
        Ok(match char::from_u32(c).unwrap_or('\0') {
            'd' => one(Item::Digit(true)),
            'D' => one(Item::Digit(false)),
            'w' => one(Item::Word(true)),
            'W' => one(Item::Word(false)),
            's' => one(Item::Space(true)),
            'S' => one(Item::Space(false)),
            'b' if in_class => Node::Char(8),
            'b' => Node::WordB(true),
            'B' if !in_class => Node::WordB(false),
            'n' => Node::Char(10),
            'r' => Node::Char(13),
            't' => Node::Char(9),
            'v' => Node::Char(11),
            'f' => Node::Char(12),
            'c' if self.peek().is_some_and(|c| c < 128 && (c as u8).is_ascii_alphabetic()) => {
                self.i += 1;
                Node::Char(self.s[self.i - 1] % 32)
            }
            '0' if !matches!(self.peek(), Some(48..=57)) => Node::Char(0),
            'x' => match self.hex(2) {
                Some(v) => Node::Char(v),
                None if self.unicode => return Err(String::from("invalid escape")),
                None => Node::Char(c),
            },
            'u' if self.unicode && self.eat('{') => {
                let mut v = 0u32;
                let start = self.i;
                while let Some(d) = self.peek().and_then(char::from_u32).and_then(|c| c.to_digit(16)) {
                    v = v.saturating_mul(16).saturating_add(d);
                    self.i += 1;
                }
                if self.i == start || !self.eat('}') || v > 0x10ffff {
                    return Err(String::from("invalid Unicode escape"));
                }
                Node::Char(v)
            }
            'u' => match self.hex(4) {
                Some(hi @ 0xd800..=0xdbff) if self.unicode => {
                    let save = self.i;
                    let lo = if self.eat('\\') && self.eat('u') { self.hex(4) } else { None };
                    match lo {
                        Some(lo @ 0xdc00..=0xdfff) => Node::Char(0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)),
                        _ => {
                            self.i = save;
                            Node::Char(hi)
                        }
                    }
                }
                Some(v) => Node::Char(v),
                None if self.unicode => return Err(String::from("invalid Unicode escape")),
                None => Node::Char(c),
            },
            'p' | 'P' if self.unicode => {
                let mut name = String::new();
                if self.eat('{') {
                    while let Some(c) = self.peek().and_then(char::from_u32) {
                        self.i += 1;
                        if c == '}' {
                            break;
                        }
                        name.push(c);
                    }
                }
                let p = Prop::named(&name).ok_or("invalid property name")?;
                one(Item::Prop(p, c == 'p' as u32))
            }
            'k' if !in_class && self.named => {
                if !self.eat('<') {
                    return Err(String::from("invalid named reference"));
                }
                Node::NamedRef(self.name()?)
            }
            '1'..='9' if !in_class => {
                self.i -= 1;
                let save = self.i;
                let v = self.number().unwrap_or(0) as usize;
                if v <= self.count_groups() {
                    return Ok(Node::BackRef(v));
                }
                if self.unicode {
                    return Err(String::from("invalid escape"));
                }
                // Old octal escapes, or the digit itself.
                self.i = save;
                Node::Char(self.octal())
            }
            '0'..='7' if !self.unicode => {
                self.i -= 1;
                Node::Char(self.octal())
            }
            ch if self.unicode && !("^$\\.*+?()[]{}|/".contains(ch) || in_class && ch == '-') => return Err(String::from("invalid escape")),
            _ => Node::Char(c),
        })
    }
    fn octal(&mut self) -> u32 {
        let first = self.s[self.i];
        if first >= 56 {
            self.i += 1;
            return first;
        }
        let mut v = 0;
        for _ in 0..3 {
            match self.peek() {
                Some(d @ 48..=55) if v * 8 + d - 48 < 256 => v = v * 8 + d - 48,
                _ => break,
            }
            self.i += 1;
        }
        v
    }
    /// Capture groups in the whole pattern (a reference may come before its group).
    fn count_groups(&self) -> usize {
        let (mut n, mut class, mut i) = (0, false, 0);
        while i < self.s.len() {
            match char::from_u32(self.s[i]).unwrap_or('\0') {
                '\\' => i += 1,
                '[' => class = true,
                ']' => class = false,
                '(' if !class => {
                    let at = |k: usize| self.s.get(i + k).and_then(|c| char::from_u32(*c));
                    n += (at(1) != Some('?') || at(2) == Some('<') && !matches!(at(3), Some('=' | '!'))) as usize;
                }
                _ => {}
            }
            i += 1;
        }
        n
    }

    fn class(&mut self) -> P<Node> {
        let neg = self.eat('^');
        let mut items = Vec::new();
        loop {
            let c = self.peek().ok_or("unterminated character class")?;
            self.i += 1;
            if c == ']' as u32 {
                return Ok(Node::Class(items, neg));
            }
            let lo = self.class_atom(c, &mut items)?;
            if self.peek() == Some('-' as u32) && self.s.get(self.i + 1).is_some_and(|&c| c != ']' as u32) {
                self.i += 1;
                let c = self.s[self.i];
                self.i += 1;
                let hi = self.class_atom(c, &mut items)?;
                match (lo, hi) {
                    (Some(lo), Some(hi)) if lo <= hi => items.push(Item::Range(lo, hi)),
                    (Some(_), Some(_)) => return Err(String::from("range out of order in character class")),
                    _ if self.unicode => return Err(String::from("invalid character class")),
                    (a, b) => items.extend([a, b, Some('-' as u32)].into_iter().flatten().map(|c| Item::Range(c, c))),
                }
            } else if let Some(c) = lo {
                items.push(Item::Range(c, c));
            }
        }
    }
    /// One character of a class; sets like `\d` go straight into `items`.
    fn class_atom(&mut self, c: u32, items: &mut Vec<Item>) -> P<Option<u32>> {
        if c != '\\' as u32 {
            return Ok(Some(c));
        }
        Ok(match self.escape(true)? {
            Node::Char(c) => Some(c),
            Node::Class(mut i, _) => {
                items.append(&mut i);
                None
            }
            _ => None,
        })
    }
}

// ---- compiler -----------------------------------------------------------------------

struct Compiler {
    prog: Vec<Inst>,
    classes: Vec<Class>,
    regs: usize,
    icase: bool,
    unicode: bool,
}

impl Compiler {
    fn emit(&mut self, i: Inst) -> P<usize> {
        if self.prog.len() >= MAX_PROGRAM {
            return Err(String::from("regular expression too large"));
        }
        self.prog.push(i);
        Ok(self.prog.len() - 1)
    }

    fn node(&mut self, n: &Node, back: bool, names: &[(String, usize)]) -> P<()> {
        match n {
            Node::Char(c) => {
                self.emit(Inst::Char(if self.icase { fold(*c) } else { *c }))?;
            }
            Node::Any => {
                self.emit(Inst::Any)?;
            }
            Node::Class(items, neg) => {
                let mut c = Class { items: items.clone(), neg: *neg, ascii: 0 };
                for b in 0..128 {
                    c.ascii |= (c.test(b, self.icase) as u128) << b;
                }
                self.classes.push(c);
                self.emit(Inst::Class(self.classes.len() - 1))?;
            }
            Node::Start => {
                self.emit(Inst::Start)?;
            }
            Node::End => {
                self.emit(Inst::End)?;
            }
            Node::WordB(b) => {
                self.emit(Inst::WordB(*b))?;
            }
            Node::BackRef(g) => {
                self.emit(Inst::BackRef(*g))?;
            }
            Node::NamedRef(n) => {
                let g = names.iter().find(|x| x.0 == *n).ok_or("invalid named capture referenced")?.1;
                self.emit(Inst::BackRef(g))?;
            }
            Node::Group(inner, cap) => {
                // Backwards the end of a group is met first.
                if let Some(g) = cap {
                    self.emit(Inst::Save(2 * g + back as usize))?;
                }
                self.node(inner, back, names)?;
                if let Some(g) = cap {
                    self.emit(Inst::Save(2 * g + !back as usize))?;
                }
            }
            Node::Concat(items) => {
                if back {
                    items.iter().rev().try_for_each(|i| self.node(i, back, names))?;
                } else {
                    items.iter().try_for_each(|i| self.node(i, back, names))?;
                }
            }
            Node::Alt(alts) => {
                let mut jumps = Vec::new();
                for (k, a) in alts.iter().enumerate() {
                    if k + 1 < alts.len() {
                        let split = self.emit(Inst::Split(0, 0))?;
                        self.node(a, back, names)?;
                        jumps.push(self.emit(Inst::Jmp(0))?);
                        self.prog[split] = Inst::Split(split + 1, self.prog.len());
                    } else {
                        self.node(a, back, names)?;
                    }
                }
                let end = self.prog.len();
                jumps.into_iter().for_each(|j| self.prog[j] = Inst::Jmp(end));
            }
            Node::Look(inner, ahead, neg) => {
                let at = self.emit(Inst::Match)?;
                self.node(inner, !*ahead, names)?;
                self.emit(Inst::Match)?;
                self.prog[at] = Inst::Look(self.prog.len(), *ahead, *neg);
            }
            Node::Repeat(inner, min, max, greedy, groups) => {
                let single = matches!(**inner, Node::Char(_) | Node::Any | Node::Class(..));
                if single && *greedy && !back && !self.unicode {
                    self.emit(Inst::Run(*min as usize, max.map_or(usize::MAX, |m| m as usize)))?;
                    return self.node(inner, back, names);
                }
                let body = |c: &mut Compiler| {
                    if groups.1 > 0 {
                        c.emit(Inst::Reset(2 * groups.0, 2 * (groups.0 + groups.1)))?;
                    }
                    c.node(inner, back, names)
                };
                for _ in 0..*min {
                    body(self)?;
                }
                let split = |a: usize, b: usize| if *greedy { Inst::Split(a, b) } else { Inst::Split(b, a) };
                match max {
                    Some(max) => {
                        // Optional copies: each may be skipped, none may match nothing.
                        let r = self.regs;
                        self.regs += 1;
                        let mut splits = Vec::new();
                        for _ in *min..*max {
                            splits.push(self.emit(Inst::Match)?);
                            self.emit(Inst::Mark(r))?;
                            body(self)?;
                            self.emit(Inst::Progress(r))?;
                        }
                        let end = self.prog.len();
                        splits.into_iter().for_each(|s| self.prog[s] = split(s + 1, end));
                    }
                    None => {
                        let r = self.regs;
                        self.regs += 1;
                        let l = self.emit(Inst::Match)?;
                        self.emit(Inst::Mark(r))?;
                        body(self)?;
                        self.emit(Inst::Progress(r))?;
                        self.emit(Inst::Jmp(l))?;
                        self.prog[l] = split(l + 1, self.prog.len());
                    }
                }
            }
        }
        Ok(())
    }
}

impl Class {
    fn test(&self, c: u32, icase: bool) -> bool {
        let hit = |c: u32| self.items.iter().any(|i| i.has(c));
        let mut yes = hit(c);
        if icase && !yes {
            let f = fold(c);
            yes = hit(f) || char::from_u32(f).is_some_and(|f| f.to_lowercase().next().is_some_and(|l| fold(l as u32) == f as u32 && hit(l as u32)));
        }
        yes != self.neg
    }
}

// ---- matcher ------------------------------------------------------------------------

/// Text as UTF-16 units, however it is stored.
trait Text {
    fn len(&self) -> usize;
    fn at(&self, i: usize) -> u32;
}
impl Text for &[u8] {
    fn len(&self) -> usize {
        (**self).len()
    }
    fn at(&self, i: usize) -> u32 {
        self[i] as u32
    }
}
impl Text for &[u16] {
    fn len(&self) -> usize {
        (**self).len()
    }
    fn at(&self, i: usize) -> u32 {
        self[i] as u32
    }
}

fn is_line_end(c: u32) -> bool {
    matches!(c, 10 | 13 | 0x2028 | 0x2029)
}

/// Where to go on after a failure, and how many changes to undo.
enum Back {
    Point {
        pc: usize,
        pos: usize,
        undo: usize,
    },
    /// A run of characters that can give back one at a time.
    Run {
        pc: usize,
        low: usize,
        pos: usize,
        undo: usize,
    },
}

struct Matcher<'a, T> {
    re: &'a Regex,
    t: T,
    steps: usize,
    /// Group positions, then loop registers.
    slots: Vec<usize>,
    undo: Vec<(usize, usize)>,
}

impl<T: Text> Matcher<'_, T> {
    fn set(&mut self, i: usize, v: usize) {
        self.undo.push((i, self.slots[i]));
        self.slots[i] = v;
    }
    fn rewind(&mut self, n: usize) {
        while self.undo.len() > n
            && let Some((i, v)) = self.undo.pop()
        {
            self.slots[i] = v;
        }
    }
    /// The character next to `pos` and the position beyond it.
    fn next(&self, pos: usize, back: bool) -> Option<(u32, usize)> {
        if back {
            let c = self.t.at(pos.checked_sub(1)?);
            if self.re.unicode && (0xdc00..0xe000).contains(&c) && pos >= 2 {
                let h = self.t.at(pos - 2);
                if (0xd800..0xdc00).contains(&h) {
                    return Some((0x10000 + ((h - 0xd800) << 10) + (c - 0xdc00), pos - 2));
                }
            }
            return Some((c, pos - 1));
        }
        if pos >= self.t.len() {
            return None;
        }
        let c = self.t.at(pos);
        if self.re.unicode && (0xd800..0xdc00).contains(&c) && pos + 1 < self.t.len() {
            let l = self.t.at(pos + 1);
            if (0xdc00..0xe000).contains(&l) {
                return Some((0x10000 + ((c - 0xd800) << 10) + (l - 0xdc00), pos + 2));
            }
        }
        Some((c, pos + 1))
    }
    fn single(&self, i: &Inst, c: u32) -> bool {
        let icase = self.re.ignore_case;
        match i {
            Inst::Char(x) => *x == if icase { fold(c) } else { c },
            Inst::Any => self.re.dot_all || !is_line_end(c),
            Inst::Class(k) => {
                let k = &self.re.classes[*k];
                if c < 128 { k.ascii >> c & 1 != 0 } else { k.test(c, icase) }
            }
            _ => false,
        }
    }

    /// Run from `pc` to a Match; the position reached.
    fn run(&mut self, mut pc: usize, mut pos: usize, back: bool) -> Option<usize> {
        let re = self.re;
        let mut stack: Vec<Back> = Vec::new();
        loop {
            self.steps += 1;
            if self.steps > STEP_LIMIT {
                return None;
            }
            let ok = match &re.prog[pc] {
                Inst::Match => return Some(pos),
                i @ (Inst::Char(_) | Inst::Any | Inst::Class(_)) => match self.next(pos, back) {
                    Some((c, p)) if self.single(i, c) => {
                        pos = p;
                        true
                    }
                    _ => false,
                },
                Inst::Run(min, max) => {
                    let i = &re.prog[pc + 1];
                    let end = pos + (*max).min(self.t.len() - pos);
                    let mut p = pos;
                    while p < end && self.single(i, self.t.at(p)) {
                        p += 1;
                    }
                    self.steps += (p - pos) / 8;
                    let low = pos + min;
                    pc += 1;
                    if p > low {
                        stack.push(Back::Run { pc: pc + 1, low, pos: p - 1, undo: self.undo.len() });
                    }
                    pos = p;
                    p >= low
                }
                Inst::Start => pos == 0 || re.multiline && is_line_end(self.t.at(pos - 1)),
                Inst::End => pos == self.t.len() || re.multiline && is_line_end(self.t.at(pos)),
                Inst::WordB(want) => {
                    let a = pos > 0 && is_word(self.t.at(pos - 1));
                    let b = pos < self.t.len() && is_word(self.t.at(pos));
                    (a != b) == *want
                }
                Inst::Split(a, b) => {
                    stack.push(Back::Point { pc: *b, pos, undo: self.undo.len() });
                    pc = *a;
                    continue;
                }
                Inst::Jmp(t) => {
                    pc = *t;
                    continue;
                }
                Inst::Save(s) => {
                    self.set(*s, pos);
                    true
                }
                Inst::Reset(a, b) => {
                    for i in *a..*b {
                        if self.slots[i] != UNSET {
                            self.set(i, UNSET);
                        }
                    }
                    true
                }
                Inst::Mark(r) => {
                    self.set(2 * (re.groups + 1) + r, pos);
                    true
                }
                Inst::Progress(r) => self.slots[2 * (re.groups + 1) + r] != pos,
                Inst::BackRef(g) => {
                    let (s, e) = (self.slots[2 * g], self.slots[2 * g + 1]);
                    if s == UNSET || e == UNSET || e < s {
                        true
                    } else {
                        let n = e - s;
                        self.steps += n;
                        let from = if back { pos.checked_sub(n) } else { Some(pos).filter(|p| p + n <= self.t.len()) };
                        let same = |a: u32, b: u32| a == b || re.ignore_case && fold(a) == fold(b);
                        match from {
                            Some(f) if (0..n).all(|i| same(self.t.at(s + i), self.t.at(f + i))) => {
                                pos = if back { f } else { f + n };
                                true
                            }
                            _ => false,
                        }
                    }
                }
                Inst::Look(end, ahead, neg) => {
                    let undo = self.undo.len();
                    let hit = self.run(pc + 1, pos, !*ahead).is_some();
                    if *neg {
                        self.rewind(undo);
                    }
                    pc = *end;
                    if hit != *neg {
                        continue;
                    }
                    false
                }
            };
            if ok {
                pc += 1;
                continue;
            }
            match stack.pop() {
                None => return None,
                Some(Back::Point { pc: p, pos: q, undo }) => {
                    self.rewind(undo);
                    (pc, pos) = (p, q);
                }
                Some(Back::Run { pc: p, low, pos: q, undo }) => {
                    self.rewind(undo);
                    if q > low {
                        stack.push(Back::Run { pc: p, low, pos: q - 1, undo });
                    }
                    (pc, pos) = (p, q);
                }
            }
        }
    }

    fn search(&mut self, mut at: usize) -> Option<Groups> {
        loop {
            if let Some(f) = self.re.first
                && !self.re.sticky
            {
                while at < self.t.len() && self.t.at(at) != f as u32 {
                    at += 1;
                }
            }
            if at > self.t.len() || self.steps > STEP_LIMIT {
                return None;
            }
            self.slots.fill(UNSET);
            self.undo.clear();
            if let Some(end) = self.run(0, at, false) {
                let s = &self.slots;
                let mut out: Groups = (0..=self.re.groups).map(|g| (s[2 * g] != UNSET && s[2 * g + 1] != UNSET).then(|| (s[2 * g], s[2 * g + 1]))).collect();
                out[0] = Some((at, end));
                return Some(out);
            }
            if self.re.sticky {
                return None;
            }
            at = self.next(at, false).map_or(at + 1, |n| n.1);
        }
    }
}

impl Regex {
    pub fn new(source: &JsStr, flags: &JsStr) -> Result<Regex, String> {
        let f = flags.as_str();
        for (i, c) in f.char_indices() {
            if !"dgimsuy".contains(c) || f[..i].contains(c) {
                return Err(alloc::format!("invalid flags '{f}'"));
            }
        }
        let unicode = f.contains('u');
        let units = source.to_units();
        let s: Vec<u32> = if unicode {
            char::decode_utf16(units.iter().copied()).map(|c| c.map_or_else(|e| e.unpaired_surrogate() as u32, |c| c as u32)).collect()
        } else {
            units.iter().map(|&c| c as u32).collect()
        };
        let named = unicode || source.as_str().contains("(?<") && s.windows(4).any(|w| w[..3] == [40, 63, 60] && w[3] != 61 && w[3] != 33);
        let mut p = Parser { s, i: 0, groups: 0, names: Vec::new(), depth: 0, unicode, named };
        let node = p.alt()?;
        if p.i < p.s.len() {
            return Err(String::from("unmatched ')'"));
        }
        let ignore_case = f.contains('i');
        let mut c = Compiler { prog: Vec::new(), classes: Vec::new(), regs: 0, icase: ignore_case, unicode };
        c.node(&node, false, &p.names)?;
        c.emit(Inst::Match)?;
        let first = match c.prog[0] {
            Inst::Char(x) if !ignore_case && x < 0xd800 => Some(x as u16),
            _ => None,
        };
        Ok(Regex {
            prog: c.prog,
            classes: c.classes,
            groups: p.groups,
            names: p.names,
            regs: c.regs,
            global: f.contains('g'),
            ignore_case,
            sticky: f.contains('y'),
            unicode,
            indices: f.contains('d'),
            multiline: f.contains('m'),
            dot_all: f.contains('s'),
            first,
            source: source.clone(),
            flags: flags.clone(),
        })
    }

    /// First match at or after unit `start` (only at `start` when sticky).
    pub fn exec(&self, text: &JsStr, start: usize) -> Option<Groups> {
        let slots = vec![UNSET; 2 * (self.groups + 1) + self.regs];
        match text.flat() {
            Flat::Ascii(t) => Matcher { re: self, t: t.as_bytes(), steps: 0, slots, undo: Vec::new() }.search(start),
            Flat::Wide(t, ..) => Matcher { re: self, t: &t[..], steps: 0, slots, undo: Vec::new() }.search(start),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn re(p: &str, f: &str) -> Result<Regex, String> {
        Regex::new(&JsStr::from(p), &JsStr::from(f))
    }
    fn find(p: &str, f: &str, t: &str) -> Option<(usize, usize)> {
        re(p, f).unwrap().exec(&JsStr::from(t), 0).and_then(|g| g[0])
    }

    #[test]
    fn matches() {
        assert_eq!(find("b+", "", "abbbc"), Some((1, 4)));
        assert_eq!(find("b+?", "", "abbbc"), Some((1, 2)));
        assert_eq!(find("^a.c$", "", "abc"), Some((0, 3)));
        assert_eq!(find("\\d{2,3}", "", "x12345"), Some((1, 4)));
        assert_eq!(find("\\d{2,}", "", "x12345"), Some((1, 6)));
        assert_eq!(find("[a-c]+", "i", "xxABCd"), Some((2, 5)));
        assert_eq!(find("cat|dog", "", "hotdog"), Some((3, 6)));
        assert_eq!(find("\\bfoo\\b", "", "a foo b"), Some((2, 5)));
        assert_eq!(find("(a)\\1", "", "xaa"), Some((1, 3)));
        assert_eq!(find("a(?=b)", "", "acab"), Some((2, 3)));
        assert_eq!(find("a(?!b)", "", "abac"), Some((2, 3)));
        assert_eq!(find("(?<=\\$)\\d+", "", "cost $42"), Some((6, 8)));
        assert_eq!(find("^b", "m", "a\nb"), Some((2, 3)));
        assert_eq!(find("(a*)*b", "", "aaab"), Some((0, 4)));
        assert_eq!(find("ไทย", "", "ภาษาไทย"), Some((4, 7)));
        assert_eq!(find("x{2}", "", "x{2}"), None);
        assert_eq!(find("a{,2}", "", "a{,2}"), Some((0, 5)));
        assert_eq!(find("a.*b", "", "xaabbc"), Some((1, 5)));
        assert_eq!(find("é", "i", "É"), Some((0, 1)));
        let r = re("(?<y>\\d{4})-(\\d\\d)", "").unwrap();
        let g = r.exec(&JsStr::from("on 2024-05"), 0).unwrap();
        assert_eq!(g[1], Some((3, 7)));
        assert_eq!(g[2], Some((8, 10)));
        assert_eq!(r.names, [(String::from("y"), 1)]);
    }

    #[test]
    fn groups_and_lookbehind() {
        let g = |p: &str, t: &str| re(p, "").unwrap().exec(&JsStr::from(t), 0).unwrap();
        // Groups of an earlier round are forgotten (from the specification).
        assert_eq!(g("(z)((a+)?(b+)?(c))*", "zaacbbbcac"), [Some((0, 10)), Some((0, 1)), Some((8, 10)), Some((8, 9)), None, Some((9, 10))]);
        assert_eq!(g("(?<=ab)c", "abc")[0], Some((2, 3)));
        assert_eq!(g("(?<=(\\d+)(\\d+))$", "1053")[1..], [Some((0, 1)), Some((1, 4))]);
        assert_eq!(g("(?=(a+))a*b\\1", "baaabac"), [Some((3, 6)), Some((3, 4))]);
        assert_eq!(g("(?!(a))b(x)?", "b"), [Some((0, 1)), None, None]);
        assert_eq!(g("\\k<n>(?<n>a)", "a")[0], Some((0, 1)));
    }

    #[test]
    fn unicode() {
        assert_eq!(find("^.$", "", "😀"), None);
        assert_eq!(find("^.$", "u", "😀"), Some((0, 2)));
        assert_eq!(find("\\u{1f600}", "u", "x😀"), Some((1, 3)));
        assert_eq!(find("[😀-😂]", "u", "😁"), Some((0, 2)));
        assert_eq!(find("\\p{L}+", "u", "12ab"), Some((2, 4)));
        // Thai vowels above are marks, not letters.
        assert_eq!(find("\\p{L}+", "u", "ที่"), Some((0, 1)));
        assert_eq!(find("[\\p{L}\\p{M}]+", "u", "ที่ดี x"), Some((0, 5)));
        assert_eq!(find("\\p{Script=Thai}+", "u", "ab กข"), Some((3, 5)));
        assert_eq!(find("\\P{L}", "u", "a1"), Some((1, 2)));
        assert_eq!(find("\\p{Extended_Pictographic}", "u", "a😀"), Some((1, 3)));
        assert!(re("\\p{Nonsense}", "u").is_err());
        assert!(re("\\-", "u").is_err());
    }

    #[test]
    fn refusals_and_limits() {
        for bad in ["(", ")", "[a", "*a", "a{3,1}", "(?x)", "\\", "[z-a]", "(?<a>.)(?<a>.)", "(?<1>.)"] {
            assert!(re(bad, "").is_err(), "{bad}");
        }
        assert!(re("a", "gg").is_err());
        assert!(re("a", "q").is_err());
        // Catastrophic backtracking stops at the step limit instead of hanging.
        let r = re("(a+)+$", "").unwrap();
        let start = std::time::Instant::now();
        assert!(r.exec(&JsStr::from("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab"), 0).is_none());
        assert!(start.elapsed().as_secs() < 20);
        // Deep nesting and huge counts are refused.
        assert!(re(&"(".repeat(500), "").is_err());
        assert!(re("(?:(?:a{1000}){1000}){1000}", "").is_err());
    }
}
