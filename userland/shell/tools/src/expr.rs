//! `expr`: calculates and compares, for scripts.

use crate::regex::Regex;
use crate::tool::{Ended, Options, Out, Stop, misuse, run};

const EXPR: &str = "expr expression
Writes the value of an expression. Every number, word and sign is an argument of its own.
  a + b   a - b   a '*' b   a / b   a % b   whole numbers
  a = b   a != b   a '<' b   a '<=' b   a '>' b   a '>=' b   1 or 0: as numbers if both are, else as texts
  a '|' b  a, or b if a is empty or 0     a '&' b  a if neither is empty or 0, else 0     '(' a ')'
  text : pattern   how much of the beginning fits, or what is in \\(…\\)
  length text   substr text from count   index text signs
Ends with 0, with 1 if the value is empty or 0, and with 2 if the expression is wrong.
Example: expr 7 '*' 6";

pub fn expr() {
    run("expr", EXPR, "*", expr_with);
}

fn expr_with(o: Options, out: Out) -> Ended {
    let args = o.rest.strip_prefix(&["--".to_owned()]).unwrap_or(&o.rest);
    let mut r = Reader { words: args, at: 0, depth: 0 };
    let value = r.row(0)?;
    if let Some(w) = r.words.get(r.at) {
        return misuse(format!("'{w}' does not belong there"));
    }
    writeln!(out, "{value}")?;
    Ok(i32::from(!counts(&value)))
}

/// Whether a value stands for "yes".
fn counts(v: &str) -> bool {
    !v.is_empty() && number(v) != Some(0)
}

fn number(v: &str) -> Option<i64> {
    // A `+` in front is a sign for `expr`, and no part of a number.
    v.parse().ok().filter(|_| !v.starts_with('+'))
}

/// The signs between two values, from those that hold least together.
const SIGNS: [&[&str]; 6] = [&["|"], &["&"], &["=", "==", "!=", "<", "<=", ">", ">="], &["+", "-"], &["*", "/", "%"], &[":"]];

struct Reader<'a> {
    words: &'a [String],
    at: usize,
    depth: usize,
}

impl Reader<'_> {
    fn next(&mut self) -> Result<String, Stop> {
        let w = self.words.get(self.at).cloned();
        self.at += 1;
        w.map_or_else(|| misuse("something is missing at the end. Try expr --help"), Ok)
    }

    fn row(&mut self, level: usize) -> Result<String, Stop> {
        let Some(signs) = SIGNS.get(level) else { return self.one() };
        let mut a = self.row(level + 1)?;
        while let Some(sign) = self.words.get(self.at).filter(|w| signs.contains(&w.as_str())) {
            self.at += 1;
            a = joined(&a, sign, &self.row(level + 1)?)?;
        }
        Ok(a)
    }

    fn one(&mut self) -> Result<String, Stop> {
        let w = self.next()?;
        // At the end a name like `length` is only a word.
        if self.at == self.words.len() && w != "(" && w != ")" {
            return Ok(w);
        }
        match w.as_str() {
            "(" => {
                self.depth += 1;
                if self.depth > 100 {
                    return misuse("too many ( in each other");
                }
                let v = self.row(0)?;
                self.depth -= 1;
                if self.next()? != ")" { misuse("a ) is missing") } else { Ok(v) }
            }
            ")" => misuse("')' does not belong there"),
            "length" => Ok(self.one()?.chars().count().to_string()),
            "index" => {
                let (text, signs) = (self.one()?, self.one()?);
                Ok(text.chars().position(|c| signs.contains(c)).map_or(0, |i| i + 1).to_string())
            }
            "substr" => {
                let (text, from, count) = (self.one()?, self.one()?, self.one()?);
                let place = |v: &str| number(v).map_or_else(|| misuse(format!("'{v}' is no number")), Ok);
                let (from, count) = (place(&from)?, place(&count)?);
                if from < 1 || count < 1 {
                    return Ok(String::new());
                }
                Ok(text.chars().skip(from as usize - 1).take(count as usize).collect())
            }
            _ => Ok(w),
        }
    }
}

