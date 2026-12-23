//! `bc` and `factor`.

use crate::decimal::{MOST, Num, Told};
use crate::tool::{Ended, Options, Out, Stop, each, line, run, tell};
use std::collections::HashMap;

const BC: &str = "bc [-lq] [file…]
Calculates line by line, with exact decimals of any length: + - * / % ^ ( )
  scale=20 sets how many digits / and sqrt give after the point (0, if not said)
  x=5 keeps a value, x+=1 changes it, last or . is the result before; quit ends it
  == != < <= > >= give 1 or 0      sqrt(x)  length(x)  scale(x)      \"text\" is written as it is
  ibase=16 reads and obase=2 writes numbers of another base (2 to 16, digits A to F)
  -l sets scale=20 and knows s(x) c(x) a(x) l(x) e(x): sine, cosine, arc tangent, logarithm, e^x
  Not supported: if, while, for, arrays and own functions.
Example: echo 'scale=10; 1/3' | bc";

pub fn bc() {
    run("bc", BC, "ql", |o, out| bc_with(&o, rt::pty::is_terminal(0), out));
}

fn bc_with(o: &Options, typed: bool, out: Out) -> Ended {
    let mut m = Machine::new(o.has('l'));
    let mut code = 0;
    let mut buf = Vec::new();
    // What is typed comes after the files.
    let mut names = o.rest.clone();
    if names.is_empty() || typed {
        names.push("-".into());
    }
    let read = each("bc", &names, |name, f| {
        let mut n = 0;
        while !m.quit
            && let Some(l) = line(f, &mut buf)?
        {
            n += 1;
            // A long line goes on in the next one.
            let mut l = String::from_utf8_lossy(l).trim_end_matches('\r').to_owned();
            while l.ends_with('\\') {
                l.pop();
                let Some(more) = line(f, &mut buf)? else { break };
                n += 1;
                l.push_str(String::from_utf8_lossy(more).trim_end_matches('\r'));
            }
            if let Err(e) = m.line(&l, out)? {
                out.flush()?;
                code = tell("bc", &format!("{}{n}: {e}", if name == "-" { "line ".into() } else { format!("{name}:") }), 1);
            }
        }
        Ok(())
    })?;
    Ok(code.max(read))
}

#[derive(Debug, Clone, PartialEq)]
enum Word {
    Number(String),
    Name(String),
    Text(String),
    Sign(&'static str),
}

const SIGNS: [&str; 23] = ["+=", "-=", "*=", "/=", "%=", "^=", "==", "!=", "<=", ">=", "<", ">", "=", "+", "-", "*", "/", "%", "^", "(", ")", ";", "."];

fn words(l: &str) -> Told<Vec<Word>> {
    let mut all = Vec::new();
    let mut rest = l;
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("/*") {
            rest = r.split_once("*/").ok_or("the comment does not end in this line")?.1;
            continue;
        }
        if let Some(r) = rest.strip_prefix('"') {
            let (text, after) = r.split_once('"').ok_or("the closing \" is missing")?;
            all.push(Word::Text(text.into()));
            rest = after;
            continue;
        }
        let Some(c) = rest.chars().next().filter(|c| *c != '#') else { return Ok(all) };
        let is_digit = |c: char| matches!(c, '0'..='9' | 'A'..='F');
        let part = |ok: &dyn Fn(char) -> bool| rest.find(|c| !ok(c)).unwrap_or(rest.len());
        let n = if is_digit(c) || c == '.' && rest[1..].starts_with(is_digit) {
            let n = part(&|c| is_digit(c) || c == '.');
            all.push(Word::Number(rest[..n].into()));
            n
        } else if c.is_ascii_lowercase() {
            let n = part(&|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            all.push(Word::Name(rest[..n].into()));
            n
        } else {
            let s = SIGNS.iter().find(|s| rest.starts_with(**s)).ok_or_else(|| format!("{c} is not known here"))?;
            all.push(Word::Sign(s));
            s.len()
        };
        rest = &rest[n..];
    }
}

struct Machine {
    vars: HashMap<String, Num>,
    scale: usize,
    /// The bases for reading and for writing.
    bases: (u32, u32),
    last: Num,
    library: bool,
    quit: bool,
    words: Vec<Word>,
    at: usize,
    depth: usize,
}

impl Machine {
    fn new(library: bool) -> Self {
        let scale = if library { 20 } else { 0 };
        Self { vars: HashMap::new(), scale, bases: (10, 10), last: Num::default(), library, quit: false, words: Vec::new(), at: 0, depth: 0 }
    }

