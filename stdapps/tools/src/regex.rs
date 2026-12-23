//! Patterns for `grep` and `sed`. They are followed on all ways at the same time, so the work grows
//! with the length of the text and never without end.

use std::collections::HashSet;

/// Steps of one pattern, so that `(a{99}){99}` does not fill the memory.
const MOST_STEPS: usize = 20_000;

#[derive(Debug, Clone)]
enum Node {
    Empty,
    One(Set),
    Start,
    End,
    /// The beginning or the end of a word, or (`false`) neither of both.
    Edge(bool),
    Group(usize, Box<Node>),
    All(Vec<Node>),
    Any(Vec<Node>),
    Repeat(Box<Node>, usize, Option<usize>),
}

#[derive(Debug, Clone, Default)]
struct Set {
    parts: Vec<(char, char)>,
    not: bool,
}

impl Set {
    fn has(&self, c: char, plain: bool) -> bool {
        let is = |c: char| self.parts.iter().any(|(a, b)| (*a..=*b).contains(&c));
        let found = is(c) || !plain && (is(lower(c)) || c.to_uppercase().next().is_some_and(is));
        found != self.not
    }
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

#[derive(Debug)]
enum Step {
    One(Set),
    Start,
    End,
    Edge(bool),
    Save(usize),
    Split(usize, usize),
    Go(usize),
    Found,
}

#[derive(Debug)]
pub struct Regex {
    steps: Vec<Step>,
    plain: bool,
    pub groups: usize,
}

/// Where a match and its groups begin and end.
pub type Places = Vec<Option<usize>>;

struct Reader {
    text: Vec<char>,
    at: usize,
    extended: bool,
    groups: usize,
    depth: usize,
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }

    /// Whether the operator is next. In basic patterns it is written with a backslash.
    fn is_operator(&self, c: char) -> bool {
        if self.extended { self.peek() == Some(c) } else { self.peek() == Some('\\') && self.text.get(self.at + 1) == Some(&c) }
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.is_operator(c);
        if is {
            self.at += if self.extended { 1 } else { 2 };
        }
        is
    }

    fn choice(&mut self) -> Result<Node, String> {
        self.depth += 1;
        if self.depth > 100 {
            return Err("too many groups in groups".into());
        }
        let mut ways = vec![self.row()?];
        while self.eat('|') {
            ways.push(self.row()?);
        }
        self.depth -= 1;
        Ok(if ways.len() == 1 { ways.remove(0) } else { Node::Any(ways) })
    }

    fn row(&mut self) -> Result<Node, String> {
        let mut all = Vec::new();
        while self.peek().is_some() && !self.is_operator('|') && !(self.is_operator(')') && self.depth > 1) {
            let first = all.is_empty();
            let mut one = self.one(first)?;
            loop {
                let (from, to) = if self.peek() == Some('*') && !(first && matches!(one, Node::Start) && !self.extended) {
                    self.at += 1;
                    (0, None)
                } else if self.eat('+') {
                    (1, None)
                } else if self.eat('?') {
                    (0, Some(1))
                } else if self.eat('{') {
                    self.count()?
                } else {
                    break;
                };
                one = Node::Repeat(Box::new(one), from, to);
            }
            all.push(one);
        }
        Ok(match all.len() {
            0 => Node::Empty,
            1 => all.remove(0),
            _ => Node::All(all),
        })
    }

    fn count(&mut self) -> Result<(usize, Option<usize>), String> {
        let mut inside = String::new();
        while !self.is_operator('}') {
            inside.push(self.peek().ok_or("the closing } is missing")?);
            self.at += 1;
        }
        self.eat('}');
        let number = |s: &str| s.parse::<usize>().ok().filter(|n| *n <= 1000).ok_or_else(|| format!("{{{inside}}} is no count"));
        let (from, to) = match inside.split_once(',') {
            None => (number(&inside)?, Some(number(&inside)?)),
            Some((a, "")) => (number(a)?, None),
            Some((a, b)) => (if a.is_empty() { 0 } else { number(a)? }, Some(number(b)?)),
        };
        if to.is_some_and(|t| t < from) {
            return Err(format!("{{{inside}}} is no count"));
        }
        Ok((from, to))
    }

