//! The text of a script as signs.

use crate::compile::Problem;
use crate::value::number_at;
use crate::words::{Function, is_reserved};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Num(f64),
    Text(String),
    /// A name or a word of the language, in capital letters.
    Word(String),
    Sign(&'static str),
    /// What follows DATA, and whether each was in quotes.
    Data(Vec<(String, bool)>),
    /// `:`
    Next,
    /// The end of a line.
    Line,
}

/// A sign and its line.
pub type Token = (Tok, u32);

const SIGNS: [&str; 24] = ["<=", ">=", "<>", "+=", "-=", "*=", "/=", "&=", "+", "-", "*", "/", "\\", "^", "&", "=", "<", ">", "(", ")", ",", ";", "#", "?"];

/// Thai vowels and marks are no letters by themselves, but a part of words.
fn is_letter(c: char) -> bool {
    c == '_' || c.is_alphabetic() || ('\u{e31}'..='\u{e4e}').contains(&c)
}

pub fn lex(source: &str) -> Result<Vec<Token>, Problem> {
    let mut all: Vec<Token> = Vec::new();
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut joins = false;
    for (i, text) in source.lines().enumerate() {
        let line = i as u32 + 1;
        // `#!/sys/apps/basic` tells other systems who reads the file.
        if i > 0 || !text.starts_with("#!") {
            joins = one_line(text, line, &mut all)?;
        }
        if !joins {
            all.push((Tok::Line, line));
        }
    }
    if joins {
        all.push((Tok::Line, source.lines().count() as u32));
    }
    Ok(all)
}

/// Returns whether the next line belongs to this one.
fn one_line(text: &str, line: u32, all: &mut Vec<Token>) -> Result<bool, Problem> {
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        let Some(c) = rest.chars().next() else { return Ok(false) };
        // Behind a value, `&` joins texts and is not the beginning of `&HFF`.
        let expects = match all.last() {
            Some((Tok::Num(_) | Tok::Text(_) | Tok::Sign(")"), _)) => false,
            Some((Tok::Word(w), _)) => is_reserved(w) && Function::find(w).is_none(),
            _ => true,
        };
        if c == '\'' {
            return Ok(false);
        } else if c == '_' && rest[1..].trim_start().is_empty_or_comment() {
            return Ok(true);
        } else if c == '"' {
            let (s, n) = quoted(rest).ok_or_else(|| Problem::new(line, "the text has no closing \""))?;
            all.push((Tok::Text(s), line));
            rest = &rest[n..];
        } else if let Some((n, len)) = based(rest).filter(|_| expects) {
            all.push((Tok::Num(n), line));
            rest = &rest[len..];
        } else if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())) {
            let Some((n, len)) = number_at(rest) else { return Err(Problem::new(line, "this number is too large")) };
            all.push((Tok::Num(n), line));
            rest = &rest[len..];
        } else if is_letter(c) {
            let end = rest.find(|c: char| !is_letter(c) && !c.is_ascii_digit()).unwrap_or(rest.len());
            let end = end + usize::from(rest[end..].starts_with(['$', '%']));
            let word = rest[..end].to_uppercase();
            rest = &rest[end..];
            match word.as_str() {
                "REM" => return Ok(false),
                "DATA" => {
                    let (items, n) = data(rest).ok_or_else(|| Problem::new(line, "the text has no closing \""))?;
                    all.push((Tok::Data(items), line));
                    rest = &rest[n..];
                }
                _ => all.push((Tok::Word(word), line)),
            }
        } else if c == ':' {
            all.push((Tok::Next, line));
            rest = &rest[1..];
        } else if let Some(s) = SIGNS.iter().find(|s| rest.starts_with(**s)) {
            all.push((Tok::Sign(s), line));
            rest = &rest[s.len()..];
        } else {
            return Err(Problem::new(line, format!("the sign {c} has no meaning here")));
        }
    }
}

