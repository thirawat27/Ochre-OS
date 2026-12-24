//! The language of the command line: reading it, and filling in variables, `~` and patterns.
//!
//! A line becomes tokens, then steps of pipelines. What a variable or a pattern stands for is
//! never read as language again, so a file named `a; rm b` is only ever a name.

use std::collections::BTreeMap;

/// What is wrong with a line, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bad(pub String);

fn bad<T>(text: impl Into<String>) -> Result<T, Bad> {
    Err(Bad(text.into()))
}

/// A line that names more files than this is a mistake.
const MAX_MATCHES: usize = 10_000;
/// Aliases that stand for each other several times over grow without end.
const MAX_TOKENS: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text { text: String, quoted: bool },
    Var { name: String, quoted: bool },
}

/// A word as written: joined pieces.
pub type Word = Vec<Piece>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Read,
    Write,
    Append,
    /// To where this other stream goes, `2>&1`.
    Same(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    pub fd: u8,
    pub how: How,
    /// Empty for [`How::Same`].
    pub target: Word,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Command {
    pub sets: Vec<(String, Word)>,
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Always,
    /// After `&&`.
    Worked,
    /// After `||`.
    Failed,
}

/// Commands joined with `|`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub when: When,
    pub commands: Vec<Command>,
    /// Ended with `&`: nobody waits for it.
    pub background: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(Word),
    Redirect(u8, How),
    Pipe,
    And,
    Or,
    /// `;` or a new line.
    End,
    Background,
}

impl Token {
    fn sign(&self) -> &'static str {
        match self {
            Token::Word(_) => "word",
            Token::Redirect(_, How::Read) => "<",
            Token::Redirect(_, How::Write | How::Same(_)) => ">",
            Token::Redirect(_, How::Append) => ">>",
            Token::Pipe => "|",
            Token::And => "&&",
            Token::Or => "||",
            Token::End => ";",
            Token::Background => "&",
        }
    }
}

fn is_name(c: char, first: bool) -> bool {
    c == '_' || c.is_ascii_alphabetic() || (!first && c.is_ascii_digit())
}

/// Whether variables and aliases may be called this.
pub fn is_name_of_variable(s: &str) -> bool {
    !s.is_empty() && s.chars().enumerate().all(|(i, c)| is_name(c, i == 0))
}

struct Lexer<'a> {
    rest: std::iter::Peekable<std::str::CharIndices<'a>>,
    len: usize,
    tokens: Vec<Token>,
    word: Option<Word>,
    /// Where the last word began.
    start: usize,
    /// The quote that was open when the line ended.
    open: Option<char>,
}

impl<'a> Lexer<'a> {
    fn new(line: &'a str) -> Self {
        Self { rest: line.char_indices().peekable(), len: line.len(), tokens: Vec::new(), word: None, start: 0, open: None }
    }

    fn next(&mut self) -> Option<char> {
        self.rest.next().map(|c| c.1)
    }

    fn peek(&mut self) -> Option<char> {
        self.rest.peek().map(|c| c.1)
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.peek() == Some(c);
        if is {
            self.next();
        }
        is
    }

    fn text(&mut self, c: char, quoted: bool) {
        let word = self.word.get_or_insert_default();
        match word.last_mut() {
            Some(Piece::Text { text, quoted: q }) if *q == quoted => text.push(c),
            _ => word.push(Piece::Text { text: c.into(), quoted }),
        }
    }

    fn end_word(&mut self) {
        if let Some(w) = self.word.take() {
            self.tokens.push(Token::Word(w));
        }
    }

    fn sign(&mut self, t: Token) {
        self.end_word();
        self.tokens.push(t);
    }