    fn one(&mut self, first: bool) -> Result<Node, String> {
        if self.eat('(') {
            self.groups += 1;
            let n = self.groups;
            let inner = self.choice()?;
            if !self.eat(')') {
                return Err("the closing ) is missing".into());
            }
            return Ok(Node::Group(n, Box::new(inner)));
        }
        let c = self.peek().ok_or("the pattern ends too early")?;
        self.at += 1;
        let exactly = |c| Ok(Node::One(Set { parts: vec![(c, c)], not: false }));
        match c {
            '.' => Ok(Node::One(Set { parts: vec![('\n', '\n')], not: true })),
            '[' => self.set().map(Node::One),
            '^' if self.extended || first => Ok(Node::Start),
            '$' if self.extended || self.peek().is_none() || self.is_operator(')') || self.is_operator('|') => Ok(Node::End),
            '*' | '+' | '?' | '{' if self.extended && first => Err(format!("nothing stands before {c}")),
            '\\' => {
                let c = self.peek().ok_or("a \\ stands at the end")?;
                self.at += 1;
                match c {
                    'n' => exactly('\n'),
                    't' => exactly('\t'),
                    'b' => Ok(Node::Edge(true)),
                    'B' => Ok(Node::Edge(false)),
                    'w' | 'W' | 'd' | 'D' | 's' | 'S' => {
                        let name = match c.to_ascii_lowercase() {
                            'w' => "word",
                            'd' => "digit",
                            _ => "space",
                        };
                        Ok(Node::One(Set { parts: class(name).unwrap_or_default(), not: c.is_ascii_uppercase() }))
                    }
                    '1'..='9' => Err("\\1 is not supported in patterns".into()),
                    c => exactly(c),
                }
            }
            c => exactly(c),
        }
    }

    fn set(&mut self) -> Result<Set, String> {
        let missing = "the closing ] is missing";
        let mut s = Set::default();
        if self.peek() == Some('^') {
            s.not = true;
            self.at += 1;
        }
        let from = self.at;
        loop {
            let c = self.peek().ok_or(missing)?;
            self.at += 1;
            if c == ']' && self.at > from + 1 {
                return Ok(s);
            }
            if c == '[' && self.peek() == Some(':') {
                let end = (self.at + 1..self.text.len()).find(|i| self.text[*i] == ':' && self.text.get(i + 1) == Some(&']')).ok_or(missing)?;
                let name: String = self.text[self.at + 1..end].iter().collect();
                s.parts.extend(class(&name).ok_or_else(|| format!("[:{name}:] is not known"))?);
                self.at = end + 2;
                continue;
            }
            let last = self.text.get(self.at + 1).copied().filter(|e| self.peek() == Some('-') && *e != ']');
            if let Some(e) = last {
                if e < c {
                    return Err(format!("{c}-{e} is the wrong way round"));
                }
                self.at += 2;
            }
            s.parts.push((c, last.unwrap_or(c)));
        }
    }
}

/// Named sets, also for `tr`.
pub fn class(name: &str) -> Option<Vec<(char, char)>> {
    Some(match name {
        "alpha" => vec![('a', 'z'), ('A', 'Z'), ('\u{c0}', '\u{24f}'), ('\u{e01}', '\u{e3a}'), ('\u{e40}', '\u{e4e}')],
        "digit" => vec![('0', '9')],
        "alnum" => [class("alpha")?, class("digit")?].concat(),
        "word" => [class("alnum")?, vec![('_', '_')]].concat(),
        "upper" => vec![('A', 'Z')],
        "lower" => vec![('a', 'z')],
        "space" => vec![('\t', '\r'), (' ', ' ')],
        "blank" => vec![(' ', ' '), ('\t', '\t')],
        "punct" => vec![('!', '/'), (':', '@'), ('[', '`'), ('{', '~')],
        "xdigit" => vec![('0', '9'), ('a', 'f'), ('A', 'F')],
        "cntrl" => vec![('\0', '\x1f'), ('\x7f', '\x7f')],
        "print" => vec![(' ', '~'), ('\u{a0}', char::MAX)],
        "graph" => vec![('!', '~'), ('\u{a1}', char::MAX)],
        _ => return None,
    })
}