    fn line(&mut self, l: &str, out: Out) -> Result<Told<()>, Stop> {
        self.words = match words(l) {
            Ok(w) => w,
            Err(e) => return Ok(Err(e)),
        };
        (self.at, self.depth) = (0, 0);
        while self.at < self.words.len() {
            if self.sign(";") {
                continue;
            }
            match &self.words[self.at] {
                Word::Name(n) if n == "quit" || n == "halt" => {
                    self.quit = true;
                    return Ok(Ok(()));
                }
                Word::Text(t) => {
                    write!(out, "{t}")?;
                    self.at += 1;
                    if self.at < self.words.len() && !self.sign(";") {
                        return Ok(Err("a ; is missing after the text".into()));
                    }
                }
                _ => match self.statement() {
                    Ok(Some(v)) => {
                        writeln!(out, "{}", v.show(self.bases.1))?;
                        self.last = v;
                    }
                    Ok(None) => {}
                    Err(e) => return Ok(Err(e)),
                },
            }
        }
        Ok(Ok(()))
    }

    /// A value that is only kept is not shown.
    fn statement(&mut self) -> Told<Option<Num>> {
        let sets = matches!(self.words.get(self.at..self.at + 2), Some([Word::Name(_), Word::Sign(s)]) if is_set(s));
        let v = self.expression()?;
        if self.at < self.words.len() && !self.sign(";") {
            return Err("this is not clear: a ; or an operator is missing".into());
        }
        Ok((!sets).then_some(v))
    }

    fn sign(&mut self, s: &str) -> bool {
        let is = matches!(self.words.get(self.at), Some(Word::Sign(w)) if *w == s);
        self.at += usize::from(is);
        is
    }

