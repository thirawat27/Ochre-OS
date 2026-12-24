//! What the functions and commands of the language do.

use std::cell::RefCell;
use std::rc::Rc;

use crate::run::{Memory, short};
use crate::value::{Array, Fault, Res, Text, Value, check_length, number_at, real, say, show};
use crate::words::{Command, Function};
use crate::{MAX_ELEMENTS, MAX_TEXT, System};

impl Function {
    /// Whether the user could want to stop it.
    pub fn may_wait(self) -> bool {
        matches!(self, Self::ShellText | Self::RunText | Self::HttpGet | Self::Ask | Self::InputBox | Self::ReadFile)
    }
}

/// The arguments, taken from the stack.
struct Args<'a> {
    all: std::vec::Drain<'a, Value>,
}

impl Args<'_> {
    fn next(&mut self) -> Value {
        self.all.next().unwrap_or_default()
    }

    fn num(&mut self) -> Res<f64> {
        self.next().num()
    }

    fn whole(&mut self) -> Res<i64> {
        self.next().whole()
    }

    fn text(&mut self) -> Res<Text> {
        self.next().into_text()
    }

    /// How many: never less than 0.
    fn size(&mut self) -> Res<usize> {
        let n = self.whole()?;
        usize::try_from(n).or_else(|_| say(format!("a count cannot be {n}")))
    }

    fn array(&mut self) -> Res<Rc<RefCell<Array>>> {
        match self.next() {
            Value::Array(a) => Ok(a),
            _ => say("an array is needed here"),
        }
    }

    fn words(self) -> Res<Vec<String>> {
        self.all.map(|v| Ok(v.into_text()?.str().to_owned())).collect()
    }
}

/// Puts the name of a file in front of an error.
fn of<T>(path: &Text, r: Result<T, String>) -> Res<T> {
    r.map_err(|e| Fault::Say(format!("{}: {e}", if path.str().is_empty() { "\"\"" } else { path.str() })))
}

fn truth(b: bool) -> Res<Value> {
    Ok(Value::truth(b))
}

fn number(n: usize) -> Res<Value> {
    Ok(Value::Num(n as f64))
}