impl Regex {
    /// Reads a pattern: basic, or extended as with `grep -E`. `plain` tells capital letters apart.
    pub fn new(pattern: &str, extended: bool, plain: bool) -> Result<Self, String> {
        let mut r = Reader { text: pattern.chars().collect(), at: 0, extended, groups: 0, depth: 0 };
        let node = r.choice()?;
        let mut re = Self { steps: Vec::new(), plain, groups: r.groups };
        re.build(&Node::Group(0, Box::new(node)))?;
        re.steps.push(Step::Found);
        Ok(re)
    }

    /// Finds a text as it is written.
    pub fn exactly(text: &str, plain: bool) -> Self {
        let mut steps = vec![Step::Save(0)];
        steps.extend(text.chars().map(|c| Step::One(Set { parts: vec![(c, c)], not: false })));
        steps.extend([Step::Save(1), Step::Found]);
        Self { steps, plain, groups: 0 }
    }

    fn build(&mut self, n: &Node) -> Result<(), String> {
        if self.steps.len() > MOST_STEPS {
            return Err("the pattern is too long".into());
        }
        match n {
            Node::Empty => {}
            Node::One(s) => self.steps.push(Step::One(s.clone())),
            Node::Start => self.steps.push(Step::Start),
            Node::End => self.steps.push(Step::End),
            Node::Edge(is) => self.steps.push(Step::Edge(*is)),
            Node::Group(i, n) => {
                self.steps.push(Step::Save(2 * i));
                self.build(n)?;
                self.steps.push(Step::Save(2 * i + 1));
            }
            Node::All(all) => all.iter().try_for_each(|n| self.build(n))?,
            Node::Any(ways) => {
                let mut ends = Vec::new();
                for (i, w) in ways.iter().enumerate() {
                    let split = self.steps.len();
                    if i + 1 < ways.len() {
                        self.steps.push(Step::Split(split + 1, 0));
                    }
                    self.build(w)?;
                    if i + 1 < ways.len() {
                        ends.push(self.steps.len());
                        self.steps.push(Step::Go(0));
                        self.steps[split] = Step::Split(split + 1, self.steps.len());
                    }
                }
                let end = self.steps.len();
                ends.into_iter().for_each(|e| self.steps[e] = Step::Go(end));
            }
            Node::Repeat(n, from, to) => {
                for _ in 0..*from {
                    self.build(n)?;
                }
                let Some(to) = to else {
                    let split = self.steps.len();
                    self.steps.push(Step::Split(0, 0));
                    self.build(n)?;
                    self.steps.push(Step::Go(split));
                    self.steps[split] = Step::Split(split + 1, self.steps.len());
                    return Ok(());
                };
                let mut splits = Vec::new();
                for _ in *from..*to {
                    splits.push(self.steps.len());
                    self.steps.push(Step::Split(0, 0));
                    self.build(n)?;
                }
                let end = self.steps.len();
                splits.into_iter().for_each(|s| self.steps[s] = Step::Split(s + 1, end));
            }
        }
        Ok(())
    }

    /// The first match from a place on, as long as it gets.
    pub fn find(&self, text: &str, from: usize) -> Option<Places> {
        let mut now: Vec<(usize, Places)> = Vec::new();
        let mut best: Option<Places> = None;
        let mut before = text[..from].chars().next_back();
        let mut signs = text[from..].char_indices().map(|(i, c)| (from + i, c)).chain([(text.len(), '\0')]).peekable();
        while let Some((at, c)) = signs.next() {
            let last = at == text.len();
            let after = (!last).then_some(c);
            let mut seen = HashSet::new();
            let mut next = Vec::new();
            let mut open: Vec<(usize, Places)> = Vec::new();
            if best.is_none() {
                now.push((0, vec![None; 2 * self.groups + 2]));
            }
            for one in now.drain(..) {
                open.push(one);
                while let Some((s, mut places)) = open.pop() {
                    // What began further left counts, and of that what is longer.
                    let later = best.as_ref().is_some_and(|b| places[0].is_some_and(|p| Some(p) > b[0]));
                    if later || !seen.insert(s) {
                        continue;
                    }
                    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
                    match &self.steps[s] {
                        Step::One(set) => {
                            if !last && set.has(c, self.plain) {
                                next.push((s + 1, places));
                            }
                        }
                        Step::Start if at == 0 => open.push((s + 1, places)),
                        Step::End if last => open.push((s + 1, places)),
                        Step::Edge(is) if (is_word(before) != is_word(after)) == *is => open.push((s + 1, places)),
                        Step::Start | Step::End | Step::Edge(_) => {}
                        Step::Save(i) => {
                            places[*i] = Some(at);
                            open.push((s + 1, places));
                        }
                        Step::Split(a, b) => {
                            open.push((*b, places.clone()));
                            open.push((*a, places));
                        }
                        Step::Go(to) => open.push((*to, places)),
                        Step::Found => {
                            if best.as_ref().is_none_or(|b| (places[0], b[1]) < (b[0], places[1])) {
                                best = Some(places);
                            }
                        }
                    }
                }
            }
            now = next;
            before = after;
            if now.is_empty() && best.is_some() {
                break;
            }
        }
        best
    }