    fn run(&mut self) -> Result<(), Bad> {
        while let Some(&(at, c)) = self.rest.peek() {
            if self.word.is_none() {
                self.start = at;
            }
            self.next();
            match c {
                '\n' => self.sign(Token::End),
                c if c.is_whitespace() => self.end_word(),
                '\'' => self.single()?,
                '"' => self.double()?,
                '\\' => match self.next() {
                    // A backslash at the end of a line joins it with the next one.
                    Some('\n') => {}
                    Some(c) => self.text(c, true),
                    None => self.text('\\', true),
                },
                '$' => self.dollar(false)?,
                '`' => return bad("`…` is not supported here; quote it to mean the sign itself"),
                ';' => self.sign(Token::End),
                '|' if self.eat('|') => self.sign(Token::Or),
                '|' => self.sign(Token::Pipe),
                '&' if self.eat('&') => self.sign(Token::And),
                // Addresses have a `&` in the middle, so it only counts on its own.
                '&' if self.word.is_none() && self.peek().is_none_or(|c| c.is_whitespace() || c == ';') => {
                    self.tokens.push(Token::Background);
                    self.eat(';');
                }
                '<' => {
                    self.stream(0);
                    self.tokens.push(Token::Redirect(0, How::Read));
                }
                '>' => self.output()?,
                '#' if self.word.is_none() && matches!(self.tokens.last(), None | Some(Token::End)) => {
                    // A comment only stands where a command could: `#ff8800` is an argument.
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.next();
                    }
                }
                c => self.text(c, false),
            }
        }
        self.end_word();
        Ok(())
    }

    /// The number in front of a redirection, as in `2>`.
    fn stream(&mut self, usual: u8) -> u8 {
        if let Some([Piece::Text { text, quoted: false }]) = self.word.as_deref()
            && let [d @ b'0'..=b'2'] = text.as_bytes()
        {
            let d = d - b'0';
            self.word = None;
            return d;
        }
        self.end_word();
        usual
    }

    fn output(&mut self) -> Result<(), Bad> {
        let fd = self.stream(1);
        if self.eat('&') {
            let to = match self.next() {
                Some(d @ '1'..='2') => d as u8 - b'0',
                _ => return bad("1 or 2 has to follow `>&`"),
            };
            self.tokens.push(Token::Redirect(fd, How::Same(to)));
        } else {
            let how = if self.eat('>') { How::Append } else { How::Write };
            self.tokens.push(Token::Redirect(fd, how));
        }
        Ok(())
    }

    fn single(&mut self) -> Result<(), Bad> {
        self.word.get_or_insert_default().push(Piece::Text { text: String::new(), quoted: true });
        loop {
            match self.next() {
                Some('\'') => return Ok(()),
                Some(c) => self.text(c, true),
                None => {
                    self.open = Some('\'');
                    return bad("the closing ' is missing");
                }
            }
        }
    }

    fn double(&mut self) -> Result<(), Bad> {
        self.word.get_or_insert_default().push(Piece::Text { text: String::new(), quoted: true });
        loop {
            match self.next() {
                Some('"') => return Ok(()),
                Some('\\') => match self.peek() {
                    Some(c @ ('"' | '\\' | '$' | '`')) => {
                        self.next();
                        self.text(c, true);
                    }
                    _ => self.text('\\', true),
                },
                Some('$') => self.dollar(true)?,
                Some(c) => self.text(c, true),
                None => {
                    self.open = Some('"');
                    return bad("the closing \" is missing");
                }
            }
        }
    }

    fn dollar(&mut self, quoted: bool) -> Result<(), Bad> {
        let mut name = String::new();
        match self.peek() {
            Some('?') => {
                self.next();
                name.push('?');
            }
            Some('(') => return bad("$(…) is not supported here; quote it to mean the signs themselves"),
            Some('{') => {
                self.next();
                loop {
                    match self.next() {
                        Some('}') => break,
                        Some(c) => name.push(c),
                        None => return bad("the closing } is missing"),
                    }
                }
                if name != "?" && !is_name_of_variable(&name) {
                    return bad(format!("${{{name}}}: this is no name of a variable"));
                }
            }
            Some(c) if is_name(c, true) => {
                while let Some(c) = self.peek().filter(|c| is_name(*c, false)) {
                    self.next();
                    name.push(c);
                }
            }
            _ => {
                self.text('$', quoted);
                return Ok(());
            }
        }
        self.word.get_or_insert_default().push(Piece::Var { name, quoted });
        Ok(())
    }
}

fn lex(line: &str) -> Result<Vec<Token>, Bad> {
    let mut l = Lexer::new(line);
    l.run()?;
    Ok(l.tokens)
}

/// The word as text, if nothing in it is quoted or has to be filled in.
fn plain(w: &Word) -> Option<&str> {
    match w.as_slice() {
        [Piece::Text { text, quoted: false }] => Some(text),
        _ => None,
    }
}

/// Splits `NAME=value`.
fn assignment(w: &Word) -> Option<(String, Word)> {
    let [Piece::Text { text, quoted: false }, rest @ ..] = w.as_slice() else { return None };
    let (name, value) = text.split_once('=')?;
    if !is_name_of_variable(name) {
        return None;
    }
    let mut word = Word::new();
    if !value.is_empty() {
        word.push(Piece::Text { text: value.into(), quoted: false });
    }
    word.extend_from_slice(rest);
    Some((name.into(), word))
}