fn joined(a: &str, sign: &str, b: &str) -> Result<String, Stop> {
    let whole = |v: &str| number(v).map_or_else(|| misuse(format!("'{v}' is no whole number")), Ok);
    let truth = |t: bool| Ok(u8::from(t).to_string());
    let order = || match (number(a), number(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => a.cmp(b),
    };
    match sign {
        "|" => Ok(if counts(a) {
            a
        } else if counts(b) {
            b
        } else {
            "0"
        }
        .into()),
        "&" => Ok(if counts(a) && counts(b) { a } else { "0" }.into()),
        "=" | "==" => truth(order().is_eq()),
        "!=" => truth(order().is_ne()),
        "<" => truth(order().is_lt()),
        "<=" => truth(order().is_le()),
        ">" => truth(order().is_gt()),
        ">=" => truth(order().is_ge()),
        ":" => fits(a, b),
        _ => {
            let (a, b) = (whole(a)?, whole(b)?);
            if b == 0 && matches!(sign, "/" | "%") {
                return misuse("nothing can be divided by zero");
            }
            let r = match sign {
                "+" => a.checked_add(b),
                "-" => a.checked_sub(b),
                "*" => a.checked_mul(b),
                "/" => a.checked_div(b),
                _ => a.checked_rem(b),
            };
            r.map_or_else(|| misuse("the result is too large"), |r| Ok(r.to_string()))
        }
    }
}

/// How much of the beginning of a text fits a pattern.
fn fits(text: &str, pattern: &str) -> Result<String, Stop> {
    let re = Regex::new(pattern, false, true).or_else(|e| misuse(format!("'{pattern}': {e}")))?;
    let m = re.find(text, 0).filter(|m| m[0] == Some(0));
    Ok(match m {
        Some(m) if re.groups > 0 => m[2].zip(m[3]).map_or("", |(a, b)| &text[a..b]).into(),
        Some(m) => text[..m[1].unwrap_or(0)].chars().count().to_string(),
        None => if re.groups > 0 { "" } else { "0" }.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::tried;

    fn expr(line: &str) -> (String, i32) {
        let (out, code) = tried(&line.split(' ').collect::<Vec<_>>(), "*", expr_with);
        (out.trim_end_matches('\n').into(), code)
    }

    #[test]
    fn values_are_right() {
        for (line, want) in [
            ("1 + 2 * 3", "7"),
            ("( 1 + 2 ) * 3", "9"),
            ("7 - 2 - 1", "4"),
            ("-7 / 2", "-3"),
            ("-7 % 3", "-1"),
            ("10 > 9", "1"),
            ("b > a", "1"),
            ("01 = 1", "1"),
            ("a != a | x", "x"),
            ("3 & 4", "3"),
            ("length abcก", "4"),
            ("substr abcdef 2 3", "bcd"),
            ("index abc xcb", "2"),
            ("abc123 : [a-z]*", "3"),
            (r"v12.5 : v\([0-9]*\)", "12"),
            ("length", "length"),
            ("-- 5", "5"),
        ] {
            assert_eq!(expr(line), (want.into(), 0), "{line}");
        }
    }

    #[test]
    fn empty_and_zero_end_with_1() {
        for (line, want) in
            [("1 - 1", "0"), ("a = b", "0"), ("0 | 0", "0"), ("0 & 1", "0"), ("substr abc 9 1", ""), ("abc : b", "0"), (r"abc : \(x\)", ""), ("", "")]
        {
            assert_eq!(expr(line), (want.into(), 1), "{line}");
        }
    }

    #[test]
    fn wrong_expressions_end_with_2() {
        for line in [
            "1 +",
            "1 2",
            "( 1",
            "1 )",
            ")",
            "a + 1",
            "1 / 0",
            "5 % 0",
            "9223372036854775807 + 1",
            "-9223372036854775808 / -1",
            "1.5 + 1",
            r"a : \(",
            "substr a b c",
        ] {
            assert_eq!(expr(line).1, 2, "{line}");
        }
        assert_eq!(tried(&[], "*", expr_with).1, 2);
        assert_eq!(expr(&"( ".repeat(5000)).1, 2);
    }
}