impl Memory {
    pub fn function(&mut self, stack: &mut Vec<Value>, f: Function, count: u8, system: &mut dyn System) -> Res<Value> {
        let from = stack.len().saturating_sub(count.into());
        let mut a = Args { all: stack.drain(from..) };
        let real1 = |a: &mut Args, f: fn(f64) -> f64| real(f(a.num()?));
        match f {
            Function::Len => number(a.text()?.len()),
            Function::Left => {
                let (t, n) = (a.text()?, a.size()?);
                Value::text(t.part(0, n))
            }
            Function::Right => {
                let (t, n) = (a.text()?, a.size()?);
                Value::text(t.part(t.len().saturating_sub(n), n))
            }
            Function::Mid => {
                let (t, from) = (a.text()?, a.size()?);
                let n = if count > 2 { a.size()? } else { usize::MAX };
                if from == 0 {
                    return say("the first character is 1, not 0");
                }
                Value::text(t.part(from - 1, n))
            }
            Function::InStr => {
                let from = if count > 2 { a.size()?.max(1) } else { 1 };
                let (t, what) = (a.text()?, a.text()?);
                number(t.find(what.str(), from - 1).map_or(0, |i| i + 1))
            }
            Function::InStrRev => {
                let (t, what) = (a.text()?, a.text()?);
                number(t.str().rfind(what.str()).map_or(0, |b| t.place(b) + 1))
            }
            Function::Replace => {
                let (t, old, new) = (a.text()?, a.text()?, a.text()?);
                if old.str().is_empty() {
                    return Ok(Value::Text(t));
                }
                let n = t.str().matches(old.str()).count();
                check_length(t.str().len().saturating_add(n.saturating_mul(new.str().len())) - n * old.str().len())?;
                Value::text(t.str().replace(old.str(), new.str()))
            }
            Function::Upper => Value::text(a.text()?.str().to_uppercase()),
            Function::Lower => Value::text(a.text()?.str().to_lowercase()),
            Function::Trim => Value::text(a.text()?.str().trim()),
            Function::TrimLeft => Value::text(a.text()?.str().trim_start()),
            Function::TrimRight => Value::text(a.text()?.str().trim_end()),
            Function::Str => Value::text(show(a.num()?)),
            Function::Val => {
                let t = a.text()?;
                let s = t.str().trim_start();
                let based = |p: [&str; 2], radix| p.iter().find_map(|p| s.strip_prefix(p)).and_then(|h| i64::from_str_radix(h.trim_end(), radix).ok());
                let n = based(["&H", "&h"], 16).or_else(|| based(["&B", "&b"], 2)).filter(|n| (0..=1 << 53).contains(n));
                Ok(Value::Num(n.map_or_else(|| number_at(s).map_or(0.0, |n| n.0), |n| n as f64)))
            }
            Function::Chr => {
                let n = a.whole()?;
                match u32::try_from(n).ok().and_then(char::from_u32) {
                    Some(c) => Value::text(c.to_string()),
                    None => say(format!("there is no character with the code {n}")),
                }
            }
            Function::Asc => match a.text()?.str().chars().next() {
                Some(c) => Ok(Value::Num(f64::from(u32::from(c)))),
                None => say("the text is empty, so it has no first character"),
            },
            Function::Space => repeat(" ", a.size()?),
            Function::Repeat => {
                let (n, t) = (a.size()?, a.text()?);
                repeat(t.str(), n)
            }
            Function::Hex => Value::text(format!("{:X}", a.whole()?)),
            Function::Bin => Value::text(format!("{:b}", a.whole()?)),
            Function::Format => {
                let (n, form) = (a.num()?, a.text()?);
                Value::text(format(n, form.str())?)
            }
            Function::Join => {
                let (list, between) = (a.array()?, a.text()?);
                let mut all = String::new();
                for (i, v) in list.borrow().data.iter().enumerate() {
                    let v = v.clone().show()?;
                    let gap = if i > 0 { between.str() } else { "" };
                    check_length(all.len() + gap.len() + v.str().len())?;
                    all += gap;
                    all += v.str();
                }
                Value::text(all)
            }
            Function::LBound | Function::UBound => {
                let list = a.array()?;
                let d = if count > 1 { a.size()? } else { 1 };
                let list = list.borrow();
                let Some((low, n)) = d.checked_sub(1).and_then(|d| list.dims.get(d)) else {
                    return if list.dims.is_empty() {
                        say("the array has no size yet: write DIM first")
                    } else {
                        say(format!("the array has no dimension {d}"))
                    };
                };
                Ok(Value::Num(if f == Function::LBound { *low } else { low + *n as i64 - 1 } as f64))
            }
            Function::Abs => real1(&mut a, f64::abs),
            Function::Int => real1(&mut a, f64::floor),
            Function::Fix => real1(&mut a, f64::trunc),
            Function::Round => {
                let n = a.num()?;
                let digits = if count > 1 { a.whole()? } else { 0 };
                if !(-15..=15).contains(&digits) {
                    return say("ROUND takes from -15 to 15 digits");
                }
                let by = 10f64.powi(digits.unsigned_abs() as i32);
                let rounded = if digits < 0 { (n / by).round() * by } else { (n * by).round() / by };
                // One that large has no digits to round.
                Ok(Value::Num(if rounded.is_finite() { rounded } else { n }))
            }
            Function::Sgn => real1(&mut a, |n| if n == 0.0 { 0.0 } else { n.signum() }),
            Function::Sqr => {
                let n = a.num()?;
                if n < 0.0 { say("a number below 0 has no square root") } else { real(n.sqrt()) }
            }
            Function::Sin => real1(&mut a, f64::sin),
            Function::Cos => real1(&mut a, f64::cos),
            Function::Tan => real1(&mut a, f64::tan),
            Function::Atn => real1(&mut a, f64::atan),
            Function::Exp => real1(&mut a, f64::exp),
            Function::Log => {
                let n = a.num()?;
                if n <= 0.0 { say("LOG needs a number above 0") } else { real(n.ln()) }
            }
            Function::Min | Function::Max => {
                let mut best = a.num()?;
                for v in a.all {
                    let n = v.num()?;
                    best = if f == Function::Min { best.min(n) } else { best.max(n) };
                }
                Ok(Value::Num(best))
            }
            Function::Rnd => {
                let seed = self.random.get_or_insert_with(|| system.random());
                *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut x = *seed;
                x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                Ok(Value::Num(((x ^ (x >> 31)) >> 11) as f64 / (1u64 << 53) as f64))
            }
            Function::Pi => Ok(Value::Num(std::f64::consts::PI)),
            Function::True => truth(true),
            Function::False => truth(false),
            Function::Command => Value::text(self.args.get(1..).unwrap_or_default().join(" ")),
            Function::Arg => {
                let n = a.size()?;
                Value::text(self.args.get(n).map_or("", String::as_str))
            }
            Function::ArgCount => number(self.args.len().saturating_sub(1)),
            Function::Environ => Value::text(system.env(a.text()?.str()).unwrap_or_default()),
            Function::ShellText => {
                let line = a.text()?;
                self.kept(system.shell(line.str(), Some(MAX_TEXT)))
            }
            Function::RunText => {
                let words = a.words()?;
                self.kept(system.run(&words, Some(MAX_TEXT)))
            }
            Function::Status => Ok(Value::Num(f64::from(self.status))),
            Function::ReadFile => {
                let path = a.text()?;
                Value::text(of(&path, system.read_file(path.str(), MAX_TEXT))?)
            }
            Function::Eof => truth(self.files.is_over(a.whole()?)?),
            Function::FreeFile => Ok(Value::Num(self.files.free() as f64)),
            Function::Exists => truth(system.look(a.text()?.str()).is_some()),
            Function::IsDir => truth(system.look(a.text()?.str()).is_some_and(|l| l.0)),
            Function::FileLen => {
                let path = a.text()?;
                let (_, size) = of(&path, system.look(path.str()).ok_or_else(|| NOT_THERE.into()))?;
                Ok(Value::Num(size as f64))
            }
            Function::Dir => {
                if count > 0 {
                    let pattern = a.text()?;
                    self.names = names(pattern.str(), system)?.into();
                }
                Value::text(self.names.pop_front().unwrap_or_default())
            }
            Function::CurDir => Value::text(system.curdir()),
            Function::Date => {
                let t = system.now();
                Value::text(format!("{:04}-{:02}-{:02}", t.year, t.month, t.day))
            }
            Function::Time => {
                let t = system.now();
                Value::text(format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second))
            }
            Function::Timer => {
                let t = system.now();
                Ok(Value::Num(f64::from((t.hour * 60 + t.minute) * 60 + t.second) + f64::from(t.milli) / 1000.0))
            }
            Function::HttpGet => {
                let url = a.text()?;
                Value::text(of(&url, system.http_get(url.str(), MAX_TEXT))?)
            }
            Function::Ask => {
                let (text, title) = (a.text()?, a.text()?);
                truth(system.ask(text.str(), title.str())?)
            }
            Function::InputBox => {
                let (text, title, usual) = (a.text()?, a.text()?, a.text()?);
                Value::text(system.ask_text(text.str(), title.str(), usual.str())?.unwrap_or_default())
            }
            Function::ErrText => Value::text(self.error.as_str()),
            Function::ErrLine => Ok(Value::Num(self.error_line.into())),
        }
    }

    /// What a program wrote. The end of its last line is not a part of that.
    fn kept(&mut self, r: Result<(i32, String), String>) -> Res<Value> {
        let (status, text) = r?;
        self.status = status;
        Value::text(text.trim_end_matches(['\n', '\r']))
    }

    pub fn command(&mut self, stack: &mut Vec<Value>, c: Command, count: u8, system: &mut dyn System) -> Res<()> {
        let from = stack.len().saturating_sub(count.into());
        let mut a = Args { all: stack.drain(from..) };
        match c {
            Command::Shell => {
                let line = a.text()?;
                self.status = system.shell(line.str(), None)?.0;
                self.column = 0;
            }
            Command::Run => {
                self.status = system.run(&a.words()?, None)?.0;
                self.column = 0;
            }
            Command::WriteFile | Command::AppendFile => {
                let (path, text) = (a.text()?, a.text()?);
                of(&path, system.write_file(path.str(), text.str(), c == Command::AppendFile))?;
            }
            Command::Copy | Command::Move => {
                let (from, to) = (a.text()?, a.text()?);
                let Some((is_dir, _)) = system.look(from.str()) else { return of(&from, Err(NOT_THERE.into())) };
                if is_dir && c == Command::Copy {
                    return of(&from, Err("COPY works with files, and this is a folder".into()));
                }
                // Into a folder it keeps its name.
                let into = system.look(to.str()).is_some_and(|l| l.0);
                let name = from.str().trim_end_matches('/').rsplit('/').next().unwrap_or_default();
                let to = if into { Text::new(format!("{}/{name}", to.str().trim_end_matches('/')))? } else { to };
                of(&to, if c == Command::Copy { system.copy(from.str(), to.str()) } else { system.rename(from.str(), to.str()) })?;
            }
            Command::Delete => {
                let path = a.text()?;
                match system.look(path.str()) {
                    None => return of(&path, Err(NOT_THERE.into())),
                    Some((true, _)) => return of(&path, Err("DELETE works with files, and this is a folder; RMDIR removes an empty one".into())),
                    _ => of(&path, system.delete(path.str()))?,
                }
            }
            Command::MkDir => {
                let path = a.text()?;
                of(&path, system.mkdir(path.str()))?;
            }
            Command::RmDir => {
                let path = a.text()?;
                of(&path, system.rmdir(path.str()))?;
            }
            Command::ChDir => {
                let path = a.text()?;
                of(&path, system.chdir(path.str()))?;
            }
            Command::SetEnv => {
                let (name, value) = (a.text()?, a.text()?);
                of(&name, system.set_env(name.str(), value.str()))?;
            }
            Command::Sleep => {
                let n = a.num()?;
                if n < 0.0 {
                    return say("SLEEP cannot go back in time");
                }
                system.sleep(n);
            }
            Command::Notify => {
                let (title, text) = (a.text()?, a.text()?);
                system.notify(title.str(), text.str())?;
            }
            Command::MsgBox => {
                let (text, title) = (a.text()?, a.text()?);
                system.message(text.str(), title.str())?;
            }
            Command::Randomize => self.random = Some(if count > 0 { a.num()?.to_bits() } else { system.random() }),
            Command::Cls => {
                self.column = 0;
                if system.is_terminal() {
                    system.print("\x1b[H\x1b[2J")?;
                }
            }
            Command::Color => {
                let ink = a.whole()?;
                let mut codes = String::from("\x1b[0");
                let ground = if count > 1 { a.whole()? } else { -1 };
                for (n, code) in [(ink, 38), (ground, 48)] {
                    match n {
                        -1 => {}
                        0..=15 => codes += &format!(";{code};5;{n}"),
                        _ => return say("a color goes from 0 to 15, or is -1"),
                    }
                }
                if system.is_terminal() {
                    system.print(&(codes + "m"))?;
                }
            }
            Command::Locate => {
                let (row, column) = (a.whole()?, a.whole()?);
                if !(1..=1000).contains(&row) || !(1..=1000).contains(&column) {
                    return say("rows and columns begin with 1");
                }
                self.column = column as usize - 1;
                if system.is_terminal() {
                    system.print(&format!("\x1b[{row};{column}H"))?;
                }
            }
            Command::Error => return say(a.text()?.str()),
            Command::Split => {
                let (text, between, list) = (a.text()?, a.text()?, a.array()?);
                let is_text = list.borrow().is_text;
                if !is_text {
                    return say("SPLIT needs an array of texts");
                }
                let parts: Vec<Value> = match (text.str(), between.str()) {
                    ("", _) => Vec::new(),
                    (t, "") => limited(t.split_inclusive(|_| true))?,
                    (t, b) => limited(t.split(b))?,
                };
                *list.borrow_mut() = Array::list(true, parts)?;
            }
            Command::Sort => {
                let list = a.array()?;
                let mut list = list.borrow_mut();
                if list.dims.len() > 1 {
                    return say("SORT works with one dimension");
                }
                let is_text = list.is_text;
                let text = |v: &Value| if let Value::Text(t) = v { t.clone() } else { Text::EMPTY };
                let num = |v: &Value| v.num().unwrap_or(0.0);
                list.data.sort_by(|a, b| if is_text { text(a).str().cmp(text(b).str()) } else { num(a).total_cmp(&num(b)) });
            }
        }
        Ok(())
    }
}