pub type Aliases = BTreeMap<String, String>;

/// Puts what an alias stands for in its place, as tokens.
struct Splice<'a> {
    aliases: &'a Aliases,
    out: Vec<Token>,
    /// Whether the next word names a command.
    starts: bool,
}

impl Splice<'_> {
    fn all(&mut self, tokens: Vec<Token>, inside: &mut Vec<String>) -> Result<(), Bad> {
        let mut target = false;
        for t in tokens {
            if self.out.len() > MAX_TOKENS {
                return bad("the line gets too long with its aliases");
            }
            match &t {
                Token::Word(_) if target => target = false,
                Token::Word(w) if self.starts => {
                    let known = plain(w).filter(|n| !inside.iter().any(|i| i == n)).and_then(|n| Some((n, self.aliases.get(n)?)));
                    if let Some((name, value)) = known {
                        inside.push(name.into());
                        self.all(lex(value).map_err(|e| Bad(format!("alias {name}: {}", e.0)))?, inside)?;
                        inside.pop();
                        continue;
                    }
                    self.starts = assignment(w).is_some();
                }
                Token::Word(_) => {}
                Token::Redirect(_, How::Same(_)) => {}
                Token::Redirect(..) => target = true,
                _ => self.starts = true,
            }
            self.out.push(t);
        }
        Ok(())
    }
}

/// Reads a line. An empty one has no steps.
pub fn parse(line: &str, aliases: &Aliases) -> Result<Vec<Step>, Bad> {
    let mut s = Splice { aliases, out: Vec::new(), starts: true };
    s.all(lex(line)?, &mut Vec::new())?;
    let mut steps = Vec::new();
    let mut when = When::Always;
    let mut commands: Vec<Command> = Vec::new();
    let mut now = Command::default();
    let empty = |c: &Command| c.words.is_empty() && c.sets.is_empty() && c.redirects.is_empty();
    // The sign that wants another command after it.
    let mut open: Option<&'static str> = None;
    let mut tokens = s.out.into_iter();
    while let Some(t) = tokens.next() {
        match t {
            Token::Word(w) => {
                open = None;
                match assignment(&w).filter(|_| now.words.is_empty()) {
                    Some(set) => now.sets.push(set),
                    None => now.words.push(w),
                }
            }
            Token::Redirect(fd, how) => {
                open = None;
                let target = match how {
                    How::Same(_) => Word::new(),
                    _ => match tokens.next() {
                        Some(Token::Word(w)) => w,
                        _ => return bad(format!("a file has to follow `{}`", Token::Redirect(fd, how).sign())),
                    },
                };
                now.redirects.push(Redirect { fd, how, target });
            }
            Token::End if empty(&now) && commands.is_empty() && open.is_none() && when == When::Always => {}
            t => {
                if empty(&now) {
                    return bad(format!("a command is missing before `{}`", t.sign()));
                }
                commands.push(std::mem::take(&mut now));
                if t == Token::Pipe {
                    open = Some("|");
                    continue;
                }
                steps.push(Step { when, commands: std::mem::take(&mut commands), background: t == Token::Background });
                (when, open) = match t {
                    Token::And => (When::Worked, Some("&&")),
                    Token::Or => (When::Failed, Some("||")),
                    _ => (When::Always, None),
                };
            }
        }
    }
    if let Some(sign) = open {
        return bad(format!("a command is missing after `{sign}`"));
    }
    if !empty(&now) {
        commands.push(now);
        steps.push(Step { when, commands, background: false });
    }
    Ok(steps)
}

/// What the words of a line can refer to.
pub trait World {
    fn var(&self, name: &str) -> Option<String>;
    /// The names in a folder, and whether each is a folder. `""` is the current one.
    fn list(&self, folder: &str) -> Vec<(String, bool)>;
}

/// A sign and whether it means itself, even if it is `*`.
type Sign = (char, bool);

/// The arguments that a word stands for.
pub fn expand(word: &Word, world: &impl World) -> Result<Vec<String>, Bad> {
    let mut out = Vec::new();
    for field in fields(word, world, true) {
        if !field.iter().any(|s| matches!(s, ('*' | '?' | '[', false))) {
            out.push(field.into_iter().map(|s| s.0).collect());
            continue;
        }
        let found = matches(&field, world)?;
        if found.is_empty() {
            // Nothing fits: the pattern stays as it was written.
            out.push(field.into_iter().map(|s| s.0).collect());
        }
        out.extend(found);
    }
    Ok(out)
}