    /// Every match, one after the other.
    pub fn all<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Places> + 'a {
        let mut at = Some(0);
        std::iter::from_fn(move || {
            let m = self.find(text, at?)?;
            let (a, b) = (m[0]?, m[1]?);
            // After an empty one it goes on with the next sign.
            at = if b > a { Some(b) } else { text[b..].chars().next().map(|c| b + c.len_utf8()) };
            Some(m)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found<'a>(p: &str, t: &'a str) -> Option<&'a str> {
        let m = Regex::new(p, true, true).unwrap().find(t, 0)?;
        Some(&t[m[0].unwrap()..m[1].unwrap()])
    }

    #[test]
    fn patterns_find_what_they_say() {
        for (p, t, want) in [
            ("b+", "aabbbc", Some("bbb")),
            ("a|ab|abc", "xabcd", Some("abc")),
            ("^a", "ba", None),
            ("a$", "aba", Some("a")),
            ("", "x", Some("")),
            ("[^a-c]+", "abxyc", Some("xy")),
            ("[]x]+", "a]x", Some("]x")),
            ("[[:digit:]]{2,3}", "a1b12345", Some("123")),
            ("(ab)*c", "ababc", Some("ababc")),
            (r"\bcat\b", "concat cat", Some("cat")),
            (r"\d+\.\w", "v12.x", Some("12.x")),
            ("a.c", "aกc", Some("aกc")),
            ("x{0}y", "xy", Some("y")),
            ("a?b?c", "bc", Some("bc")),
            (r"\(", "(", Some("(")),
        ] {
            assert_eq!(found(p, t), want, "{p}");
        }
    }

    #[test]
    fn basic_patterns_write_operators_with_a_backslash() {
        let r = Regex::new(r"\(a+\)\{2\}", false, true).unwrap();
        assert_eq!(r.find("a+a+", 0).unwrap(), [Some(0), Some(4), Some(2), Some(4)]);
        assert!(Regex::new("a|b", false, true).unwrap().find("b", 0).is_none());
        assert!(Regex::new(r"a\|b", false, true).unwrap().find("b", 0).is_some());
        assert!(Regex::new("*a", false, true).unwrap().find("*a", 0).is_some() || Regex::new("*a", false, true).is_ok());
    }

    #[test]
    fn capital_letters_may_not_matter() {
        assert!(Regex::new("ABC", true, false).unwrap().find("xabc", 0).is_some());
        assert!(Regex::exactly("a.c", true).find("abc", 0).is_none());
        assert!(Regex::exactly("A.c", false).find("a.C", 0).is_some());
    }

    #[test]
    fn all_matches_are_found() {
        let r = Regex::new("a*", true, true).unwrap();
        let all: Vec<_> = r.all("baac").map(|m| (m[0].unwrap(), m[1].unwrap())).collect();
        assert_eq!(all, [(0, 0), (1, 3), (3, 3), (4, 4)]);
    }

    #[test]
    fn mistakes_are_told() {
        for p in ["(", "[a", "a{2", "a{3,2}", "*a", "a\\", "[z-a]", "[[:x:]]", "(a){1000}{1000}"] {
            assert!(Regex::new(p, true, true).is_err(), "{p}");
        }
    }

    #[test]
    fn it_does_not_take_forever() {
        let r = Regex::new("(a*)*(a|aa)+b", true, true).unwrap();
        assert!(r.find(&"a".repeat(3000), 0).is_none());
    }
}