const NOT_THERE: &str = "it is not there";

fn limited<'a>(parts: impl Iterator<Item = &'a str>) -> Res<Vec<Value>> {
    let mut all = Vec::new();
    for p in parts {
        if all.len() >= MAX_ELEMENTS {
            return say(format!("the text has too many parts (more than {MAX_ELEMENTS})"));
        }
        all.push(Value::text(p)?);
    }
    Ok(all)
}

fn repeat(s: &str, n: usize) -> Res<Value> {
    check_length(s.len().saturating_mul(n))?;
    Value::text(s.repeat(n))
}

/// The names that fit to `folder/pattern`, in order. A folder alone means everything in it.
fn names(path: &str, system: &mut dyn System) -> Res<Vec<String>> {
    let is_dir = !path.is_empty() && system.look(path).is_some_and(|l| l.0);
    let (folder, pattern) = if is_dir { (path, "*") } else { path.rsplit_once('/').map_or((".", path), |(f, p)| (if f.is_empty() { "/" } else { f }, p)) };
    let pattern = if pattern.is_empty() { "*" } else { pattern };
    let mut all = system.list(folder).map_err(|e| Fault::Say(format!("{folder}: {e}")))?;
    all.retain(|n| fits(n, pattern) && (pattern.starts_with('.') || !n.starts_with('.')));
    all.sort();
    Ok(all)
}