/// The value of a word where only one is possible: no patterns, no splitting.
pub fn expand_one(word: &Word, world: &impl World) -> String {
    fields(word, world, false).into_iter().flatten().map(|s| s.0).collect()
}

fn fields(word: &Word, world: &impl World, split: bool) -> Vec<Vec<Sign>> {
    let mut out = Vec::new();
    let mut now: Option<Vec<Sign>> = None;
    for (i, piece) in word.iter().enumerate() {
        match piece {
            Piece::Text { text, quoted } => {
                let now = now.get_or_insert_default();
                let mut rest = text.as_str();
                if i == 0
                    && !quoted
                    && let Some(after) = text.strip_prefix('~')
                    && (after.starts_with('/') || after.is_empty() && word.len() == 1)
                {
                    now.extend(world.var("HOME").unwrap_or_else(|| "/home".into()).chars().map(|c| (c, true)));
                    rest = after;
                }
                now.extend(rest.chars().map(|c| (c, *quoted)));
            }
            Piece::Var { name, quoted } => {
                let value = world.var(name).unwrap_or_default();
                if *quoted || !split {
                    now.get_or_insert_default().extend(value.chars().map(|c| (c, true)));
                    continue;
                }
                for c in value.chars() {
                    if c.is_whitespace() {
                        out.extend(now.take());
                    } else {
                        now.get_or_insert_default().push((c, true));
                    }
                }
            }
        }
    }
    out.extend(now);
    out
}

fn matches(field: &[Sign], world: &impl World) -> Result<Vec<String>, Bad> {
    let parts: Vec<&[Sign]> = field.split(|s| s.0 == '/').collect();
    let mut found = Vec::new();
    walk(String::new(), &parts, world, &mut found)?;
    found.sort();
    Ok(found)
}

fn walk(base: String, parts: &[&[Sign]], world: &impl World, found: &mut Vec<String>) -> Result<(), Bad> {
    let [part, rest @ ..] = parts else {
        if found.len() >= MAX_MATCHES {
            return bad("too many files match the pattern");
        }
        found.push(base);
        return Ok(());
    };
    let last = rest.is_empty();
    let join = |name: &str| if last { format!("{base}{name}") } else { format!("{base}{name}/") };
    if !part.iter().any(|s| matches!(s, ('*' | '?' | '[', false))) {
        let name: String = part.iter().map(|s| s.0).collect();
        // Whether it is there only has to be looked up below something that was found.
        let sure = name.is_empty() || name == "." || name == ".." || !last || world.list(&base).iter().any(|e| e.0 == name);
        return if sure { walk(join(&name), rest, world, found) } else { Ok(()) };
    }
    for (name, is_folder) in world.list(&base) {
        let hidden = name.starts_with('.') && part.first() != Some(&('.', false)) && part.first() != Some(&('.', true));
        if !hidden && (last || is_folder) && fits(part, &name) {
            walk(join(&name), rest, world, found)?;
        }
    }
    Ok(())
}

/// Whether a name fits a pattern of `*`, `?` and `[a-z]`.
pub fn fits(pattern: &[Sign], name: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    // Where to go on after the last star when what follows does not fit.
    let mut star: Option<(usize, usize)> = None;
    loop {
        if p == pattern.len() && n == name.len() {
            return true;
        }
        if pattern.get(p) == Some(&('*', false)) {
            star = Some((p + 1, n));
            p += 1;
            continue;
        }
        let step = name.get(n).and_then(|c| one(&pattern[p..], *c));
        if let Some(used) = step {
            p += used;
            n += 1;
        } else if let Some((after, from)) = star.filter(|s| s.1 < name.len()) {
            star = Some((after, from + 1));
            (p, n) = (after, from + 1);
        } else {
            return false;
        }
    }
}

/// How much of the pattern stands for this one sign.
fn one(pattern: &[Sign], c: char) -> Option<usize> {
    match pattern.first()? {
        ('?', false) => Some(1),
        ('[', false) => match set(pattern, c) {
            Some((true, used)) => Some(used),
            Some((false, _)) => None,
            None => (c == '[').then_some(1),
        },
        (p, _) => (*p == c).then_some(1),
    }
}

