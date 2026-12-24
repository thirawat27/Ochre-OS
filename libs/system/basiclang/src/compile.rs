//! From signs to steps, in one pass. Blocks are kept in a list, so only expressions are read by a
//! function that calls itself, and not deeper than [`MAX_NESTING`].

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::code::{Code, Guard, Op, Out, Print, Routine, Two, Var};
use crate::lex::{Tok, Token, lex};
use crate::words::{Command, Function, is_reserved};
use crate::{MAX_DIMENSIONS, MAX_NESTING, MAX_SCRIPT, Mode};

/// What is wrong with a script, and in which line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: u32,
    pub text: String,
    /// The text ends inside of a block: more lines could make it right.
    pub is_open: bool,
}

impl Problem {
    pub fn new(line: u32, text: impl Into<String>) -> Self {
        Self { line, text: text.into(), is_open: false }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.text)
    }
}

/// Looks for errors without running anything.
pub fn check(source: &str) -> Result<(), Problem> {
    Names::default().add(&mut Code::default(), source).map(|_| ())
}

type Res<T> = Result<T, Problem>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Num,
    Text,
}

fn kind_of(name: &str) -> Kind {
    if name.ends_with('$') { Kind::Text } else { Kind::Num }
}

#[derive(Debug, Clone)]
struct Param {
    name: String,
    is_array: bool,
}

#[derive(Debug, Clone)]
struct Known {
    number: u32,
    is_function: bool,
    params: Vec<Param>,
}

/// The variables, labels and open jumps of the main program or of one SUB.
#[derive(Debug, Clone, Default)]
struct Scope {
    /// Arrays have a `(` at the end of their name.
    vars: HashMap<String, Var>,
    labels: HashMap<String, u32>,
    /// Steps that go to a label, and the line for the error.
    jumps: Vec<(u32, String, u32)>,
    locals: u32,
}

/// What was named so far. It stays when lines are typed one after the other.
#[derive(Debug, Clone, Default)]
pub struct Names {
    main: Scope,
    routines: HashMap<String, Known>,
    /// Variables of the main program that every SUB sees.
    shared: HashSet<String>,
    constants: HashSet<String>,
    /// Names that are arrays somewhere.
    arrays: HashSet<String>,
    /// Where in the data a label is.
    data_labels: HashMap<String, u32>,
}

impl Names {
    /// Adds steps for a text and returns the first one. Nothing is changed if it is wrong.
    pub fn add(&mut self, code: &mut Code, source: &str) -> Res<u32> {
        if source.len() > MAX_SCRIPT {
            return Err(Problem::new(1, "the script is longer than 1 MB"));
        }
        let toks = lex(source)?;
        let mut c = Compiler {
            names: self.clone(),
            code: code.clone(),
            toks,
            at: 0,
            sub: None,
            blocks: Vec::new(),
            depth: 0,
            restores: Vec::new(),
            labels: HashSet::new(),
        };
        let start = c.code.ops.len() as u32;
        c.look_ahead()?;
        c.program()?;
        (*self, *code) = (c.names, c.code);
        Ok(start)
    }
}

/// A block that is not closed yet.
#[derive(Debug)]
enum Block {
    /// `next`: the jump to where it goes on if the condition is false. `ends`: jumps to the end.
    If {
        next: Option<u32>,
        ends: Vec<u32>,
        one_line: bool,
    },
    Select {
        value: Var,
        kind: Kind,
        next: Option<u32>,
        ends: Vec<u32>,
        is_begun: bool,
        has_else: bool,
    },
    For {
        name: String,
        var: Var,
        limit: Var,
        top: u32,
    },
    While {
        top: u32,
    },
    /// The condition is at the top.
    Do {
        top: u32,
        has_test: bool,
    },
    Try {
        from: u32,
        end: Option<u32>,
    },
    Routine {
        skip: u32,
        number: u32,
    },
}

impl Block {
    fn name(&self) -> &'static str {
        match self {
            Self::If { .. } => "IF",
            Self::Select { .. } => "SELECT",
            Self::For { .. } => "FOR",
            Self::While { .. } => "WHILE",
            Self::Do { .. } => "DO",
            Self::Try { .. } => "TRY",
            Self::Routine { .. } => "SUB",
        }
    }

    fn end(&self) -> &'static str {
        match self {
            Self::If { .. } => "END IF",
            Self::Select { .. } => "END SELECT",
            Self::For { .. } => "NEXT",
            Self::While { .. } => "WEND",
            Self::Do { .. } => "LOOP",
            Self::Try { .. } => "END TRY",
            Self::Routine { .. } => "END SUB",
        }
    }
}

#[derive(Debug)]
struct Open {
    block: Block,
    line: u32,
    /// Jumps of EXIT and of CONTINUE.
    exits: Vec<u32>,
    continues: Vec<u32>,
}

/// The SUB or FUNCTION that is read.
struct Inside {
    name: String,
    is_function: bool,
    scope: Scope,
}

struct Compiler {
    names: Names,
    code: Code,
    toks: Vec<Token>,
    at: usize,
    sub: Option<Inside>,
    blocks: Vec<Open>,
    depth: usize,
    /// RESTORE with a label that may come later.
    restores: Vec<(u32, String, u32)>,
    /// Labels of the main program in this text. Lines that are typed later may use a name again.
    labels: HashSet<String>,
}

/// Where a value goes.
enum Target {
    Var(Var, Kind, bool),
    /// The indices are on the stack.
    Element(Var, u8, Kind, bool),
}

const NOWHERE: u32 = u32::MAX;

impl Compiler {
    // ---- signs ----

    fn line(&self) -> u32 {
        self.toks.get(self.at).or(self.toks.last()).map_or(1, |t| t.1)
    }

    fn fail<T>(&self, text: impl Into<String>) -> Res<T> {
        Err(Problem::new(self.line(), text))
    }

    fn peek(&self) -> &Tok {
        self.peek_at(0)
    }

    fn peek_at(&self, n: usize) -> &Tok {
        self.toks.get(self.at + n).map_or(&Tok::Line, |t| &t.0)
    }