    fn one_of(&mut self, all: &[&'static str]) -> Option<&'static str> {
        all.iter().copied().find(|s| self.sign(s))
    }

    fn expression(&mut self) -> Told<Num> {
        self.depth += 1;
        if self.depth > 200 {
            return Err("too many brackets in brackets".into());
        }
        if let Some([Word::Name(n), Word::Sign(s)]) = self.words.get(self.at..self.at + 2)
            && is_set(s)
        {
            let (n, s) = (n.clone(), *s);
            self.at += 2;
            let v = self.expression()?;
            let v = if s == "=" { v } else { calculate(&s[..1], &self.get(&n)?, &v, self.scale)? };
            self.set(n, &v)?;
            self.depth -= 1;
            return Ok(v);
        }
        let mut a = self.sum()?;
        while let Some(s) = self.one_of(&["==", "!=", "<=", ">=", "<", ">"]) {
            let o = a.order(&self.sum()?)?;
            let is = match s {
                "==" => o.is_eq(),
                "!=" => o.is_ne(),
                "<=" => o.is_le(),
                ">=" => o.is_ge(),
                "<" => o.is_lt(),
                _ => o.is_gt(),
            };
            a = Num::of(usize::from(is));
        }
        self.depth -= 1;
        Ok(a)
    }

    fn sum(&mut self) -> Told<Num> {
        let mut a = self.product()?;
        while let Some(s) = self.one_of(&["+", "-"]) {
            a = calculate(s, &a, &self.product()?, self.scale)?;
        }
        Ok(a)
    }

    fn product(&mut self) -> Told<Num> {
        let mut a = self.power()?;
        while let Some(s) = self.one_of(&["*", "/", "%"]) {
            a = calculate(s, &a, &self.power()?, self.scale)?;
        }
        Ok(a)
    }

    /// From the right: 2^3^2 is 2^9. As POSIX wants it, a sign holds more: -2^2 is 4.
    fn power(&mut self) -> Told<Num> {
        let mut all = vec![self.value()?];
        while self.sign("^") {
            all.push(self.value()?);
        }
        let last = all.pop().unwrap_or_default();
        all.iter().rev().try_fold(last, |n, a| a.power(&n, self.scale))
    }

    fn value(&mut self) -> Told<Num> {
        let mut minus = false;
        while self.sign("-") {
            minus = !minus;
        }
        let v = if self.sign("(") {
            self.inside()?
        } else if self.sign(".") {
            self.last.clone()
        } else {
            let w = self.words.get(self.at).cloned().ok_or("a number is missing at the end")?;
            self.at += 1;
            match w {
                Word::Number(n) => Num::read(&n, self.bases.0)?,
                Word::Name(n) if self.sign("(") => {
                    let v = self.inside()?;
                    self.function(&n, &v)?
                }
                Word::Name(n) => self.get(&n)?,
                Word::Sign(s) => return Err(format!("{s} stands where a number is needed")),
                Word::Text(_) => return Err("a text stands where a number is needed".into()),
            }
        };
        Ok(if minus { v.negative() } else { v })
    }

    fn inside(&mut self) -> Told<Num> {
        let v = self.expression()?;
        if self.sign(")") { Ok(v) } else { Err("the closing ) is missing".into()) }
    }

    fn function(&self, name: &str, v: &Num) -> Told<Num> {
        match name {
            "sqrt" => v.square_root(self.scale),
            "scale" => Ok(Num::of(v.scale)),
            "length" => Ok(Num::of(v.length())),
            "s" | "c" | "a" | "l" | "e" if !self.library => Err(format!("{name}() needs bc -l")),
            "s" => v.sin(self.scale),
            "c" => v.cos(self.scale),
            "a" => v.atan(self.scale),
            "l" => v.ln(self.scale),
            "e" => v.exp(self.scale),
            _ => Err(format!("{name}() is not known")),
        }
    }

    /// A name that has no value yet is 0.
    fn get(&self, n: &str) -> Told<Num> {
        match n {
            "scale" => Ok(Num::of(self.scale)),
            "last" => Ok(self.last.clone()),
            "ibase" => Ok(Num::of(self.bases.0 as usize)),
            "obase" => Ok(Num::of(self.bases.1 as usize)),
            "if" | "else" | "while" | "for" | "define" | "print" | "return" | "auto" | "break" | "read" => Err(format!("{n} is not supported")),
            _ => Ok(self.vars.get(n).cloned().unwrap_or_default()),
        }
    }

    fn set(&mut self, n: String, v: &Num) -> Told<()> {
        let count = v.small().filter(|_| !v.minus);
        match n.as_str() {
            "scale" => self.scale = count.filter(|s| *s <= MOST / 2).ok_or_else(|| format!("scale goes from 0 to {}", MOST / 2))?,
            "ibase" | "obase" => {
                let base = count.filter(|b| (2..=16).contains(b)).ok_or_else(|| format!("{n} goes from 2 to 16"))? as u32;
                if n == "ibase" { self.bases.0 = base } else { self.bases.1 = base }
            }
            "last" => self.last = v.clone(),
            _ if self.vars.len() >= 10_000 => return Err("there are too many names".into()),
            _ => {
                self.get(&n)?;
                self.vars.insert(n, v.clone());
            }
        }
        Ok(())
    }
}

fn is_set(s: &str) -> bool {
    matches!(s, "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "^=")
}

fn calculate(s: &str, a: &Num, b: &Num, scale: usize) -> Told<Num> {
    match s {
        "+" => a.plus(b),
        "-" => a.less(b),
        "*" => a.times(b, scale),
        "/" => a.over(b, scale),
        "%" => a.rest(b, scale),
        _ => a.power(b, scale),
    }
}

pub fn factor() {
    run(
        "factor",
        "factor [number…]\nTakes numbers apart into primes, up to 18446744073709551615. Without numbers it reads them.\nExample: factor 360",
        "",
        factor_with,
    );
}

fn factor_with(o: Options, out: Out) -> Ended {
    let mut code = 0;
    let mut one = |s: &str, out: Out| -> Result<(), Stop> {
        match s.parse::<u64>() {
            Ok(n) => writeln!(out, "{n}:{}", primes(n).iter().map(|p| format!(" {p}")).collect::<String>())?,
            Err(_) => {
                out.flush()?;
                code = tell("factor", &format!("'{s}' is no whole number from 0 to {}", u64::MAX), 1);
            }
        }
        Ok(())
    };
    if !o.rest.is_empty() {
        o.rest.iter().try_for_each(|s| one(s, out))?;
        return Ok(code);
    }
    let mut buf = Vec::new();
    let read = each("factor", &[], |_, f| {
        while let Some(l) = line(f, &mut buf)? {
            String::from_utf8_lossy(l).split_whitespace().try_for_each(|s| one(s, out))?;
        }
        Ok(())
    })?;
    Ok(code.max(read))
}

fn times(a: u64, b: u64, n: u64) -> u64 {
    (u128::from(a) * u128::from(b) % u128::from(n)) as u64
}

/// Miller and Rabin; with these bases it is certain for 64 bits.
fn is_prime(n: u64) -> bool {
    const BASES: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];
    if n < 2 || BASES.iter().any(|p| n != *p && n.is_multiple_of(*p)) {
        return false;
    }
    let zeros = (n - 1).trailing_zeros();
    BASES.iter().filter(|b| **b != n).all(|b| {
        let (mut x, mut a, mut e) = (1, *b, (n - 1) >> zeros);
        while e > 0 {
            if e % 2 == 1 {
                x = times(x, a, n);
            }
            a = times(a, a, n);
            e /= 2;
        }
        x == 1
            || (0..zeros).any(|_| {
                let last = x;
                x = times(x, x, n);
                last == n - 1
            })
    })
}

fn primes(mut n: u64) -> Vec<u64> {
    let mut all = Vec::new();
    for p in 2..1000 {
        while n > 1 && n.is_multiple_of(p) {
            all.push(p);
            n /= p;
        }
    }
    let mut open = vec![n];
    while let Some(n) = open.pop() {
        if n < 2 {
            continue;
        }
        if is_prime(n) {
            all.push(n);
            continue;
        }
        // Pollard's rho: two walkers on a path that ends in a circle meet at a factor.
        let part = (1..).find_map(|c| {
            let step = |x| ((u128::from(times(x, x, n)) + c) % u128::from(n)) as u64;
            let (mut a, mut b, mut d) = (2, 2, 1);
            while d == 1 {
                a = step(a);
                b = step(step(b));
                d = common(a.abs_diff(b), n);
            }
            (d != n).then_some(d)
        });
        open.extend(part.map(|p| [p, n / p]).into_iter().flatten());
    }
    all.sort_unstable();
    all
}

fn common(mut a: u64, mut b: u64) -> u64 {
    while b > 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::test::{file, tried};

    fn told(text: &str, library: bool) -> String {
        let mut m = Machine::new(library);
        let mut out = Vec::new();
        for l in text.lines() {
            if let Err(e) = m.line(l, &mut out).unwrap() {
                out.extend(format!("! {e}\n").bytes());
            }
        }
        String::from_utf8(out).unwrap().trim_end().replace('\n', " ")
    }

    #[test]
    fn bc_calculates() {
        for (t, want) in [
            ("1+2*3", "7"),
            ("0.1+0.2", ".3"),
            ("(1+2)*-3", "-9"),
            ("7/2; 7%2; -7/2; -7%2", "3 1 -3 -1"),
            ("scale=20; 1/3", ".33333333333333333333"),
            ("scale=2; 10/4; 1.234*2; 7%2.5; 5.5%2", "2.50 2.468 0 0"),
            ("2^100", "1267650600228229401496703205376"),
            ("2^3^2; -2^2; 2^0; 0^0", "512 4 1 1"),
            ("scale=4; 2^-2; 1.5^2; 1.1^5", ".2500 2.25 1.6105"),
            ("scale=30; sqrt(2)", "1.414213562373095048801688724209"),
            ("sqrt(16); sqrt(17); sqrt(0)", "4 4 0"),
            ("x=5; x+=2; x; x*x", "7 49"),
            ("3>2; 3<2; 1.0==1; 1!=1", "1 0 1 0"),
            ("2+3\nlast*2\n.+1", "5 10 11"),
            ("length(123.45); scale(1.500); length(0)", "5 3 1"),
            ("1.10-1.1; 5-10; .5*.5", "0 -5 .2"),
            ("100000000000000000000-1", "99999999999999999999"),
            ("1 # x\n/* y */ 2;", "1 2"),
            ("y", "0"),
            ("1;quit;2", "1"),
            ("1^99999999999999999999; (-1)^99999999999999999999", "1 -1"),
            ("\"a b: \"; 1; \"c\"", "a b: 1 c"),
            ("obase=16; 255; 0.5; ibase; obase=2; 5", "FF .8 A 101"),
            ("ibase=16; FF; ibase=A; 10", "255 10"),
            ("ibase=2; 1.1", "1.5"),
        ] {
            assert_eq!(told(t, false), want, "{t}");
        }
    }

    #[test]
    fn bc_knows_functions() {
        for (t, want) in [
            ("e(1); e(0); e(-1)", "2.71828182845904523536 1.00000000000000000000 .36787944117144232159"),
            ("l(2); l(10); l(1); l(.5)", ".69314718055994530941 2.30258509299404568401 0 -.69314718055994530941"),
            ("a(1); 4*a(1); a(-1); a(0)", ".78539816339744830961 3.14159265358979323844 -.78539816339744830961 0"),
            ("s(1); c(1); s(0); c(0); s(-1)", ".84147098480789650665 .54030230586813971740 0 1.00000000000000000000 -.84147098480789650665"),
            ("scale=5; s(1000000); c(1000000); e(10); l(1000000)", "-.34999 .93675 22026.46579 13.81551"),
            ("scale=50; l(e(1)); a(10^30)", ".99999999999999999999999999999999999999999999999999 1.57079632679489661923132169163875144209858469968755"),
            ("e(-99999999)", "0"),
        ] {
            assert_eq!(told(t, true), want, "{t}");
        }
        assert!(told("l(0)", true).starts_with("! ") && told("e(999999)", true).starts_with("! ") && told("l(2)", false).starts_with("! "));
    }

    #[test]
    fn bc_tells_mistakes() {
        for t in [
            "1/0",
            "5%0",
            "sqrt(-1)",
            "(1",
            "1+",
            "1 2",
            "2^.5",
            "9^9^9",
            "9^99999999999",
            "scale=99999",
            "scale=-1",
            "obase=1",
            "ibase=17",
            "f(1)",
            "$",
            "1.2.3",
            "/* x",
            "\"a",
            "while(1)",
            "if=2",
            "1+\"a\"",
            "ก",
        ] {
            assert!(told(t, false).starts_with("! "), "{t}: {}", told(t, false));
        }
        assert!(told(&"(".repeat(5000), false).starts_with("! "));
        assert_eq!(told("1/0\n2", false), "! nothing can be divided by zero 2");
        let f = file("bc", "1+1\n1/0\n2+\\\n2\r\n");
        assert_eq!(tried(&[&f], "ql", |o, out| bc_with(&o, false, out)), ("2\n4\n".into(), 1));
        std::fs::remove_file(f).unwrap();
    }

    #[test]
    fn numbers_are_taken_apart() {
        assert_eq!(tried(&["12", "1", "0", "97"], "", factor_with), ("12: 2 2 3\n1:\n0:\n97: 97\n".into(), 0));
        assert_eq!((tried(&["x"], "", factor_with).1, tried(&[""], "", factor_with).1), (1, 1));
        assert_eq!(primes(u64::MAX), [3, 5, 17, 257, 641, 65537, 6_700_417]);
        assert_eq!(primes(18_446_744_073_709_551_557), [18_446_744_073_709_551_557]);
        assert_eq!(primes(4_294_967_291 * 4_294_967_291), [4_294_967_291, 4_294_967_291]);
        assert_eq!(primes(1009 * 1013), [1009, 1013]);
        assert!((0..5000).all(|n| is_prime(n) == (n > 1 && (2..n).take_while(|d| d * d <= n).all(|d| n % d > 0))));
    }
}
