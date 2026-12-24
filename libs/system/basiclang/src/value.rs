//! Numbers, texts and arrays, and how much memory they take.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::{MAX_ELEMENTS, MAX_MEMORY, MAX_TEXT};

/// Why a script does not go on.
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// Something for the user, which TRY catches.
    Say(String),
    /// Ctrl+C.
    Stopped,
    /// END.
    End(i32),
}

pub type Res<T> = Result<T, Fault>;

pub fn say<T>(text: impl Into<String>) -> Res<T> {
    Err(Fault::Say(text.into()))
}

impl From<String> for Fault {
    fn from(s: String) -> Self {
        Self::Say(s)
    }
}

thread_local! {
    /// Bytes of all texts and arrays.
    static USED: Cell<usize> = const { Cell::new(0) };
}

/// Memory that is counted as long as this is there.
#[derive(Debug)]
struct Share(usize);

impl Share {
    fn take(bytes: usize) -> Res<Self> {
        let all = USED.get().saturating_add(bytes);
        if all > MAX_MEMORY {
            return say(format!("the script uses too much memory (more than {} MB for texts and arrays)", MAX_MEMORY >> 20));
        }
        USED.set(all);
        Ok(Self(bytes))
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        USED.set(USED.get().saturating_sub(self.0));
    }
}

#[derive(Debug)]
struct Inner {
    text: Box<str>,
    /// Characters are bytes, so that finding one is quick.
    ascii: bool,
    _share: Share,
}

#[derive(Debug, Clone)]
pub struct Text(Option<Rc<Inner>>);

/// What a text costs besides its bytes.
const HEAD: usize = 64;

pub fn check_length(bytes: usize) -> Res<()> {
    if bytes > MAX_TEXT { say(format!("the text is too long (more than {} MB)", MAX_TEXT >> 20)) } else { Ok(()) }
}

impl Text {
    pub const EMPTY: Self = Self(None);

    pub fn new(text: impl Into<Box<str>>) -> Res<Self> {
        let text = text.into();
        if text.is_empty() {
            return Ok(Self::EMPTY);
        }
        check_length(text.len())?;
        let share = Share::take(text.len() + HEAD)?;
        Ok(Self(Some(Rc::new(Inner { ascii: text.is_ascii(), text, _share: share }))))
    }

    pub fn str(&self) -> &str {
        self.0.as_ref().map_or("", |i| &i.text)
    }

    fn is_ascii(&self) -> bool {
        self.0.as_ref().is_none_or(|i| i.ascii)
    }

    /// In characters.
    pub fn len(&self) -> usize {
        if self.is_ascii() { self.str().len() } else { self.str().chars().count() }
    }

    /// The byte where a character begins, or the end.
    fn byte(&self, character: usize) -> usize {
        let s = self.str();
        if self.is_ascii() { character.min(s.len()) } else { s.char_indices().nth(character).map_or(s.len(), |c| c.0) }
    }

    /// `count` characters from character `from` on, which counts from 0.
    pub fn part(&self, from: usize, count: usize) -> &str {
        let (a, b) = (self.byte(from), self.byte(from.saturating_add(count)));
        &self.str()[a..b]
    }

    /// The character that begins at a byte.
    pub fn place(&self, byte: usize) -> usize {
        if self.is_ascii() { byte } else { self.str()[..byte].chars().count() }
    }

    /// Where `what` is, from character `from` on.
    pub fn find(&self, what: &str, from: usize) -> Option<usize> {
        let at = self.byte(from);
        self.str()[at..].find(what).map(|b| self.place(at + b))
    }
}

#[derive(Debug, Clone, Default)]
pub enum Value {
    /// A variable that nobody gave a value: 0 or an empty text.
    #[default]
    Empty,
    Num(f64),
    Text(Text),
    Array(Rc<RefCell<Array>>),
}

impl Value {
    pub fn text(s: impl Into<Box<str>>) -> Res<Self> {
        Text::new(s).map(Self::Text)
    }

    pub fn truth(b: bool) -> Self {
        Self::Num(if b { -1.0 } else { 0.0 })
    }

    pub fn num(&self) -> Res<f64> {
        match self {
            Self::Num(n) => Ok(*n),
            Self::Empty => Ok(0.0),
            _ => say("a number is needed here"),
        }
    }

    pub fn into_text(self) -> Res<Text> {
        match self {
            Self::Text(t) => Ok(t),
            Self::Empty => Ok(Text::EMPTY),
            _ => say("a text is needed here"),
        }
    }

    /// A number without a fraction, rounded.
    pub fn whole(&self) -> Res<i64> {
        whole(self.num()?)
    }

    /// As PRINT and `&` write it.
    pub fn show(self) -> Res<Text> {
        match self {
            Self::Num(n) => Text::new(show(n)),
            v => v.into_text(),
        }
    }
}

pub fn whole(n: f64) -> Res<i64> {
    // Beyond that not every whole number exists.
    if n.abs() <= 9_007_199_254_740_992.0 { Ok(n.round() as i64) } else { say(format!("{} is too large here", show(n))) }
}

/// A result of a calculation: it has to be a number.
pub fn real(n: f64) -> Res<Value> {
    if n.is_finite() { Ok(Value::Num(n)) } else { say("the result is too large, or no number") }
}

/// A number as people write it: 15 digits, without a fraction if there is none.
pub fn show(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{n:.0}");
    }
    let rounded: f64 = format!("{n:.14e}").parse().unwrap_or(n);
    if (1e-5..1e15).contains(&n.abs()) {
        return format!("{rounded}");
    }
    let text = format!("{rounded:E}");
    if text.contains("E-") { text } else { text.replace('E', "E+") }
}