/// Reads `[a-z]`, unless it is not closed: whether it has `c`, and its length.
fn set(pattern: &[Sign], c: char) -> Option<(bool, usize)> {
    let not = matches!(pattern.get(1), Some(('!' | '^', false)));
    let from = if not { 2 } else { 1 };
    let mut i = from;
    let mut has = false;
    loop {
        let (a, quoted) = *pattern.get(i)?;
        if a == ']' && !quoted && i > from {
            return Some((has != not, i + 1));
        }
        match (pattern.get(i + 1), pattern.get(i + 2)) {
            (Some(('-', false)), Some((b, q))) if *b != ']' || *q => {
                has |= (a..=*b).contains(&c);
                i += 3;
            }
            _ => {
                has |= a == c;
                i += 1;
            }
        }
    }
}

/// Writes a text so that it is read back as one word.
pub fn quote(text: &str) -> String {
    let special = |c: char| c.is_whitespace() || "'\"\\$`;|&<>*?[#~".contains(c);
    if text.is_empty() {
        return "''".into();
    }
    let mut out = String::new();
    for c in text.chars() {
        if c == '\n' {
            out.push_str("'\n'");
            continue;
        }
        if special(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// What stands before the caret, for completing it.
#[derive(Debug, PartialEq, Eq)]
pub struct Typed {
    /// Where the word begins.
    pub start: usize,
    /// What it says so far, without its quotes.
    pub word: String,
    /// It names a command, not a file.
    pub command: bool,
}

/// The word that ends at the end of `line`, which may be empty.
pub fn typed(line: &str, world: &impl World) -> Typed {
    let mut l = Lexer::new(line);
    let _ = l.run();
    let last = l.word.take().or_else(|| {
        let touches = !line.ends_with(char::is_whitespace) || line.ends_with("\\ ");
        match l.tokens.last() {
            Some(Token::Word(_)) if touches => match l.tokens.pop() {
                Some(Token::Word(w)) => Some(w),
                _ => None,
            },
            _ => None,
        }
    });
    let command = match l.tokens.last() {
        None => true,
        Some(Token::Redirect(..)) => false,
        Some(Token::Word(w)) => assignment(w).is_some(),
        Some(_) => true,
    };
    match last {
        Some(w) => Typed { start: l.start, word: expand_one(&w, world), command },
        None => Typed { start: l.len, word: String::new(), command },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;

    impl World for Fake {
        fn var(&self, name: &str) -> Option<String> {
            Some(match name {
                "HOME" => "/home".into(),
                "?" => "3".into(),
                "TWO" => "a  b*".into(),
                "EVIL" => "x; rm -r / | $HOME".into(),
                "BLANK" => "  ".into(),
                _ => return None,
            })
        }

        fn list(&self, folder: &str) -> Vec<(String, bool)> {
            let all: &[(&str, bool)] = match folder {
                "" | "./" | "/w/" => {
                    &[("a.txt", false), ("b.txt", false), ("c d.txt", false), (".hidden", false), ("sub", true), ("sun", true), ("[x]", false)]
                }
                "sub/" | "/w/sub/" => &[("one.rs", false), ("two.rs", false)],
                "sun/" | "/w/sun/" => &[("two.rs", false)],
                "/" => &[("w", true)],
                _ => &[],
            };
            all.iter().map(|(n, d)| ((*n).into(), *d)).collect()
        }
    }

    fn steps(line: &str) -> Vec<Step> {
        parse(line, &Aliases::new()).unwrap()
    }

    fn error(line: &str) -> String {
        parse(line, &Aliases::new()).unwrap_err().0
    }

    /// The arguments of a line that is one command.
    fn args(line: &str) -> Vec<String> {
        let s = steps(line);
        assert_eq!((s.len(), s[0].commands.len()), (1, 1), "{line}");
        s[0].commands[0].words.iter().flat_map(|w| expand(w, &Fake).unwrap()).collect()
    }

    #[test]
    fn words_are_split_at_blanks() {
        assert_eq!(args("  ls   -l\t/home  "), ["ls", "-l", "/home"]);
        assert_eq!(steps(""), []);
        assert_eq!(steps("   \t "), []);
        assert_eq!(args("echo สวัสดี ชาวโลก"), ["echo", "สวัสดี", "ชาวโลก"]);
    }

    #[test]
    fn quotes_keep_a_word_together() {
        assert_eq!(args("echo 'a  b' \"c  d\" e\\ f"), ["echo", "a  b", "c  d", "e f"]);
        assert_eq!(args("echo a'b'\"c\"d"), ["echo", "abcd"]);
        assert_eq!(args("echo '' \"\""), ["echo", "", ""]);
        assert_eq!(args(r#"echo "a\"b" 'a\"b' "\n" "\\""#), ["echo", "a\"b", "a\\\"b", "\\n", "\\"]);
        assert_eq!(args("echo 'a;b|c&&d>e'"), ["echo", "a;b|c&&d>e"]);
        assert_eq!(args(r"echo \; \| \> \* \$HOME"), ["echo", ";", "|", ">", "*", "$HOME"]);
    }

    #[test]
    fn what_is_not_closed_is_an_error() {
        assert_eq!(error("echo 'a"), "the closing ' is missing");
        assert_eq!(error("echo \"a"), "the closing \" is missing");
        assert_eq!(error("echo ${HOME"), "the closing } is missing");
        assert!(error("echo $(ls)").contains("$(…)"));
        assert!(error("echo `ls`").contains('`'));
        assert_eq!(args("echo '$(ls)' '`'"), ["echo", "$(ls)", "`"]);
        assert!(error("echo ${a-b}").contains("a-b"));
    }

    #[test]
    fn variables_are_filled_in() {
        assert_eq!(args("echo $HOME ${HOME}s \"$HOME/x\" '$HOME'"), ["echo", "/home", "/homes", "/home/x", "$HOME"]);
        assert_eq!(args("echo $? \"<$?>\""), ["echo", "3", "<3>"]);
        assert_eq!(args("echo a$NOTHING \"$NOTHING\" $NOTHING b"), ["echo", "a", "", "b"], "an empty word is none, unless quoted");
        assert_eq!(args("echo $ 5$ $5 $- a$"), ["echo", "$", "5$", "$5", "$-", "a$"]);
    }

    #[test]
    fn a_value_is_split_but_never_read_as_language() {
        assert_eq!(args("echo $TWO"), ["echo", "a", "b*"]);
        assert_eq!(args("echo x$TWO.y"), ["echo", "xa", "b*.y"]);
        assert_eq!(args("echo \"$TWO\""), ["echo", "a  b*"]);
        assert_eq!(args("echo $EVIL"), ["echo", "x;", "rm", "-r", "/", "|", "$HOME"]);
        assert_eq!(args("echo $BLANK"), ["echo"]);
    }

    #[test]
    fn the_house_is_only_at_the_start() {
        assert_eq!(args("ls ~ ~/x a~ ~x '~' ~\"/a\""), ["ls", "/home", "/home/x", "a~", "~x", "~", "~/a"]);
        assert_eq!(expand_one(&steps("X=~/bin")[0].commands[0].sets[0].1, &Fake), "/home/bin");
    }

    #[test]
    fn patterns_become_names() {
        assert_eq!(args("ls *.txt"), ["ls", "a.txt", "b.txt", "c d.txt"], "a name with a blank is one argument");
        assert_eq!(args("ls ?.txt [ab].txt [!a].txt [a-b].t*"), ["ls", "a.txt", "b.txt", "a.txt", "b.txt", "b.txt", "a.txt", "b.txt"]);
        assert_eq!(args("ls su*/*.rs"), ["ls", "sub/one.rs", "sub/two.rs", "sun/two.rs"]);
        assert_eq!(args("ls */one.rs"), ["ls", "sub/one.rs"]);
        assert_eq!(args("ls /w/s*/two.rs"), ["ls", "/w/sub/two.rs", "/w/sun/two.rs"]);
        assert_eq!(args("ls /*/a.*"), ["ls", "/w/a.txt"]);
        assert_eq!(args("ls su*/"), ["ls", "sub/", "sun/"]);
        assert_eq!(args("ls .h* *hidden"), ["ls", ".hidden", "*hidden"]);
        assert_eq!(args("ls '*'.txt \\*.txt \"*\"*"), ["ls", "*.txt", "*.txt", "**"], "quoted ones mean themselves");
        assert_eq!(args(r"ls \[*"), ["ls", "[x]"]);
    }

    #[test]
    fn a_pattern_that_fits_nothing_stays() {
        assert_eq!(args("ls *.zip"), ["ls", "*.zip"]);
        assert_eq!(args("sudoku --solve 53..7.... (omega) [ a[ []"), ["sudoku", "--solve", "53..7....", "(omega)", "[", "a[", "[]"]);
    }

    #[test]
    fn stars_do_not_take_forever() {
        let sign = |s: &str| s.chars().map(|c| (c, false)).collect::<Vec<_>>();
        assert!(!fits(&sign(&"*a".repeat(60)), &"b".repeat(5000)));
        assert!(fits(&sign("*a*b"), "xxaxxbxb"));
        assert!(fits(&sign("*"), ""));
        assert!(fits(&sign("a*"), "a"));
        assert!(!fits(&sign("a"), "ab"));
        assert!(!fits(&sign("ab"), "a"));
        assert!(fits(&sign("[]]"), "]"));
        assert!(fits(&sign("[a-]"), "-"));
        assert!(!fits(&sign("[^x]"), "x"));
        assert!(fits(&sign("รัก?"), "รักษ"));
    }

    #[test]
    fn addresses_and_colors_are_words() {
        assert_eq!(args("http get http://a/?x=1&y=2#z"), ["http", "get", "http://a/?x=1&y=2#z"]);
        assert_eq!(args("colors --info #ff8800"), ["colors", "--info", "#ff8800"]);
        assert_eq!(args("write note.md # Notes"), ["write", "note.md", "#", "Notes"]);
        assert_eq!(args("res -5x-5"), ["res", "-5x-5"]);
        assert_eq!(args("chess --best w - - 0 1"), ["chess", "--best", "w", "-", "-", "0", "1"]);
        assert_eq!(args("echo a=b"), ["echo", "a=b"]);
        assert_eq!(steps("# a comment | with ; signs '"), []);
    }

    #[test]
    fn steps_go_by_their_signs() {
        let s = steps("a && b || c; d | e | f & g");
        let short: Vec<_> = s.iter().map(|s| (s.when, s.commands.len(), s.background)).collect();
        assert_eq!(short, [(When::Always, 1, false), (When::Worked, 1, false), (When::Failed, 1, false), (When::Always, 3, true), (When::Always, 1, false)]);
        assert_eq!(steps("a&&b||c;d|e").len(), 4);
        assert_eq!(steps("a;").len(), 1);
        assert_eq!(steps(";a").len(), 1);
        assert_eq!(steps("a\nb\n\nc").len(), 3);
        assert_eq!(steps("a &; b").len(), 2);
    }

    #[test]
    fn a_missing_command_is_named() {
        assert_eq!(error("a |"), "a command is missing after `|`");
        assert_eq!(error("a &&"), "a command is missing after `&&`");
        assert_eq!(error("| a"), "a command is missing before `|`");
        assert_eq!(error("a || ; b"), "a command is missing before `;`");
        assert_eq!(error("a | | b"), "a command is missing before `|`");
        assert_eq!(error("a >"), "a file has to follow `>`");
        assert_eq!(error("a >> | b"), "a file has to follow `>>`");
        assert_eq!(error("a < ; b"), "a file has to follow `<`");
        assert_eq!(error("a >&5"), "1 or 2 has to follow `>&`");
    }

    #[test]
    fn redirections_leave_the_arguments_alone() {
        let s = steps("a <in x >out 2>err y >>more 2>&1");
        let c = &s[0].commands[0];
        assert_eq!(c.words.len(), 3);
        let short: Vec<_> = c.redirects.iter().map(|r| (r.fd, r.how, expand_one(&r.target, &Fake))).collect();
        let want = [(0, How::Read, "in"), (1, How::Write, "out"), (2, How::Write, "err"), (1, How::Append, "more"), (2, How::Same(1), "")];
        assert_eq!(short, want.map(|(a, b, c)| (a, b, c.to_owned())));
        assert_eq!(args("echo 5 2 a2>f"), ["echo", "5", "2", "a2"], "only a number of its own chooses the stream");
        assert_eq!(steps("echo 2 >f")[0].commands[0].redirects[0].fd, 1);
        assert_eq!(steps(">f")[0].commands[0].words.len(), 0, "makes an empty file");
    }

    #[test]
    fn names_get_values_before_the_command() {
        let s = steps("A=1 B='x y'$HOME cmd C=3");
        let c = &s[0].commands[0];
        assert_eq!(c.sets.iter().map(|(n, w)| (n.as_str(), expand_one(w, &Fake))).collect::<Vec<_>>(), [("A", "1".into()), ("B", "x y/home".into())]);
        assert_eq!(c.words.len(), 2);
        assert_eq!(steps("1A=2")[0].commands[0].sets.len(), 0);
        assert_eq!(steps("'A'=2")[0].commands[0].sets.len(), 0);
        assert_eq!(expand_one(&steps("A=$TWO")[0].commands[0].sets[0].1, &Fake), "a  b*", "a value is not split");
    }

    #[test]
    fn aliases_stand_for_tokens() {
        let mut a = Aliases::new();
        for (n, v) in [("ll", "ls -l"), ("ls", "ls -a"), ("both", "ll | cat"), ("a", "b"), ("b", "a"), ("say", "echo '; rm'"), ("bad", "'")] {
            a.insert(n.into(), v.into());
        }
        let words = |line: &str| -> Vec<Vec<String>> {
            let s = parse(line, &a).unwrap();
            s.iter().flat_map(|s| &s.commands).map(|c| c.words.iter().map(|w| expand_one(w, &Fake)).collect()).collect()
        };
        assert_eq!(words("ll x"), [["ls", "-a", "-l", "x"]]);
        assert_eq!(words("both; ll"), [vec!["ls", "-a", "-l"], vec!["cat"], vec!["ls", "-a", "-l"]]);
        assert_eq!(words("a"), [["a"]], "it does not go round in circles");
        assert_eq!(words("say"), [["echo", "; rm"]]);
        assert_eq!(words("echo ll"), [["echo", "ll"]], "only a command is one");
        assert_eq!(words("'ll' \\ll"), [["ll", "ll"]], "a quoted name is not");
        assert_eq!(words("X=1 ll"), [["ls", "-a", "-l"]]);
        assert_eq!(words("cat >ll ll"), [["cat", "ll"]]);
        assert_eq!(parse("bad", &a).unwrap_err().0, "alias bad: the closing ' is missing");
    }

    #[test]
    fn aliases_do_not_grow_without_end() {
        let mut a = Aliases::new();
        for i in 0..40 {
            a.insert(format!("a{i}"), format!("a{}; a{}", i + 1, i + 1));
        }
        assert!(parse("a0", &a).is_err());
    }

    #[test]
    fn quoting_is_undone_by_reading() {
        for t in ["plain", "two words", "it's", "a\"b", "$HOME", "*", "a;b|c&d", "\\", "", "#x", "~", "[x]", "ไทย ไทย", "a\nb"] {
            assert_eq!(args(&format!("echo {}", quote(t))), ["echo", t]);
        }
    }

    #[test]
    fn what_is_typed_can_be_completed() {
        let t = |line: &str| {
            let t = typed(line, &Fake);
            (t.start, t.word, t.command)
        };
        assert_eq!(t(""), (0, "".into(), true));
        assert_eq!(t("he"), (0, "he".into(), true));
        assert_eq!(t("cat fo"), (4, "fo".into(), false));
        assert_eq!(t("cat "), (4, "".into(), false));
        assert_eq!(t("cat a\\ b"), (4, "a b".into(), false));
        assert_eq!(t("cat a\\ "), (4, "a ".into(), false));
        assert_eq!(t("cat 'a b"), (4, "a b".into(), false));
        assert_eq!(t("cat \"$HOME/x"), (4, "/home/x".into(), false));
        assert_eq!(t("cat x | gr"), (8, "gr".into(), true));
        assert_eq!(t("cat x | "), (8, "".into(), true));
        assert_eq!(t("a && b"), (5, "b".into(), true));
        assert_eq!(t("a >fi"), (3, "fi".into(), false));
        assert_eq!(t("A=1 c"), (4, "c".into(), true));
        assert_eq!(t("cat ~/D"), (4, "/home/D".into(), false));
    }

    #[test]
    fn any_line_is_survived() {
        let signs = ['a', ' ', '\'', '"', '\\', '$', '{', '}', '*', '[', ']', '-', '|', '&', ';', '<', '>', '2', '~', '/', '#', '=', '\n', 'ก'];
        let mut seed = 7u32;
        for _ in 0..20_000 {
            let line: String = (0..seed % 14)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    signs[(seed >> 16) as usize % signs.len()]
                })
                .collect();
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            typed(&line, &Fake);
            for c in parse(&line, &Aliases::new()).unwrap_or_default().iter().flat_map(|s| &s.commands) {
                assert!(!(c.words.is_empty() && c.sets.is_empty() && c.redirects.is_empty()), "{line:?}");
                for w in &c.words {
                    let _ = expand(w, &Fake);
                }
            }
        }
    }
}