/// Whether a name fits to a pattern with `*` and `?`.
fn fits(name: &str, pattern: &str) -> bool {
    let (name, pattern): (Vec<char>, Vec<char>) = (name.chars().collect(), pattern.chars().collect());
    let (mut n, mut p) = (0, 0);
    // The last `*`, and how much of the name it took.
    let mut star = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(c) if *c == '?' || *c == name[n] => (n, p) = (n + 1, p + 1),
            _ => {
                let Some((s, taken)) = star else { return false };
                star = Some((s, taken + 1));
                (n, p) = (taken + 1, s + 1);
            }
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// A number in a form like `#,##0.00`; what stands around that is kept.
fn format(n: f64, form: &str) -> Res<String> {
    let is_form = |c: char| matches!(c, '#' | '0' | ',' | '.');
    let (Some(a), Some(b)) = (form.find(['#', '0']), form.rfind(['#', '0'])) else {
        return say(format!("\"{}\" is no form for a number, such as \"0.00\" or \"#,##0\"", short(form)));
    };
    // A point may stand in front of the first digit.
    let a = if form[..a].ends_with('.') { a - 1 } else { a };
    let middle = &form[a..=b];
    let (whole, part) = middle.split_once('.').unwrap_or((middle, ""));
    if !middle.chars().all(is_form) || part.contains(['.', ',']) || part.len() > 15 || whole.len() > 100 {
        return say(format!("\"{}\" is no form for a number, such as \"0.00\" or \"#,##0\"", short(form)));
    }
    let text = format!("{:.*}", part.len(), n.abs());
    let (digits, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut fraction = fraction.to_owned();
    while fraction.len() > part.trim_end_matches('#').len() && fraction.ends_with('0') {
        fraction.pop();
    }
    let least = whole.matches('0').count();
    let digits = if digits == "0" && least == 0 { "" } else { digits };
    let digits = format!("{}{digits}", "0".repeat(least.saturating_sub(digits.len())));
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if whole.contains(',') && i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let is_zero = !grouped.contains(|c: char| c.is_ascii_digit() && c != '0') && !fraction.contains(|c: char| c != '0');
    let sign = if n < 0.0 && !is_zero { "-" } else { "" };
    let point = if fraction.is_empty() { "" } else { "." };
    Ok(format!("{sign}{}{grouped}{point}{fraction}{}", &form[..a], &form[b + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_take_a_form() {
        let all = [
            (1234567.891, "#,##0.00", "1,234,567.89"),
            (5.0, "000", "005"),
            (0.5, "0.##", "0.5"),
            (2.0, "0.##", "2"),
            (-3.456, "0.0", "-3.5"),
            (-0.01, "0.0", "0.0"),
            (12.0, "THB #,##0.- only", "THB 12.- only"),
            (0.25, ".00", ".25"),
            (999.0, "#,###", "999"),
        ];
        for (n, form, want) in all {
            assert_eq!(format(n, form).unwrap(), want, "{form}");
        }
        assert!(["", "abc", "0.0.0", "0x0"].iter().all(|f| format(1.0, f).is_err()));
    }

    #[test]
    fn names_fit_to_patterns() {
        for (name, pattern) in [("a.txt", "*.txt"), ("a.txt", "?.t*t"), ("", "*"), ("กข", "?ข"), ("aXbXc", "a*X*c"), ("aaab", "*ab")] {
            assert!(fits(name, pattern), "{name} {pattern}");
        }
        for (name, pattern) in [("a.txt", "*.md"), ("ab", "a"), ("a", "ab"), ("", "?"), ("abc", "*b")] {
            assert!(!fits(name, pattern), "{name} {pattern}");
        }
    }
}