/// Reads the number that a text begins with, and how many bytes it takes.
pub fn number_at(s: &str) -> Option<(f64, usize)> {
    let b = s.as_bytes();
    let digits = |from: usize| b[from.min(b.len())..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut end = usize::from(matches!(b.first(), Some(b'-' | b'+')));
    let whole = digits(end);
    end += whole;
    let mut part = 0;
    if b.get(end) == Some(&b'.') {
        part = digits(end + 1);
        if whole + part > 0 {
            end += 1 + part;
        }
    }
    if whole + part == 0 {
        return None;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(end + 1), Some(b'-' | b'+')));
        let power = digits(end + 1 + sign);
        if power > 0 {
            end += 1 + sign + power;
        }
    }
    s[..end].parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| (n, end))
}

/// A whole text that is a number, with spaces around it.
pub fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    number_at(s).filter(|n| n.1 == s.len()).map(|n| n.0)
}

#[derive(Debug)]
pub struct Array {
    pub is_text: bool,
    /// The first index and the count of each dimension.
    pub dims: Vec<(i64, usize)>,
    pub data: Vec<Value>,
    share: Share,
}

impl Array {
    pub fn none(is_text: bool) -> Self {
        Self { is_text, dims: Vec::new(), data: Vec::new(), share: Share(0) }
    }

    /// `dims` has the first and the last index of each dimension.
    pub fn new(is_text: bool, dims: &[(i64, i64)]) -> Res<Self> {
        let mut sizes = Vec::new();
        let mut all = 1usize;
        for (low, high) in dims {
            // One less than the first is an array of nothing.
            if *high < low.saturating_sub(1) {
                return say(format!("an array cannot go from {low} to {high}"));
            }
            let n = (high - low + 1) as usize;
            all = all.saturating_mul(n);
            sizes.push((*low, n));
        }
        if all > MAX_ELEMENTS {
            return say(format!("the array is too large (more than {MAX_ELEMENTS} elements)"));
        }
        let share = Share::take(all * size_of::<Value>())?;
        Ok(Self { is_text, dims: sizes, data: vec![Value::Empty; all], share })
    }

    /// One dimension that counts from 1.
    pub fn list(is_text: bool, data: Vec<Value>) -> Res<Self> {
        let mut a = Self::new(is_text, &[(1, data.len() as i64)])?;
        a.data = data;
        Ok(a)
    }

    pub fn place(&self, at: &[Value]) -> Res<usize> {
        if self.dims.is_empty() {
            return say("the array has no size yet: write DIM first");
        }
        if at.len() != self.dims.len() {
            return say(format!("the array has {} dimensions, not {}", self.dims.len(), at.len()));
        }
        let mut place = 0;
        for (v, (low, n)) in at.iter().zip(&self.dims) {
            let i = v.whole()?;
            let Some(k) = usize::try_from(i - low).ok().filter(|k| k < n) else {
                return say(format!("index {i} is outside of the array ({low} to {})", low + *n as i64 - 1));
            };
            place = place * n + k;
        }
        Ok(place)
    }

    /// Takes the size of `new`, and with `keep` the elements that are in both.
    pub fn replace(&mut self, mut new: Self, keep: bool) -> Res<()> {
        if keep && !self.dims.is_empty() {
            let ([old_dim], [new_dim]) = (&self.dims[..], &new.dims[..]) else { return say("REDIM PRESERVE works with one dimension") };
            let shift = old_dim.0 - new_dim.0;
            for (i, v) in self.data.iter_mut().enumerate() {
                if let Some(to) = usize::try_from(i as i64 + shift).ok().and_then(|k| new.data.get_mut(k)) {
                    *to = std::mem::take(v);
                }
            }
        }
        (self.dims, self.data, self.share) = (new.dims, new.data, new.share);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_look_as_written() {
        let all = [(0.0, "0"), (-0.0, "0"), (5.0, "5"), (-2.5, "-2.5"), (0.1 + 0.2, "0.3"), (1e14, "100000000000000"), (1e20, "1E+20"), (1.5e-9, "1.5E-9")];
        for (n, s) in all {
            assert_eq!(show(n), s);
        }
        assert_eq!(show(1.0 / 3.0), "0.333333333333333");
        assert_eq!(show(2f64.powi(49)), "562949953421312");
    }

    #[test]
    fn numbers_are_read_from_the_front() {
        assert_eq!(number_at("12abc"), Some((12.0, 2)));
        assert_eq!(number_at("-.5e1x"), Some((-5.0, 5)));
        assert_eq!((number_at("e5"), number_at("-"), number_at("."), number_at("ก")), (None, None, None, None));
        assert_eq!(number_at("1e"), Some((1.0, 1)));
        assert_eq!((number(" 7 "), number("7 x"), number("1e999")), (Some(7.0), None, None));
    }

    #[test]
    fn memory_is_given_back() {
        let before = USED.get();
        {
            let t = Text::new("x".repeat(1000)).unwrap();
            let _a = Array::new(true, &[(0, 9)]).unwrap();
            assert!(USED.get() >= before + 1000 + 160);
            assert_eq!(t.clone().len(), 1000);
        }
        assert_eq!(USED.get(), before);
        assert!(Array::new(false, &[(0, 999), (0, 1000)]).is_err());
        assert!(Text::new("x".repeat(MAX_TEXT + 1)).is_err());
    }

    #[test]
    fn thai_counts_in_characters() {
        let t = Text::new("กขค abc").unwrap();
        assert_eq!((t.len(), t.part(1, 2), t.part(4, 99), t.part(99, 1)), (7, "ขค", "abc", ""));
        assert_eq!((t.find("abc", 0), t.find("ก", 1)), (Some(4), None));
    }
}