    fn is_sign(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Sign(x) if *x == s)
    }

    fn is_word(&self, w: &str) -> bool {
        self.is_word_at(0, w)
    }

    fn is_word_at(&self, n: usize, w: &str) -> bool {
        matches!(self.peek_at(n), Tok::Word(x) if x == w)
    }

    fn eat(&mut self, s: &str) -> bool {
        let is = self.is_sign(s);
        self.at += usize::from(is);
        is
    }

    fn eat_word(&mut self, w: &str) -> bool {
        let is = self.is_word(w);
        self.at += usize::from(is);
        is
    }

    fn want(&mut self, s: &str) -> Res<()> {
        if self.eat(s) { Ok(()) } else { self.fail(format!("{s} is missing before {}", self.seen())) }
    }

    fn want_word(&mut self, w: &str) -> Res<()> {
        if self.eat_word(w) { Ok(()) } else { self.fail(format!("{w} is missing before {}", self.seen())) }
    }

    /// What stands here, for an error.
    fn seen(&self) -> String {
        match self.peek() {
            Tok::Num(n) => crate::value::show(*n),
            Tok::Text(_) => "a text in quotes".into(),
            Tok::Word(w) => w.clone(),
            Tok::Sign(s) => (*s).into(),
            Tok::Data(_) => "DATA".into(),
            Tok::Next => ":".into(),
            Tok::Line => "the end of the line".into(),
        }
    }

    fn is_end(&self) -> bool {
        matches!(self.peek(), Tok::Line | Tok::Next) || (self.is_word("ELSE") && self.in_one_line())
    }

    fn in_one_line(&self) -> bool {
        self.blocks.iter().any(|b| matches!(b.block, Block::If { one_line: true, .. }))
    }

    /// A name of one's own.
    fn name(&mut self, what: &str) -> Res<String> {
        let Tok::Word(w) = self.peek().clone() else { return self.fail(format!("{what} is missing before {}", self.seen())) };
        if is_reserved(&w) {
            return self.fail(format!("{w} is a word of the language, so nothing else can be called that"));
        }
        self.at += 1;
        Ok(w)
    }

    // ---- steps ----

    fn put(&mut self, op: Op) -> u32 {
        // The sign that was read last tells the line, not the one after it.
        let line = self.toks.get(self.at.saturating_sub(1)).map_or(1, |t| t.1);
        self.code.ops.push(op);
        self.code.lines.push(line);
        self.code.ops.len() as u32 - 1
    }

    fn here(&self) -> u32 {
        self.code.ops.len() as u32
    }

    /// Lets a jump go to the next step.
    fn land(&mut self, jump: u32) {
        let here = self.here();
        self.aim(jump, here);
    }

    fn aim(&mut self, jump: u32, target: u32) {
        match &mut self.code.ops[jump as usize] {
            Op::Jump(to) | Op::JumpFalse(to) | Op::Gosub(to) | Op::Restore(to) | Op::ForTest { to, .. } => *to = target,
            _ => {}
        }
    }

    fn text(&mut self, s: String) -> u32 {
        self.code.texts.push(s);
        self.code.texts.len() as u32 - 1
    }

    fn scope(&mut self) -> &mut Scope {
        self.sub.as_mut().map_or(&mut self.names.main, |s| &mut s.scope)
    }

    /// A new place for a variable.
    fn place(&mut self) -> Var {
        match &mut self.sub {
            Some(s) => {
                s.scope.locals += 1;
                Var::Local(s.scope.locals - 1)
            }
            None => {
                self.code.globals += 1;
                Var::Global(self.code.globals - 1)
            }
        }
    }

    /// The variable with a name; a new one if there is none.
    fn var(&mut self, name: &str) -> Var {
        if let Some(v) = self.scope().vars.get(name) {
            return *v;
        }
        if self.sub.is_some() && self.names.shared.contains(name) {
            return self.global(name);
        }
        self.new_var(name)
    }

    fn new_var(&mut self, name: &str) -> Var {
        let v = self.place();
        self.scope().vars.insert(name.into(), v);
        v
    }

    /// A variable of the main program.
    fn global(&mut self, name: &str) -> Var {
        if let Some(v) = self.names.main.vars.get(name) {
            return *v;
        }
        self.code.globals += 1;
        let v = Var::Global(self.code.globals - 1);
        self.names.main.vars.insert(name.into(), v);
        v
    }

    // ---- the first look ----

    /// Finds what can be used before the line where it is made: SUBs, constants, shared variables.
    fn look_ahead(&mut self) -> Res<()> {
        let mut begins = true;
        let mut fresh = HashSet::new();
        while self.at < self.toks.len() {
            let is_gap = matches!(self.peek(), Tok::Line | Tok::Next);
            if !std::mem::replace(&mut begins, is_gap) || is_gap {
                self.at += 1;
                continue;
            }
            if ["SUB", "FUNCTION", "DIM", "REDIM", "SHARED", "SPLIT"].iter().any(|w| self.is_word(w)) {
                let statement = self.toks[self.at..].iter().take_while(|t| !matches!(t.0, Tok::Line | Tok::Next));
                self.names.arrays.extend(statement.filter_map(|t| if let Tok::Word(w) = &t.0 { Some(w.clone()) } else { None }));
            }
            if self.is_word("SUB") || self.is_word("FUNCTION") {
                let is_function = self.is_word("FUNCTION");
                self.at += 1;
                let name = self.name("a name")?;
                if !is_function && name.ends_with(['$', '%']) {
                    return self.fail("only a FUNCTION has a kind of result; the name of a SUB ends without a sign");
                }
                if !fresh.insert(name.clone()) {
                    return self.fail(format!("there are two {name}"));
                }
                let params = self.params()?;
                // One that was typed again takes the place of the old one.
                let number = self.names.routines.get(&name).map_or(self.code.routines.len(), |r| r.number as usize);
                if number == self.code.routines.len() {
                    self.code.routines.push(Routine::default());
                }
                self.names.routines.insert(name, Known { number: number as u32, is_function, params });
            } else if self.is_word("CONST") || (self.is_word("DIM") && self.is_word_at(1, "SHARED")) {
                let is_const = self.is_word("CONST");
                self.at += if is_const { 1 } else { 2 };
                let mut depth = 0;
                let mut names = true;
                while !matches!(self.peek(), Tok::Line | Tok::Next) {
                    match self.peek().clone() {
                        Tok::Word(w) if names => {
                            let is_array = matches!(self.peek_at(1), Tok::Sign("("));
                            if is_const {
                                self.names.constants.insert(w.clone());
                            }
                            self.names.shared.insert(if is_array { w + "(" } else { w });
                            names = false;
                        }
                        Tok::Sign("(") => depth += 1,
                        Tok::Sign(")") => depth -= 1,
                        Tok::Sign(",") if depth == 0 => names = true,
                        _ => {}
                    }
                    self.at += 1;
                }
            }
        }
        self.at = 0;
        Ok(())
    }

    fn params(&mut self) -> Res<Vec<Param>> {
        let mut all: Vec<Param> = Vec::new();
        if self.eat("(") && !self.eat(")") {
            loop {
                let name = self.name("a name")?;
                let is_array = self.eat("(");
                if is_array {
                    self.want(")")?;
                }
                if self.is_word("AS") {
                    return self.fail(KINDS);
                }
                if all.iter().any(|p| p.name == name && p.is_array == is_array) {
                    return self.fail(format!("there are two {name}"));
                }
                all.push(Param { name, is_array });
                if !self.eat(",") {
                    break;
                }
            }
            self.want(")")?;
        }
        if all.len() > 100 {
            return self.fail("these are too many parameters");
        }
        Ok(all)
    }

    // ---- statements ----

    fn program(&mut self) -> Res<()> {
        while self.at < self.toks.len() {
            let is_first = self.at == 0 || matches!(self.toks[self.at - 1].0, Tok::Line);
            if is_first {
                self.labels()?;
            }
            match self.peek() {
                Tok::Next => self.at += 1,
                Tok::Line => {
                    self.close_one_line()?;
                    self.at += 1;
                }
                _ => {
                    self.statement()?;
                    if !self.is_end() {
                        return self.fail(format!("{} is not expected here", self.seen()));
                    }
                }
            }
        }
        if let Some(b) = self.blocks.last() {
            let text = format!("{} has no {}", self.title(&b.block), self.closing(&b.block));
            return Err(Problem { is_open: true, ..Problem::new(b.line, text) });
        }
        self.at = self.toks.len();
        self.put(Op::Stop);
        let mut main = std::mem::take(&mut self.names.main);
        self.jumps(&mut main)?;
        self.names.main = main;
        for (op, label, line) in std::mem::take(&mut self.restores) {
            let Some(at) = self.names.data_labels.get(&label).copied() else { return Err(no_label(line, &label)) };
            self.aim(op, at);
        }
        if self.code.ops.len() > u32::MAX as usize / 2 {
            return self.fail("the script is too long");
        }
        Ok(())
    }

    fn title(&self, b: &Block) -> &'static str {
        if matches!(b, Block::Routine { .. }) && self.sub.as_ref().is_some_and(|s| s.is_function) { "FUNCTION" } else { b.name() }
    }

    fn closing(&self, b: &Block) -> &'static str {
        if matches!(b, Block::Routine { .. }) && self.sub.as_ref().is_some_and(|s| s.is_function) { "END FUNCTION" } else { b.end() }
    }

    /// Lets the jumps of a scope go to its labels.
    fn jumps(&mut self, scope: &mut Scope) -> Res<()> {
        for (op, label, line) in std::mem::take(&mut scope.jumps) {
            let Some(to) = scope.labels.get(&label) else { return Err(no_label(line, &label)) };
            self.aim(op, *to);
        }
        Ok(())
    }

    /// `100` or `name:` in front of a line.
    fn labels(&mut self) -> Res<()> {
        let label = match self.peek() {
            Tok::Num(n) if n.fract() == 0.0 => crate::value::show(*n),
            Tok::Word(w) if matches!(self.peek_at(1), Tok::Next) && !is_reserved(w) && !self.names.routines.contains_key(w) => w.clone(),
            _ => return Ok(()),
        };
        let is_number = matches!(self.peek(), Tok::Num(_));
        self.at += 1;
        if is_number {
            self.eat_next();
        }
        let here = self.here();
        let data = self.code.data.len() as u32;
        if self.sub.is_none() {
            self.names.data_labels.insert(label.clone(), data);
        }
        let old = self.scope().labels.insert(label.clone(), here);
        let is_new = if self.sub.is_some() { old.is_none() } else { self.labels.insert(label.clone()) };
        if is_new { Ok(()) } else { self.fail(format!("there are two labels {label}")) }
    }

    fn eat_next(&mut self) {
        self.at += usize::from(*self.peek() == Tok::Next);
    }

    /// At the end of a line its IFs without END IF are over.
    fn close_one_line(&mut self) -> Res<()> {
        while self.in_one_line() {
            let Some(open) = self.blocks.pop() else { break };
            match open.block {
                Block::If { next, ends, one_line: true } => next.into_iter().chain(ends).for_each(|j| self.land(j)),
                b => return Err(Problem::new(open.line, format!("{} inside of an IF of one line has to end in the same line", b.name()))),
            }
        }
        Ok(())
    }

    fn open(&mut self, block: Block) -> Res<()> {
        if self.blocks.len() >= MAX_NESTING {
            return self.fail(format!("more than {MAX_NESTING} blocks are inside each other"));
        }
        self.blocks.push(Open { block, line: self.line(), exits: Vec::new(), continues: Vec::new() });
        Ok(())
    }

    /// The error for the end of a block that is not the innermost one.
    fn wrong_end<T>(&self, what: &str) -> Res<T> {
        match self.blocks.last() {
            Some(b) => {
                let (name, end) = (self.title(&b.block), self.closing(&b.block));
                self.fail(format!("{what} does not fit: the {name} of line {} needs its {end} first", b.line))
            }
            None => self.fail(format!("{what} has nothing to end")),
        }
    }

    fn statement(&mut self) -> Res<()> {
        let word = match self.peek().clone() {
            Tok::Word(w) => w,
            Tok::Sign("?") => "PRINT".into(),
            Tok::Data(items) => {
                self.at += 1;
                self.code.data.extend(items);
                return Ok(());
            }
            _ => return self.fail(format!("a statement cannot begin with {}", self.seen())),
        };
        let from = self.at;
        self.at += 1;
        match word.as_str() {
            "PRINT" => self.print(),
            "LET" => self.assign(),
            "CONST" => self.constant(),
            "DIM" | "REDIM" => self.dim(word == "REDIM"),
            "SHARED" => self.shared(),
            "SWAP" => self.swap(),
            "INPUT" => self.input(),
            "LINE" if self.is_word("INPUT") => {
                self.at += 1;
                self.line_input()
            }
            "IF" => self.r#if(),
            "ELSEIF" => self.else_if(),
            "ELSE" if self.is_word("IF") && !self.in_one_line() => {
                self.at += 1;
                self.else_if()
            }
            "ELSE" => self.r#else(),
            "SELECT" => self.select(),
            "CASE" => self.case(),
            "FOR" => self.r#for(),
            "NEXT" => self.next(),
            "WHILE" => {
                let top = self.here();
                self.condition()?;
                let jump = self.put(Op::JumpFalse(NOWHERE));
                self.open(Block::While { top })?;
                self.exit_with(jump);
                Ok(())
            }
            "WEND" => self.wend("WEND"),
            "DO" => self.r#do(),
            "LOOP" => self.r#loop(),
            "EXIT" | "CONTINUE" => self.leave(&word),
            "SUB" | "FUNCTION" => self.routine(),
            "CALL" => {
                let name = self.name("the name of a SUB")?;
                self.call(&name)
            }
            "GOTO" => self.jump_to(Op::Jump(NOWHERE)),
            "GOSUB" => self.jump_to(Op::Gosub(NOWHERE)),
            "RETURN" => self.r#return(),
            "ON" => self.on(),
            "READ" => self.read(),
            "RESTORE" => self.restore(),
            "TRY" => {
                let from = self.here();
                self.open(Block::Try { from, end: None })
            }
            "CATCH" => self.catch(),
            "OPEN" => self.open_file(),
            "CLOSE" => self.close_file(),
            "END" | "STOP" => self.end(),
            "ENDIF" => self.end_if(),
            "SENDKEYS" | "KEY" if matches!(self.peek(), Tok::Text(_) | Tok::Word(_)) && !self.names.routines.contains_key(&word) => {
                self.fail(format!("{word} is not there: a script cannot press keys in other windows, only run programs and use files"))
            }
            _ => {
                if let Some((command, takes)) = Command::find(&word) {
                    let n = self.arguments(takes, &word)?;
                    self.put(Op::Command(command, n));
                    return Ok(());
                }
                self.at = from;
                if is_reserved(&word) {
                    return self.fail(format!("a statement cannot begin with {word}"));
                }
                let is_result = self.sub.as_ref().is_some_and(|s| s.is_function && s.name == word)
                    && matches!(self.peek_at(1), Tok::Sign("=" | "+=" | "-=" | "*=" | "/=" | "&="));
                if self.names.routines.contains_key(&word) && !is_result {
                    self.at += 1;
                    return self.call(&word);
                }
                if !matches!(self.peek_at(1), Tok::Sign("=" | "(" | "+=" | "-=" | "*=" | "/=" | "&=")) {
                    return self.fail(format!("{word} is not known: there is no statement and no SUB with this name"));
                }
                self.assign()
            }
        }
    }

    // ---- values ----

    /// Reads where a value goes, up to the `=`.
    fn target(&mut self) -> Res<Target> {
        let name = self.name("a variable")?;
        let (kind, whole) = (kind_of(&name), name.ends_with('%'));
        if self.is_sign("(") {
            if self.names.routines.contains_key(&name) {
                return self.fail(format!("{name} is a SUB or FUNCTION and cannot get a value"));
            }
            self.is_array(&name)?;
            let n = self.indices()?;
            let var = self.var(&format!("{name}("));
            return Ok(Target::Element(var, n, kind, whole));
        }
        if self.names.constants.contains(&name) && !self.scope().vars.get(&name).is_some_and(|v| matches!(v, Var::Local(_))) {
            return self.fail(format!("{name} is a constant and stays as it is"));
        }
        let is_result = self.sub.as_ref().is_some_and(|s| s.is_function && s.name == name);
        if self.names.routines.contains_key(&name) && !is_result {
            return self.fail(format!("{name} is a SUB or FUNCTION and cannot get a value"));
        }
        Ok(Target::Var(self.var(&name), kind, whole))
    }

    fn store(&mut self, t: &Target) {
        match *t {
            Target::Var(v, _, whole) => {
                if whole {
                    self.put(Op::Round);
                }
                self.put(Op::Store(v));
            }
            Target::Element(v, n, _, whole) => {
                if whole {
                    self.put(Op::Round);
                }
                self.put(Op::StoreElement(v, n));
            }
        }
    }

    fn assign(&mut self) -> Res<()> {
        let t = self.target()?;
        let (Target::Var(_, kind, _) | Target::Element(_, _, kind, _)) = t;
        let with = [("+=", Two::Add), ("-=", Two::Sub), ("*=", Two::Mul), ("/=", Two::Div), ("&=", Two::Join)].into_iter().find(|w| self.is_sign(w.0));
        let Some((sign, two)) = with else {
            self.want("=")?;
            self.expect(kind)?;
            self.store(&t);
            return Ok(());
        };
        if (kind == Kind::Text) != matches!(two, Two::Add | Two::Join) && !(kind == Kind::Num && two == Two::Add) {
            return self.fail(format!("{sign} does not work with this kind of variable"));
        }
        self.at += 1;
        match t {
            Target::Var(v, k, _) => self.put(Op::Load(v, k == Kind::Text)),
            Target::Element(v, n, k, _) => self.put(Op::KeepElement(v, n, k == Kind::Text)),
        };
        if two == Two::Join {
            self.expression()?;
        } else {
            self.expect(kind)?;
        }
        self.put(Op::Two(two));
        self.store(&t);
        Ok(())
    }

    fn constant(&mut self) -> Res<()> {
        if self.sub.is_some() {
            return self.fail("CONST belongs to the main program, outside of SUB and FUNCTION");
        }
        loop {
            let name = self.name("a name")?;
            self.want("=")?;
            self.expect(kind_of(&name))?;
            if name.ends_with('%') {
                self.put(Op::Round);
            }
            let v = self.global(&name);
            self.put(Op::Store(v));
            if !self.eat(",") {
                return Ok(());
            }
        }
    }

    fn dim(&mut self, again: bool) -> Res<()> {
        let keep = again && self.eat_word("PRESERVE");
        let shared = !again && self.eat_word("SHARED");
        if shared && self.sub.is_some() {
            return self.fail("DIM SHARED belongs to the main program, outside of SUB and FUNCTION");
        }
        loop {
            let name = self.name("a name")?;
            if self.names.routines.contains_key(&name) {
                return self.fail(format!("{name} is a SUB or FUNCTION already"));
            }
            let is_text = kind_of(&name) == Kind::Text;
            if self.eat("(") {
                let mut dims = 0;
                loop {
                    let first = self.here();
                    self.expect(Kind::Num)?;
                    if self.eat_word("TO") {
                        self.expect(Kind::Num)?;
                    } else {
                        // `DIM a(5)` goes from 0 to 5.
                        self.code.ops.insert(first as usize, Op::Num(0.0));
                        self.code.lines.insert(first as usize, self.line());
                    }
                    dims += 1;
                    if !self.eat(",") {
                        break;
                    }
                }
                self.want(")")?;
                if dims > MAX_DIMENSIONS {
                    return self.fail(format!("an array has at most {MAX_DIMENSIONS} dimensions"));
                }
                let name = format!("{name}(");
                // In a SUB a DIM makes a new one, even if there is a shared one.
                let var = if again || self.scope().vars.contains_key(&name) { self.var(&name) } else { self.new_var(&name) };
                self.put(Op::Dim { var, dims: dims as u8, is_text, keep });
            } else if again {
                return self.fail("REDIM is for arrays: REDIM a(20)");
            } else if !self.scope().vars.contains_key(&name) {
                self.new_var(&name);
            }
            if self.is_word("AS") {
                return self.fail(KINDS);
            }
            if !self.eat(",") {
                return Ok(());
            }
        }
    }

    fn shared(&mut self) -> Res<()> {
        if self.sub.is_none() {
            return self.fail("SHARED belongs into a SUB or FUNCTION");
        }
        loop {
            let mut name = self.name("a name")?;
            if self.eat("(") {
                self.want(")")?;
                name.push('(');
            }
            let v = self.global(&name);
            if self.scope().vars.insert(name.clone(), v).is_some_and(|old| old != v) {
                return self.fail(format!("{} was used in this SUB before SHARED", name.trim_end_matches('(')));
            }
            if !self.eat(",") {
                return Ok(());
            }
        }
    }

    fn swap(&mut self) -> Res<()> {
        // The indices are read twice: once to get the values, once to put them.
        let one = self.at;
        let a = self.primary()?;
        self.want(",")?;
        let two = self.at;
        let b = self.primary()?;
        let end = self.at;
        if a != b {
            return self.fail("SWAP needs two variables of the same kind");
        }
        let (x, y) = (self.place(), self.place());
        self.put(Op::Store(y));
        self.put(Op::Store(x));
        for (at, v) in [(one, y), (two, x)] {
            self.at = at;
            let t = self.target()?;
            self.put(Op::Load(v, a == Kind::Text));
            self.store(&t);
        }
        if self.at != end {
            return self.fail("SWAP needs two variables");
        }
        Ok(())
    }

    fn is_array(&self, name: &str) -> Res<()> {
        if self.names.arrays.contains(name) { Ok(()) } else { self.fail(format!("there is no array and no FUNCTION {name}; DIM {name}(10) makes an array")) }
    }

    /// `(1, 2)` after the name of an array.
    fn indices(&mut self) -> Res<u8> {
        self.want("(")?;
        let mut n = 0;
        loop {
            self.expect(Kind::Num)?;
            n += 1;
            if !self.eat(",") {
                break;
            }
        }
        self.want(")")?;
        if n > MAX_DIMENSIONS { self.fail(format!("an array has at most {MAX_DIMENSIONS} dimensions")) } else { Ok(n as u8) }
    }

    // ---- input and output ----

    /// `#1`, into a variable of its own.
    fn file(&mut self) -> Res<Var> {
        self.want("#")?;
        self.expect(Kind::Num)?;
        let v = self.place();
        self.put(Op::Store(v));
        Ok(v)
    }

    fn print(&mut self) -> Res<()> {
        let out = if self.is_sign("#") {
            let v = self.file()?;
            if !self.is_end() {
                self.want(",")?;
            }
            Out::File(v)
        } else {
            Out::Screen
        };
        let mut ends = true;
        while !self.is_end() {
            ends = false;
            if self.eat(";") {
            } else if self.eat(",") {
                self.put(Op::Print(Print::Zone, out));
            } else {
                ends = true;
                let how = if self.is_word("TAB") {
                    Print::Tab
                } else if self.is_word("SPC") {
                    Print::Spaces
                } else {
                    Print::Value
                };
                if how == Print::Value {
                    self.expression()?;
                } else {
                    self.at += 1;
                    self.want("(")?;
                    self.expect(Kind::Num)?;
                    self.want(")")?;
                    ends = false;
                }
                self.put(Op::Print(how, out));
                if !self.is_end() && !self.is_sign(";") && !self.is_sign(",") && how == Print::Value {
                    return self.fail(format!("a ; or , is missing before {}", self.seen()));
                }
                if how != Print::Value && self.is_end() {
                    ends = true;
                }
            }
        }
        if ends {
            self.put(Op::Print(Print::Line, out));
        }
        Ok(())
    }

    /// The text before what INPUT asks for. Returns whether a question mark follows it.
    fn prompt(&mut self) -> Res<bool> {
        let Tok::Text(s) = self.peek().clone() else { return Ok(true) };
        self.at += 1;
        let asks = self.eat(";");
        if !asks {
            self.want(",")?;
        }
        let t = self.text(s);
        self.put(Op::Text(t));
        self.put(Op::Print(Print::Value, Out::Screen));
        Ok(asks)
    }

    fn input(&mut self) -> Res<()> {
        if self.is_sign("#") {
            let file = self.file()?;
            self.want(",")?;
            loop {
                let t = self.target()?;
                let (Target::Var(_, kind, _) | Target::Element(_, _, kind, _)) = t;
                self.put(Op::Load(file, false));
                self.put(Op::FileField(kind == Kind::Text));
                self.store(&t);
                if !self.eat(",") {
                    return Ok(());
                }
            }
        }
        // `INPUT "Name"; a$` asks `Name? `, with a comma there is no question mark.
        if self.prompt()? {
            let t = self.text("? ".into());
            self.put(Op::Text(t));
            self.put(Op::Print(Print::Value, Out::Screen));
        }
        // Everything has to be there before the first variable changes, so it goes to places of its own.
        let start = self.at;
        let mut kinds = String::new();
        let input = self.put(Op::Stop);
        let mark = self.code.mark();
        loop {
            let (Target::Var(_, kind, _) | Target::Element(_, _, kind, _)) = self.target()?;
            kinds.push(if kind == Kind::Text { 's' } else { 'n' });
            if !self.eat(",") {
                break;
            }
        }
        self.code.back_to(mark);
        let places: Vec<Var> = kinds.chars().map(|_| self.place()).collect();
        self.at = start;
        for (i, v) in places.iter().enumerate() {
            if i > 0 {
                self.want(",")?;
            }
            let t = self.target()?;
            self.put(Op::Load(*v, kinds[i..].starts_with('s')));
            self.store(&t);
        }
        let kinds = self.text(kinds);
        self.code.ops[input as usize] = Op::Input { first: places[0], kinds };
        Ok(())
    }

    fn line_input(&mut self) -> Res<()> {
        let file = if self.is_sign("#") {
            let v = self.file()?;
            self.want(",")?;
            Some(v)
        } else {
            self.prompt()?;
            None
        };
        let t = self.target()?;
        let (Target::Var(_, kind, _) | Target::Element(_, _, kind, _)) = t;
        if kind != Kind::Text {
            return self.fail("LINE INPUT needs a variable for text, with a $ at the end of its name");
        }
        match file {
            Some(v) => {
                self.put(Op::Load(v, false));
                self.put(Op::FileLine);
            }
            None => _ = self.put(Op::LineInput),
        }
        self.store(&t);
        Ok(())
    }

    fn open_file(&mut self) -> Res<()> {
        self.expect(Kind::Text)?;
        self.want_word("FOR")?;
        let mode = match self.peek() {
            Tok::Word(w) if w == "INPUT" => Mode::Input,
            Tok::Word(w) if w == "OUTPUT" => Mode::Output,
            Tok::Word(w) if w == "APPEND" => Mode::Append,
            _ => return self.fail("after FOR comes INPUT, OUTPUT or APPEND"),
        };
        self.at += 1;
        self.want_word("AS")?;
        self.eat("#");
        self.expect(Kind::Num)?;
        self.put(Op::Open(mode));
        Ok(())
    }

    fn close_file(&mut self) -> Res<()> {
        if self.is_end() {
            self.put(Op::CloseAll);
            return Ok(());
        }
        loop {
            self.eat("#");
            self.expect(Kind::Num)?;
            self.put(Op::Close);
            if !self.eat(",") {
                return Ok(());
            }
        }
    }

    fn read(&mut self) -> Res<()> {
        loop {
            let t = self.target()?;
            let (Target::Var(_, kind, _) | Target::Element(_, _, kind, _)) = t;
            self.put(Op::Read(kind == Kind::Text));
            self.store(&t);
            if !self.eat(",") {
                return Ok(());
            }
        }
    }

    fn restore(&mut self) -> Res<()> {
        let op = self.put(Op::Restore(0));
        if !self.is_end() {
            let line = self.line();
            let label = self.label()?;
            self.restores.push((op, label, line));
        }
        Ok(())
    }

    // ---- blocks ----

    fn condition(&mut self) -> Res<()> {
        self.expect(Kind::Num)
    }

    fn r#if(&mut self) -> Res<()> {
        self.condition()?;
        let next = self.put(Op::JumpFalse(NOWHERE));
        if self.is_word("GOTO") {
            self.open(Block::If { next: Some(next), ends: Vec::new(), one_line: true })?;
            return self.statement();
        }
        self.want_word("THEN")?;
        let one_line = !matches!(self.peek(), Tok::Line);
        if !one_line && self.in_one_line() {
            return self.fail("this IF is inside of an IF of one line, so it has to end in the same line");
        }
        self.open(Block::If { next: Some(next), ends: Vec::new(), one_line })?;
        self.after_then()
    }

    /// What follows THEN or ELSE in the same line: a label or a statement.
    fn after_then(&mut self) -> Res<()> {
        match self.peek() {
            Tok::Num(_) => self.jump_to(Op::Jump(NOWHERE)),
            Tok::Line | Tok::Next => Ok(()),
            _ if self.is_end() => Ok(()),
            _ => self.statement(),
        }
    }

    fn else_if(&mut self) -> Res<()> {
        let end = self.put(Op::Jump(NOWHERE));
        let Some(Open { block: Block::If { next: next @ Some(_), ends, one_line: false }, .. }) = self.blocks.last_mut() else {
            return self.wrong_end("ELSEIF");
        };
        ends.push(end);
        let jump = next.take();
        jump.into_iter().for_each(|j| self.land(j));
        self.condition()?;
        let jump = self.put(Op::JumpFalse(NOWHERE));
        if let Some(Open { block: Block::If { next, .. }, .. }) = self.blocks.last_mut() {
            *next = Some(jump);
        }
        self.want_word("THEN")?;
        if self.is_end() { Ok(()) } else { self.statement() }
    }

    fn r#else(&mut self) -> Res<()> {
        if let Some(Open { block: Block::Select { .. }, .. }) = self.blocks.last() {
            return self.fail("inside of SELECT it is CASE ELSE");
        }
        let end = self.put(Op::Jump(NOWHERE));
        // In one line an ELSE belongs to the last IF that has none.
        while let Some(Open { block: Block::If { next: None, one_line: true, .. }, .. }) = self.blocks.last() {
            let Some(Open { block: Block::If { ends, .. }, .. }) = self.blocks.pop() else { break };
            ends.into_iter().for_each(|j| self.aim(j, end));
        }
        let Some(Open { block: Block::If { next: next @ Some(_), ends, .. }, .. }) = self.blocks.last_mut() else {
            return self.wrong_end("ELSE");
        };
        ends.push(end);
        let jump = next.take();
        jump.into_iter().for_each(|j| self.land(j));
        self.after_then()
    }

    fn end_if(&mut self) -> Res<()> {
        match self.blocks.pop() {
            Some(Open { block: Block::If { next, ends, one_line: false }, .. }) => {
                next.into_iter().chain(ends).for_each(|j| self.land(j));
                Ok(())
            }
            other => {
                let one_line = matches!(&other, Some(Open { block: Block::If { .. }, .. }));
                self.blocks.extend(other);
                if one_line { self.fail("an IF of one line has no END IF") } else { self.wrong_end("END IF") }
            }
        }
    }

    fn select(&mut self) -> Res<()> {
        self.want_word("CASE")?;
        let kind = self.expression()?;
        let value = self.place();
        self.put(Op::Store(value));
        self.open(Block::Select { value, kind, next: None, ends: Vec::new(), is_begun: false, has_else: false })
    }

    fn case(&mut self) -> Res<()> {
        let is_else = self.eat_word("ELSE");
        // What stands in front of the first one is not a part of any.
        let end = self.put(Op::Jump(NOWHERE));
        let Some(Open { block: Block::Select { value, kind, next, ends, is_begun, has_else }, .. }) = self.blocks.last_mut() else {
            return self.wrong_end("CASE");
        };
        if *has_else {
            return self.fail("CASE ELSE has to be the last one");
        }
        let (value, kind) = (*value, *kind);
        *has_else = is_else;
        let jump = if std::mem::replace(is_begun, true) {
            ends.push(end);
            next.take()
        } else {
            Some(end)
        };
        jump.into_iter().for_each(|j| self.land(j));
        if is_else {
            return Ok(());
        }
        let mut hits = Vec::new();
        loop {
            if self.eat_word("IS") {
                let Some(two) = self.comparison() else { return self.fail("after IS comes a comparison, such as IS > 5") };
                self.at += 1;
                self.put(Op::Load(value, kind == Kind::Text));
                self.additive(kind)?;
                self.put(Op::Two(two));
            } else {
                self.put(Op::Load(value, kind == Kind::Text));
                self.additive(kind)?;
                if self.eat_word("TO") {
                    self.put(Op::Two(Two::MoreSame));
                    self.put(Op::Load(value, kind == Kind::Text));
                    self.additive(kind)?;
                    self.put(Op::Two(Two::LessSame));
                    self.put(Op::Two(Two::And));
                } else {
                    self.put(Op::Two(Two::Same));
                }
            }
            // A hit goes over the other tests to the statements.
            let miss = self.put(Op::JumpFalse(NOWHERE));
            hits.push(self.put(Op::Jump(NOWHERE)));
            self.land(miss);
            if !self.eat(",") {
                break;
            }
        }
        let jump = self.put(Op::Jump(NOWHERE));
        hits.into_iter().for_each(|j| self.land(j));
        if let Some(Open { block: Block::Select { next, .. }, .. }) = self.blocks.last_mut() {
            *next = Some(jump);
        }
        Ok(())
    }

    fn r#for(&mut self) -> Res<()> {
        let name = self.name("a variable")?;
        if kind_of(&name) == Kind::Text {
            return self.fail("FOR counts with a number, not with a text");
        }
        if self.names.constants.contains(&name) || self.names.routines.contains_key(&name) {
            return self.fail(format!("{name} is no variable"));
        }
        let var = self.var(&name);
        self.want("=")?;
        self.expect(Kind::Num)?;
        self.want_word("TO")?;
        self.expect(Kind::Num)?;
        // The step is always right behind the limit.
        let (limit, step) = (self.place(), self.place());
        if self.eat_word("STEP") {
            self.expect(Kind::Num)?;
            self.put(Op::ForStep);
        } else {
            self.put(Op::Num(1.0));
        }
        self.put(Op::Store(step));
        self.put(Op::Store(limit));
        self.put(Op::Store(var));
        let top = self.put(Op::ForTest { var, limit, to: NOWHERE });
        self.open(Block::For { name, var, limit, top })?;
        self.exit_with(top);
        Ok(())
    }

    fn exit_with(&mut self, jump: u32) {
        if let Some(b) = self.blocks.last_mut() {
            b.exits.push(jump);
        }
    }

    fn next(&mut self) -> Res<()> {
        loop {
            let Some(Open { block: Block::For { name, var, limit, top }, .. }) = self.blocks.last() else { return self.wrong_end("NEXT") };
            let (name, var, limit, top) = (name.clone(), *var, *limit, *top);
            let is_named = matches!(self.peek(), Tok::Word(_)) && !self.is_end();
            if is_named {
                let own = self.name("a variable")?;
                if own != name {
                    return self.fail(format!("NEXT {own} does not fit to FOR {name}"));
                }
            }
            let Some(open) = self.blocks.pop() else { return Ok(()) };
            open.continues.iter().for_each(|j| self.land(*j));
            self.put(Op::ForNext { var, limit });
            self.put(Op::Jump(top));
            open.exits.iter().for_each(|j| self.land(*j));
            if !is_named || !self.eat(",") {
                return Ok(());
            }
        }
    }

    fn wend(&mut self, what: &str) -> Res<()> {
        let Some(Open { block: Block::While { top }, .. }) = self.blocks.last() else { return self.wrong_end(what) };
        let top = *top;
        let Some(open) = self.blocks.pop() else { return Ok(()) };
        open.continues.iter().for_each(|j| self.aim(*j, top));
        self.put(Op::Jump(top));
        open.exits.iter().for_each(|j| self.land(*j));
        Ok(())
    }

    /// `WHILE x` or `UNTIL x`: steps that leave a number which is 0 when the loop is over.
    fn test(&mut self) -> Res<bool> {
        let until = self.is_word("UNTIL");
        if !until && !self.is_word("WHILE") {
            return Ok(false);
        }
        self.at += 1;
        self.condition()?;
        if until {
            self.put(Op::Num(0.0));
            self.put(Op::Two(Two::Same));
        }
        Ok(true)
    }

    fn r#do(&mut self) -> Res<()> {
        let top = self.here();
        let has_test = self.test()?;
        let jump = has_test.then(|| self.put(Op::JumpFalse(NOWHERE)));
        self.open(Block::Do { top, has_test })?;
        jump.into_iter().for_each(|j| self.exit_with(j));
        Ok(())
    }

    fn r#loop(&mut self) -> Res<()> {
        let Some(Open { block: Block::Do { top, has_test }, .. }) = self.blocks.last() else { return self.wrong_end("LOOP") };
        let (top, has_test) = (*top, *has_test);
        let Some(open) = self.blocks.pop() else { return Ok(()) };
        open.continues.iter().for_each(|j| self.land(*j));
        if self.test()? {
            if has_test {
                return self.fail("this DO has a condition at both ends");
            }
            let out = self.put(Op::JumpFalse(NOWHERE));
            self.put(Op::Jump(top));
            self.land(out);
        } else {
            self.put(Op::Jump(top));
        }
        open.exits.iter().for_each(|j| self.land(*j));
        Ok(())
    }

    /// EXIT and CONTINUE.
    fn leave(&mut self, how: &str) -> Res<()> {
        let Tok::Word(what) = self.peek().clone() else { return self.fail(format!("{how} what? For example {how} FOR")) };
        self.at += 1;
        if how == "EXIT" && (what == "SUB" || what == "FUNCTION") {
            if self.sub.is_none() {
                return self.fail(format!("EXIT {what} is outside of one"));
            }
            self.put(Op::Leave);
            return Ok(());
        }
        let i = self.blocks.iter().rposition(|b| match b.block {
            Block::For { .. } => what == "FOR",
            Block::While { .. } => what == "WHILE",
            Block::Do { .. } => what == "DO",
            _ => false,
        });
        let Some(i) = i else { return self.fail(format!("{how} {what} is outside of one")) };
        let jump = self.put(Op::Jump(NOWHERE));
        if how == "EXIT" {
            self.blocks[i].exits.push(jump)
        } else {
            self.blocks[i].continues.push(jump)
        }
        Ok(())
    }

    fn catch(&mut self) -> Res<()> {
        let jump = self.put(Op::Jump(NOWHERE));
        let to = self.here();
        let Some(Open { block: Block::Try { from, end: end @ None }, .. }) = self.blocks.last_mut() else { return self.wrong_end("CATCH") };
        *end = Some(jump);
        let guard = Guard { from: *from, end: jump, to };
        self.code.guards.push(guard);
        Ok(())
    }

    fn end(&mut self) -> Res<()> {
        let word = if let Tok::Word(w) = self.peek() { w.clone() } else { String::new() };
        if matches!(word.as_str(), "IF" | "SELECT" | "SUB" | "FUNCTION" | "TRY" | "WHILE") {
            self.at += 1;
        }
        match word.as_str() {
            "IF" => self.end_if(),
            "SELECT" => match self.blocks.pop() {
                Some(Open { block: Block::Select { next, ends, .. }, .. }) => {
                    next.into_iter().chain(ends).for_each(|j| self.land(j));
                    Ok(())
                }
                other => {
                    self.blocks.extend(other);
                    self.wrong_end("END SELECT")
                }
            },
            "TRY" => match self.blocks.pop() {
                Some(Open { block: Block::Try { end: Some(end), .. }, .. }) => {
                    self.land(end);
                    Ok(())
                }
                Some(Open { block: Block::Try { .. }, .. }) => self.fail("this TRY has no CATCH"),
                other => {
                    self.blocks.extend(other);
                    self.wrong_end("END TRY")
                }
            },
            "WHILE" => self.wend("END WHILE"),
            "SUB" | "FUNCTION" => self.end_routine(&word),
            _ => {
                if self.is_end() {
                    self.put(Op::Num(0.0));
                } else {
                    self.expect(Kind::Num)?;
                }
                self.put(Op::End);
                Ok(())
            }
        }
    }

    // ---- SUB, FUNCTION and jumps ----

    fn routine(&mut self) -> Res<()> {
        if let Some(b) = self.blocks.last() {
            return self.fail(format!("a SUB or FUNCTION cannot begin inside of the {} of line {}", self.title(&b.block), b.line));
        }
        let name = self.name("a name")?;
        let params = self.params()?;
        let Some(Known { number, is_function, .. }) = self.names.routines.get(&name).cloned() else { return self.fail("a SUB begins a line") };
        let skip = self.put(Op::Jump(NOWHERE));
        let mut scope = Scope::default();
        let result = is_function.then(|| name.clone());
        for (i, n) in result.into_iter().chain(params.iter().map(|p| if p.is_array { format!("{}(", p.name) } else { p.name.clone() })).enumerate() {
            if scope.vars.insert(n, Var::Local(i as u32)).is_some() {
                return self.fail(format!("a parameter is called like the FUNCTION {name}"));
            }
            scope.locals += 1;
        }
        self.code.routines[number as usize] =
            Routine { name: name.clone(), start: self.here(), params: params.len() as u32, locals: scope.locals, is_function, is_text: name.ends_with('$') };
        self.sub = Some(Inside { name, is_function, scope });
        self.open(Block::Routine { skip, number })
    }

    fn end_routine(&mut self, what: &str) -> Res<()> {
        let Some(Open { block: Block::Routine { skip, number }, .. }) = self.blocks.last() else { return self.wrong_end(&format!("END {what}")) };
        let (skip, number) = (*skip, *number);
        if self.sub.as_ref().is_some_and(|s| s.is_function) != (what == "FUNCTION") {
            return self.wrong_end(&format!("END {what}"));
        }
        self.put(Op::Leave);
        self.blocks.pop();
        if let Some(mut s) = self.sub.take() {
            self.jumps(&mut s.scope)?;
            self.code.routines[number as usize].locals = s.scope.locals;
        }
        self.land(skip);
        Ok(())
    }

    /// Whether the `(` here holds all arguments: nothing follows its `)`.
    fn in_parentheses(&self) -> bool {
        let mut depth = 0;
        for i in self.at..self.toks.len() {
            match &self.toks[i].0 {
                Tok::Sign("(") => depth += 1,
                Tok::Sign(")") if depth == 1 => {
                    let after = self.toks.get(i + 1).map_or(&Tok::Line, |t| &t.0);
                    return matches!(after, Tok::Line | Tok::Next) || matches!(after, Tok::Word(w) if w == "ELSE");
                }
                Tok::Sign(")") => depth -= 1,
                Tok::Line | Tok::Next => return false,
                _ if depth == 0 => return false,
                _ => {}
            }
        }
        false
    }

    /// A SUB with its arguments, as a statement.
    fn call(&mut self, name: &str) -> Res<()> {
        let Some(r) = self.names.routines.get(name).cloned() else { return self.fail(format!("there is no SUB {name}")) };
        if r.is_function {
            return self.fail(format!("{name} is a FUNCTION: use its result, such as x = {name}(...)"));
        }
        let closed = self.in_parentheses();
        if closed {
            self.at += 1;
        }
        self.pass(name, &r.params, closed)?;
        self.put(Op::Call(r.number));
        Ok(())
    }

    fn pass(&mut self, name: &str, params: &[Param], closed: bool) -> Res<()> {
        let is_over = |c: &Self| if closed { c.is_sign(")") } else { c.is_end() };
        for (i, p) in params.iter().enumerate() {
            if is_over(self) || (i > 0 && !self.eat(",")) {
                return self.fail(format!("{name} needs {} arguments, not {i}", params.len()));
            }
            if p.is_array { self.array(kind_of(&p.name))? } else { self.expect(kind_of(&p.name))? }
        }
        if !is_over(self) {
            return self.fail(format!("{name} takes {} arguments: {} is too much", params.len(), self.seen()));
        }
        if closed { self.want(")") } else { Ok(()) }
    }

    /// The array itself, `a()` or `a`.
    fn array(&mut self, kind: Kind) -> Res<()> {
        let is_text = self.any_array()?;
        if is_text != (kind == Kind::Text) {
            return self.fail(if is_text { "an array of numbers is needed here" } else { "an array of texts is needed here" });
        }
        Ok(())
    }

    fn any_array(&mut self) -> Res<bool> {
        let name = self.name("an array")?;
        if self.eat("(") {
            self.want(")")?;
        }
        let is_text = kind_of(&name) == Kind::Text;
        let v = self.var(&format!("{name}("));
        self.put(Op::LoadArray(v, is_text));
        Ok(is_text)
    }

    fn r#return(&mut self) -> Res<()> {
        if self.is_end() {
            self.put(Op::Return);
            return Ok(());
        }
        let Some(name) = self.sub.as_ref().filter(|s| s.is_function).map(|s| s.name.clone()) else {
            return self.fail("only a FUNCTION can RETURN a value");
        };
        self.expect(kind_of(&name))?;
        if name.ends_with('%') {
            self.put(Op::Round);
        }
        self.put(Op::Store(Var::Local(0)));
        self.put(Op::Leave);
        Ok(())
    }

    fn label(&mut self) -> Res<String> {
        let label = match self.peek() {
            Tok::Num(n) => crate::value::show(*n),
            Tok::Word(w) => w.clone(),
            _ => return self.fail(format!("a label is missing before {}", self.seen())),
        };
        self.at += 1;
        Ok(label)
    }

    fn jump_to(&mut self, op: Op) -> Res<()> {
        let line = self.line();
        let label = self.label()?;
        let op = self.put(op);
        self.scope().jumps.push((op, label, line));
        Ok(())
    }

    fn on(&mut self) -> Res<()> {
        if self.is_word("ERROR") {
            return self.fail("ON ERROR is written TRY ... CATCH ... END TRY here");
        }
        self.expect(Kind::Num)?;
        let gosub = self.eat_word("GOSUB");
        if !gosub {
            self.want_word("GOTO")?;
        }
        let choose = self.put(Op::Stop);
        let mut count = 0u16;
        loop {
            self.jump_to(Op::Jump(NOWHERE))?;
            count = count.saturating_add(1);
            if !self.eat(",") {
                break;
            }
        }
        if count > 1000 {
            return self.fail("these are too many labels");
        }
        self.code.ops[choose as usize] = Op::Choose { count, gosub };
        Ok(())
    }

    // ---- expressions ----

    fn expect(&mut self, kind: Kind) -> Res<()> {
        let line = self.line();
        let own = self.expression()?;
        same_kind(line, own, kind)
    }

    fn expression(&mut self) -> Res<Kind> {
        self.binary(0)
    }

    /// Without comparisons and what binds less, for CASE.
    fn additive(&mut self, kind: Kind) -> Res<()> {
        let line = self.line();
        let own = self.binary(5)?;
        same_kind(line, own, kind)
    }

    fn comparison(&self) -> Option<Two> {
        let Tok::Sign(s) = self.peek() else { return None };
        Some(match *s {
            "=" => Two::Same,
            "<>" => Two::Differs,
            "<" => Two::Less,
            ">" => Two::More,
            "<=" => Two::LessSame,
            ">=" => Two::MoreSame,
            _ => return None,
        })
    }

    /// The operator that stands here, and how strongly it binds.
    fn operator(&self) -> Option<(Two, u8)> {
        if let Some(two) = self.comparison() {
            return Some((two, 4));
        }
        Some(match self.peek() {
            Tok::Word(w) => match w.as_str() {
                "XOR" => (Two::Xor, 0),
                "OR" => (Two::Or, 1),
                "AND" => (Two::And, 2),
                "MOD" => (Two::Mod, 7),
                _ => return None,
            },
            Tok::Sign(s) => match *s {
                "&" => (Two::Join, 5),
                "+" => (Two::Add, 6),
                "-" => (Two::Sub, 6),
                "\\" => (Two::Whole, 8),
                "*" => (Two::Mul, 9),
                "/" => (Two::Div, 9),
                "^" => (Two::Pow, 11),
                _ => return None,
            },
            _ => return None,
        })
    }

    /// Operators that bind at least as strongly as `least`.
    fn binary(&mut self, least: u8) -> Res<Kind> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return self.fail("this is too deep: too many parentheses inside each other");
        }
        let mut left = self.unary()?;
        while let Some((two, strength)) = self.operator().filter(|o| o.1 >= least) {
            let line = self.line();
            self.at += 1;
            let right = self.binary(strength + 1)?;
            let same = left == right;
            left = match two {
                Two::Join => Kind::Text,
                Two::Same | Two::Differs | Two::Less | Two::More | Two::LessSame | Two::MoreSame if same => Kind::Num,
                Two::Add if same => left,
                _ if same && left == Kind::Num => Kind::Num,
                _ if !same => return Err(Problem::new(line, "a number and a text do not go together here; use VAL(text$), STR$(number), or & to join")),
                _ => return Err(Problem::new(line, "this works only with numbers")),
            };
            self.put(Op::Two(two));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn unary(&mut self) -> Res<Kind> {
        let line = self.line();
        // `-2 ^ 2` is -4, and `NOT a = b` is NOT (a = b).
        let (op, least) = if self.eat("-") {
            (Op::Neg, 10)
        } else if self.eat_word("NOT") {
            (Op::Not, 3)
        } else if self.eat("+") {
            let kind = self.binary(10)?;
            same_kind(line, kind, Kind::Num)?;
            return Ok(kind);
        } else {
            return self.primary();
        };
        let kind = self.binary(least)?;
        same_kind(line, kind, Kind::Num)?;
        self.put(op);
        Ok(Kind::Num)
    }

    fn primary(&mut self) -> Res<Kind> {
        match self.peek().clone() {
            Tok::Num(n) => {
                self.at += 1;
                self.put(Op::Num(n));
                Ok(Kind::Num)
            }
            Tok::Text(s) => {
                self.at += 1;
                let t = self.text(s);
                self.put(Op::Text(t));
                Ok(Kind::Text)
            }
            Tok::Sign("(") => {
                self.at += 1;
                let kind = self.expression()?;
                self.want(")")?;
                Ok(kind)
            }
            Tok::Word(w) => {
                if let Some((f, takes)) = Function::find(&w) {
                    self.at += 1;
                    let n = if self.is_sign("(") && !takes.is_empty() { self.arguments(takes, &w)? } else { self.none(takes, &w)? };
                    self.put(Op::Function(f, n));
                    return Ok(kind_of(&w));
                }
                let name = self.name("a value")?;
                if let Some(r) = self.names.routines.get(&name).cloned() {
                    return self.use_function(&name, &r);
                }
                let is_text = kind_of(&name) == Kind::Text;
                if self.is_sign("(") {
                    self.is_array(&name)?;
                    let n = self.indices()?;
                    let v = self.var(&format!("{name}("));
                    self.put(Op::Element(v, n));
                    return Ok(kind_of(&name));
                }
                let v = self.var(&name);
                self.put(Op::Load(v, is_text));
                Ok(kind_of(&name))
            }
            _ => self.fail(format!("a value is missing before {}", self.seen())),
        }
    }

    fn use_function(&mut self, name: &str, r: &Known) -> Res<Kind> {
        if !r.is_function {
            return self.fail(format!("{name} is a SUB and has no result"));
        }
        if self.eat("(") {
            self.pass(name, &r.params, true)?;
        } else if self.sub.as_ref().is_some_and(|s| s.name == name) {
            // Inside of the FUNCTION its name is the result so far.
            self.put(Op::Load(Var::Local(0), name.ends_with('$')));
            return Ok(kind_of(name));
        } else if !r.params.is_empty() {
            return self.fail(format!("{name} needs its arguments in parentheses"));
        }
        self.put(Op::Call(r.number));
        Ok(kind_of(name))
    }

    /// A function without parentheses.
    fn none(&mut self, takes: &str, name: &str) -> Res<u8> {
        if self.eat("(") {
            self.want(")")?;
        }
        if takes.is_empty() || takes.starts_with('[') { Ok(0) } else { self.fail(format!("{name} needs its arguments in parentheses")) }
    }

    /// The arguments of a function or command of the language, see [`crate::words`].
    fn arguments(&mut self, takes: &str, name: &str) -> Res<u8> {
        let is_function = Function::find(name).is_some();
        let closed = is_function || (self.is_sign("(") && self.in_parentheses());
        if closed {
            self.want("(")?;
        }
        let is_over = |c: &Self| if closed { c.is_sign(")") } else { c.is_end() };
        let usage = || crate::words::help(name).first().map_or(String::new(), |h| h.0.into());
        let mut n = 0u8;
        if takes == "?" {
            // INSTR may have a number in front.
            let first = self.expression()?;
            for _ in 0..if first == Kind::Num { 2 } else { 1 } {
                self.want(",")?;
                self.expect(Kind::Text)?;
                n += 1;
            }
            self.want(")")?;
            return Ok(n + 1);
        }
        let mut left = takes.chars().peekable();
        let mut can_end = false;
        let mut last = 's';
        loop {
            if left.peek() == Some(&'[') {
                left.next();
                can_end = true;
            }
            if left.peek() == Some(&'*') {
                can_end = true;
            } else if let Some(c) = left.next() {
                last = c;
            } else {
                break;
            }
            if is_over(self) && (can_end || takes.is_empty()) {
                break;
            }
            if is_over(self) || (n > 0 && !self.eat(",")) {
                return self.fail(format!("{name} is written {}", usage()));
            }
            match last {
                'a' => _ = self.any_array()?,
                's' => self.expect(Kind::Text)?,
                _ => self.expect(Kind::Num)?,
            }
            n += 1;
            if n >= 100 {
                return self.fail("these are too many arguments");
            }
        }
        if !is_over(self) {
            return self.fail(format!("{name} is written {}", usage()));
        }
        if closed {
            self.want(")")?;
        }
        Ok(n)
    }
}

const KINDS: &str = "there is no AS here: a name that ends with $ is for text, one with % for whole numbers, others are for numbers";

fn same_kind(line: u32, own: Kind, wanted: Kind) -> Res<()> {
    match (own, wanted) {
        (Kind::Num, Kind::Text) => Err(Problem::new(line, "a text is needed here, and this is a number; STR$(number) makes a text of it")),
        (Kind::Text, Kind::Num) => Err(Problem::new(line, "a number is needed here, and this is a text; VAL(text$) makes a number of it")),
        _ => Ok(()),
    }
}

fn no_label(line: u32, label: &str) -> Problem {
    Problem::new(line, format!("there is no label {label}"))
}