trait Rest {
    fn is_empty_or_comment(&self) -> bool;
}

impl Rest for str {
    fn is_empty_or_comment(&self) -> bool {
        self.is_empty() || self.starts_with('\'')
    }
}

/// A text in quotes, where `""` is one quote, and how many bytes it takes.
fn quoted(s: &str) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut at = 1;
    loop {
        let n = s[at..].find('"')?;
        text += &s[at..at + n];
        at += n + 1;
        if !s[at..].starts_with('"') {
            return Some((text, at));
        }
        text.push('"');
        at += 1;
    }
}

/// `&HFF` and `&B101`.
fn based(s: &str) -> Option<(f64, usize)> {
    let radix = match s.get(..2)? {
        "&H" | "&h" => 16,
        "&B" | "&b" => 2,
        _ => return None,
    };
    let n = s[2..].find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(s.len() - 2);
    let v = u64::from_str_radix(&s[2..2 + n], radix).ok().filter(|v| *v <= 1 << 53)?;
    Some((v as f64, 2 + n))
}

/// The items after DATA, up to the end of the statement.
fn data(s: &str) -> Option<(Vec<(String, bool)>, usize)> {
    let mut items = Vec::new();
    let mut at = 0;
    loop {
        at += s[at..].len() - s[at..].trim_start().len();
        if s[at..].starts_with('"') {
            let (text, n) = quoted(&s[at..])?;
            items.push((text, true));
            at += n;
            at += s[at..].find([',', ':', '\'']).unwrap_or(s.len() - at);
        } else {
            let n = s[at..].find([',', ':', '\'']).unwrap_or(s.len() - at);
            items.push((s[at..at + n].trim().to_owned(), false));
            at += n;
        }
        if !s[at..].starts_with(',') {
            return Some((items, at));
        }
        at += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(s: &str) -> Vec<Tok> {
        lex(s).unwrap().into_iter().map(|t| t.0).filter(|t| *t != Tok::Line).collect()
    }

    fn word(s: &str) -> Tok {
        Tok::Word(s.into())
    }

    #[test]
    fn signs_words_and_numbers() {
        assert_eq!(toks("Let a$=\"x\"\"y\" ' note"), [word("LET"), word("A$"), Tok::Sign("="), Tok::Text("x\"y".into())]);
        assert_eq!(toks("a<=.5e2"), [word("A"), Tok::Sign("<="), Tok::Num(50.0)]);
        assert_eq!(toks("&HfF + &b11"), [Tok::Num(255.0), Tok::Sign("+"), Tok::Num(3.0)]);
        assert_eq!(toks("a$ &Hat$"), [word("A$"), Tok::Sign("&"), word("HAT$")]);
        assert_eq!(toks("ชื่อ$: rem x : y"), [word("ชื่อ$"), Tok::Next]);
        assert_eq!(toks("#!/sys/apps/basic\ncls"), [word("CLS")]);
    }

    #[test]
    fn lines_go_on_and_are_counted() {
        let all = lex("a = 1 + _\n  2\n\nb = 3").unwrap();
        assert_eq!(all[4], (Tok::Num(2.0), 2));
        assert_eq!(all[7], (word("B"), 4));
    }

    #[test]
    fn data_needs_no_quotes() {
        let want = [("red apple", false), ("a, b", true), ("", false), ("-3", false)].map(|(s, q)| (s.to_owned(), q));
        assert_eq!(toks("DATA red apple , \"a, b\",,-3 ' note"), [Tok::Data(want.into())]);
        assert_eq!(toks("DATA 1: CLS").last(), Some(&word("CLS")));
    }

    #[test]
    fn wrong_signs_are_told() {
        for s in ["a = \"x", "a = @", "DATA \"x", "a = 1e999"] {
            assert_eq!(lex(&format!("\n{s}")).unwrap_err().line, 2, "{s}");
        }
    }
}
