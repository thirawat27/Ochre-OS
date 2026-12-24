//! Goes through the steps of a script.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use crate::code::{Code, Op, Out, Print, Two, Var};
use crate::compile::{Names, Problem};
use crate::files::Files;
use crate::value::{Array, Fault, Res, Text, Value, check_length, number, real, say, whole};
use crate::{MAX_CALLS, MAX_ELEMENTS, MAX_TEXT, System};

/// How a script ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// It came to its end.
    Done,
    /// END, with the result for whoever started it.
    End(i32),
    Failed(Problem),
    /// Ctrl+C.
    Stopped,
}

/// Steps between two looks at whether the user wants it to end.
const PATIENCE: u32 = 256;
/// Width of the columns that a comma in PRINT goes to.
const ZONE: usize = 14;
/// Wider lines are a mistake.
const MAX_COLUMN: usize = 10_000;

/// A SUB or FUNCTION that runs: where it goes on afterwards, and what was there before.
#[derive(Debug)]
struct Frame {
    back: u32,
    base: usize,
    stack: usize,
    gosubs: usize,
    routine: u32,
}

/// What functions and commands remember.
#[derive(Debug, Default)]
pub struct Memory {
    pub args: Vec<String>,
    pub files: Files,
    /// The result of the last program.
    pub status: i32,
    /// The names that DIR$ has not told yet.
    pub names: VecDeque<String>,
    pub random: Option<u64>,
    pub error: String,
    pub error_line: u32,
    /// Where the cursor is, for TAB and commas.
    pub column: usize,
}

/// A script, or lines that are typed one after the other: variables stay from one to the next.
#[derive(Debug, Default)]
pub struct Basic {
    names: Names,
    code: Code,
    globals: Vec<Value>,
    locals: Vec<Value>,
    /// Where the variables of the SUB that runs begin.
    base: usize,
    stack: Vec<Value>,
    frames: Vec<Frame>,
    /// Where GOSUBs come back to.
    gosubs: Vec<u32>,
    pc: u32,
    ticks: u32,
    /// The next one for READ.
    data: usize,
    memory: Memory,
}

impl Basic {
    /// The first of `args` is the script itself.
    pub fn new(args: Vec<String>) -> Self {
        Self { memory: Memory { args, ..Memory::default() }, ..Self::default() }
    }

    /// Reads a script or some lines more, and tells where they begin.
    pub fn add(&mut self, source: &str) -> Result<u32, Problem> {
        self.names.add(&mut self.code, source)
    }

    /// Runs from there to the end.
    pub fn run(&mut self, from: u32, system: &mut dyn System) -> Ended {
        self.globals.resize(self.code.globals as usize, Value::Empty);
        self.pc = from;
        let ended = loop {
            if let Err(f) = self.go_on(system) {
                match f {
                    Fault::Stopped => break Ended::Stopped,
                    Fault::End(code) => break Ended::End(code),
                    Fault::Say(text) => {
                        let line = self.code.lines.get(self.pc.saturating_sub(1) as usize).copied().unwrap_or(0);
                        if !self.catch() {
                            break Ended::Failed(Problem::new(line, text));
                        }
                        (self.memory.error, self.memory.error_line) = (text, line);
                    }
                }
            } else {
                break Ended::Done;
            }
        };
        self.stack.clear();
        self.frames.clear();
        self.gosubs.clear();
        self.locals.clear();
        self.base = 0;
        ended
    }

    /// Closes the files. What could not be written is an error.
    pub fn finish(&mut self) -> Result<(), String> {
        self.memory.files.close_all().map_err(|f| if let Fault::Say(t) = f { t } else { String::new() })
    }

    /// Goes back to the innermost TRY around the step that failed.
    fn catch(&mut self) -> bool {
        loop {
            let at = self.pc.saturating_sub(1);
            let (stack, gosubs) = self.frames.last().map_or((0, 0), |f| (f.stack, f.gosubs));
            if let Some(g) = self.code.guards.iter().find(|g| (g.from..g.end).contains(&at)) {
                self.stack.truncate(stack);
                self.pc = g.to;
                return true;
            }
            if self.gosubs.len() > gosubs {
                self.pc = self.gosubs.pop().unwrap_or(0);
            } else if let Some(f) = self.frames.pop() {
                self.locals.truncate(self.base);
                (self.pc, self.base) = (f.back, f.base);
            } else {
                return false;
            }
        }
    }

    fn pop(&mut self) -> Value {
        self.stack.pop().unwrap_or_default()
    }

    fn slot(&mut self, v: Var) -> Res<&mut Value> {
        let slot = match v {
            Var::Global(i) => self.globals.get_mut(i as usize),
            Var::Local(i) => self.locals.get_mut(self.base + i as usize),
        };
        slot.ok_or_else(|| Fault::Say("this variable is not there any more".into()))
    }

    fn array(&mut self, v: Var) -> Res<Rc<RefCell<Array>>> {
        match self.slot(v)? {
            Value::Array(a) => Ok(a.clone()),
            _ => say("the array has no size yet: write DIM first"),
        }
    }

    /// An element, whose indices are on the stack.
    fn element(&mut self, v: Var, n: u8, keep: bool) -> Res<Value> {
        let a = self.array(v)?;
        let a = a.borrow();
        let from = self.stack.len().saturating_sub(n.into());
        let value = a.data[a.place(&self.stack[from..])?].clone();
        if !keep {
            self.stack.truncate(from);
        }
        Ok(match value {
            Value::Empty if a.is_text => Value::Text(Text::EMPTY),
            Value::Empty => Value::Num(0.0),
            v => v,
        })
    }

    fn calls(&self) -> Res<()> {
        if self.frames.len() + self.gosubs.len() < MAX_CALLS {
            return Ok(());
        }
        let name = self.frames.last().and_then(|f| self.code.routines.get(f.routine as usize)).map_or("GOSUB", |r| &r.name);
        say(format!("{MAX_CALLS} calls are inside each other; does {name} call itself without end?"))
    }

    fn check(&mut self, system: &mut dyn System) -> Res<()> {
        self.ticks = 0;
        if system.stopped() { Err(Fault::Stopped) } else { Ok(()) }
    }

    /// Goes through steps until the end or an error.
    fn go_on(&mut self, system: &mut dyn System) -> Res<()> {
        loop {
            self.ticks += 1;
            if self.ticks >= PATIENCE {
                self.check(system)?;
            }
            let Some(op) = self.code.ops.get(self.pc as usize).copied() else { return Ok(()) };
            self.pc += 1;
            match op {
                Op::Num(n) => self.stack.push(Value::Num(n)),
                Op::Text(i) => {
                    let v = Value::text(self.code.texts.get(i as usize).map_or("", String::as_str))?;
                    self.stack.push(v);
                }
                Op::Load(v, is_text) => {
                    let value = match self.slot(v)? {
                        Value::Empty if is_text => Value::Text(Text::EMPTY),
                        Value::Empty => Value::Num(0.0),
                        v => v.clone(),
                    };
                    self.stack.push(value);
                }
                Op::Store(v) => {
                    let value = self.pop();
                    *self.slot(v)? = value;
                }
                Op::LoadArray(v, is_text) => {
                    let slot = self.slot(v)?;
                    if !matches!(slot, Value::Array(_)) {
                        *slot = Value::Array(Rc::new(RefCell::new(Array::none(is_text))));
                    }
                    let a = slot.clone();
                    self.stack.push(a);
                }
                Op::Element(v, n) => {
                    let value = self.element(v, n, false)?;
                    self.stack.push(value);
                }
                Op::KeepElement(v, n, _) => {
                    let value = self.element(v, n, true)?;
                    self.stack.push(value);
                }
                Op::StoreElement(v, n) => {
                    let value = self.pop();
                    let a = self.array(v)?;
                    let from = self.stack.len().saturating_sub(n.into());
                    let place = a.borrow().place(&self.stack[from..])?;
                    self.stack.truncate(from);
                    a.borrow_mut().data[place] = value;
                }
                Op::Dim { var, dims, is_text, keep } => self.dim(var, dims, is_text, keep)?,
                Op::Neg => {
                    let n = self.pop().num()?;
                    self.stack.push(Value::Num(-n));
                }
                Op::Not => {
                    let n = self.pop().whole()?;
                    self.stack.push(Value::Num(!n as f64));
                }
                Op::Round => {
                    let n = self.pop().whole()?;
                    self.stack.push(Value::Num(n as f64));
                }
                Op::Two(two) => {
                    let (b, a) = (self.pop(), self.pop());
                    self.stack.push(calculate(two, a, b)?);
                }
                Op::Jump(to) => self.pc = to,
                Op::JumpFalse(to) => {
                    if self.pop().num()? == 0.0 {
                        self.pc = to;
                    }
                }
                Op::ForStep => {
                    if self.stack.last().is_some_and(|v| matches!(v, Value::Num(0.0))) {
                        return say("STEP is 0, so this would never end");
                    }
                }
                Op::ForTest { var, limit, to } => {
                    let (now, limit, step) = (self.slot(var)?.num()?, self.slot(limit)?.num()?, self.slot(after(limit))?.num()?);
                    if if step < 0.0 { now < limit } else { now > limit } {
                        self.pc = to;
                    }
                }
                Op::ForNext { var, limit } => {
                    let now = self.slot(var)?.num()? + self.slot(after(limit))?.num()?;
                    *self.slot(var)? = real(now)?;
                }
                Op::Choose { count, gosub } => {
                    let n = self.pop().whole()?;
                    let after = self.pc + u32::from(count);
                    let jump = usize::try_from(n).ok().filter(|n| (1..=count.into()).contains(n)).and_then(|n| self.code.ops.get(self.pc as usize + n - 1));
                    match jump.copied() {
                        Some(Op::Jump(to)) => {
                            if gosub {
                                self.calls()?;
                                self.gosubs.push(after);
                            }
                            self.pc = to;
                        }
                        _ => self.pc = after,
                    }
                }
                Op::Gosub(to) => {
                    self.calls()?;
                    self.gosubs.push(self.pc);
                    self.pc = to;
                }
                Op::Return => {
                    if self.gosubs.len() > self.frames.last().map_or(0, |f| f.gosubs) {
                        self.pc = self.gosubs.pop().unwrap_or(0);
                    } else if self.frames.is_empty() {
                        return say("RETURN without GOSUB");
                    } else {
                        self.leave();
                    }
                }
                Op::Leave => self.leave(),
                Op::Call(number) => self.call(number)?,
                Op::Function(f, n) => {
                    let value = self.memory.function(&mut self.stack, f, n, system)?;
                    self.stack.push(value);
                    if f.may_wait() {
                        self.check(system)?;
                    }
                }
                Op::Command(c, n) => {
                    self.memory.command(&mut self.stack, c, n, system)?;
                    self.check(system)?;
                }
                Op::Print(how, out) => self.print(how, out, system)?,
                Op::Input { first, kinds } => self.input(first, kinds, system)?,
                Op::LineInput => {
                    let line = self.typed(system)?;
                    let v = Value::text(line)?;
                    self.stack.push(v);
                }
                Op::FileField(is_text) => {
                    let n = self.pop().whole()?;
                    let field = self.memory.files.field(n)?;
                    let v = if is_text {
                        Value::text(field)?
                    } else {
                        match number(&field) {
                            Some(n) => Value::Num(n),
                            None => return say(format!("the file has \"{}\" where a number is needed", short(&field))),
                        }
                    };
                    self.stack.push(v);
                }
                Op::FileLine => {
                    let n = self.pop().whole()?;
                    let line = self.memory.files.line(n)?;
                    let v = Value::text(line)?;
                    self.stack.push(v);
                }
                Op::Open(mode) => {
                    let (n, path) = (self.pop().whole()?, self.pop().into_text()?);
                    self.memory.files.open(n, path.str(), mode, system)?;
                }
                Op::Close => {
                    let n = self.pop().whole()?;
                    self.memory.files.close(n)?;
                }
                Op::CloseAll => self.memory.files.close_all()?,
                Op::Read(is_text) => {
                    let Some((item, _)) = self.code.data.get(self.data) else { return say("READ found no more DATA") };
                    let v = if is_text {
                        Value::text(item.as_str())?
                    } else {
                        match number(item) {
                            Some(n) => Value::Num(n),
                            None => return say(format!("DATA has \"{}\" where READ needs a number", short(item))),
                        }
                    };
                    self.data += 1;
                    self.stack.push(v);
                }
                Op::Restore(to) => self.data = to as usize,
                Op::End => {
                    let n = self.pop().whole()?;
                    if !(0..=255).contains(&n) {
                        return say("the result after END goes from 0 to 255");
                    }
                    return Err(Fault::End(n as i32));
                }
                Op::Stop => return Ok(()),
            }
        }
    }

    fn dim(&mut self, var: Var, dims: u8, is_text: bool, keep: bool) -> Res<()> {
        let from = self.stack.len().saturating_sub(2 * usize::from(dims));
        let mut sizes = Vec::new();
        for pair in self.stack.split_off(from).chunks(2) {
            let [low, high] = pair else { break };
            sizes.push((low.whole()?, high.whole()?));
        }
        let slot = self.slot(var)?;
        match slot {
            // Who gave this array to a SUB sees the new size as well.
            Value::Array(a) => {
                let mut a = a.borrow_mut();
                if !keep {
                    // Two large ones at the same time could be too much.
                    *a = Array::none(is_text);
                }
                a.replace(Array::new(is_text, &sizes)?, keep)
            }
            slot => {
                *slot = Value::Array(Rc::new(RefCell::new(Array::new(is_text, &sizes)?)));
                Ok(())
            }
        }
    }

    fn call(&mut self, number: u32) -> Res<()> {
        self.calls()?;
        let Some(r) = self.code.routines.get(number as usize) else { return say("this SUB is not there any more") };
        let (start, params, locals, is_function) = (r.start, r.params as usize, r.locals as usize, r.is_function);
        let base = self.locals.len();
        if base + locals > MAX_ELEMENTS {
            return say("the SUBs use too many variables");
        }
        self.locals.resize(base + locals, Value::Empty);
        for i in (0..params).rev() {
            self.locals[base + usize::from(is_function) + i] = self.stack.pop().unwrap_or_default();
        }
        self.frames.push(Frame { back: self.pc, base: self.base, stack: self.stack.len(), gosubs: self.gosubs.len(), routine: number });
        (self.base, self.pc) = (base, start);
        Ok(())
    }

    fn leave(&mut self) {
        let Some(f) = self.frames.pop() else { return };
        self.stack.truncate(f.stack);
        self.gosubs.truncate(f.gosubs);
        if let Some(r) = self.code.routines.get(f.routine as usize).filter(|r| r.is_function) {
            let result = match self.locals.get_mut(self.base).map(std::mem::take) {
                Some(Value::Empty) | None if r.is_text => Value::Text(Text::EMPTY),
                Some(Value::Empty) | None => Value::Num(0.0),
                Some(v) => v,
            };
            self.stack.push(result);
        }
        self.locals.truncate(self.base);
        (self.base, self.pc) = (f.base, f.back);
    }

    fn print(&mut self, how: Print, out: Out, system: &mut dyn System) -> Res<()> {
        let file = match out {
            Out::Screen => None,
            Out::File(v) => Some(self.slot(v)?.whole()?),
        };
        let column = match file {
            Some(n) => self.memory.files.column(n)?,
            None => &mut self.memory.column,
        };
        let now = *column;
        let text = match how {
            Print::Value => self.pop().show()?,
            Print::Line => Text::new("\n")?,
            Print::Zone => Text::new(" ".repeat(ZONE - now % ZONE))?,
            Print::Tab | Print::Spaces => {
                let n = self.pop().whole()?;
                let Some(n) = usize::try_from(n).ok().filter(|n| *n <= MAX_COLUMN) else { return say(format!("the column has to be from 0 to {MAX_COLUMN}")) };
                match how {
                    Print::Spaces => Text::new(" ".repeat(n))?,
                    // Columns count from 1. Further right than that, it is the next line.
                    _ if n > now => Text::new(" ".repeat(n - 1 - now))?,
                    _ => Text::new(format!("\n{}", " ".repeat(n.saturating_sub(1))))?,
                }
            }
        };
        let column = match file {
            Some(n) => self.memory.files.column(n)?,
            None => &mut self.memory.column,
        };
        let s = text.str();
        *column = s.rfind('\n').map_or(now, |_| 0) + s[s.rfind('\n').map_or(0, |i| i + 1)..].chars().filter(|c| !is_mark(*c)).count();
        match file {
            Some(n) => self.memory.files.write(n, s),
            None => Ok(system.print(s)?),
        }
    }

    /// A line from the user.
    fn typed(&mut self, system: &mut dyn System) -> Res<String> {
        let line = system.read_line(MAX_TEXT);
        self.memory.column = 0;
        self.check(system)?;
        line?.ok_or_else(|| Fault::Say("there is no more input".into()))
    }

    fn input(&mut self, first: Var, kinds: u32, system: &mut dyn System) -> Res<()> {
        let kinds = self.code.texts.get(kinds as usize).cloned().unwrap_or_default();
        loop {
            let line = self.typed(system)?;
            // A single text may have commas in it.
            let fields = if kinds == "s" { vec![line] } else { fields(&line) };
            let complaint = if fields.len() != kinds.len() {
                format!("Please type {} values with commas between them.", kinds.len())
            } else {
                let values: Option<Vec<Value>> =
                    fields.iter().zip(kinds.chars()).map(|(f, k)| if k == 's' { Value::text(f.as_str()).ok() } else { number(f).map(Value::Num) }).collect();
                match values {
                    Some(values) => {
                        for (i, v) in values.into_iter().enumerate() {
                            *self.slot(later(first, i as u32))? = v;
                        }
                        return Ok(());
                    }
                    None => "Please type a number.".into(),
                }
            };
            system.print(&format!("{complaint}\n? "))?;
        }
    }
}

fn later(v: Var, by: u32) -> Var {
    match v {
        Var::Global(i) => Var::Global(i + by),
        Var::Local(i) => Var::Local(i + by),
    }
}

/// The variable with the step of a FOR is behind the one with its limit.
fn after(limit: Var) -> Var {
    later(limit, 1)
}

/// The beginning of a text, for a message.
pub fn short(s: &str) -> String {
    let mut t: String = s.chars().take(40).collect();
    if t.len() < s.len() {
        t.push('…');
    }
    t
}

/// Marks above and below other characters take no column.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}' | '\u{200b}'..='\u{200d}' | '\u{fe0f}')
}

/// The first value of a line and what follows its comma.
pub fn field(line: &str) -> (String, Option<&str>) {
    let s = line.trim_start();
    let quoted = s.strip_prefix('"').and_then(|q| q.split_once('"')).filter(|(_, after)| after.trim_start().is_empty() || after.trim_start().starts_with(','));
    let (value, after) = match quoted {
        Some((v, after)) => (v.to_owned(), after),
        None => {
            let n = s.find(',').unwrap_or(s.len());
            (s[..n].trim_end().to_owned(), &s[n..])
        }
    };
    (value, after.trim_start().strip_prefix(','))
}

fn fields(line: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut rest = Some(line);
    while let Some(r) = rest {
        let (f, after) = field(r);
        all.push(f);
        rest = after;
    }
    all
}

fn calculate(two: Two, a: Value, b: Value) -> Res<Value> {
    if two == Two::Join || (two == Two::Add && matches!(a, Value::Text(_))) {
        let (a, b) = (a.show()?, b.show()?);
        // Appending nothing costs nothing.
        if b.str().is_empty() {
            return Ok(Value::Text(a));
        }
        check_length(a.str().len() + b.str().len())?;
        return Value::text([a.str(), b.str()].concat());
    }
    if let (Value::Text(x), Value::Text(y)) = (&a, &b) {
        let order = x.str().cmp(y.str());
        return Ok(Value::truth(match two {
            Two::Same => order.is_eq(),
            Two::Differs => order.is_ne(),
            Two::Less => order.is_lt(),
            Two::More => order.is_gt(),
            Two::LessSame => order.is_le(),
            Two::MoreSame => order.is_ge(),
            _ => return say("a number is needed here"),
        }));
    }
    let (x, y) = (a.num()?, b.num()?);
    let bits = |f: fn(i64, i64) -> i64| Ok(Value::Num(f(whole(x)?, whole(y)?) as f64));
    match two {
        Two::Add | Two::Join => real(x + y),
        Two::Sub => real(x - y),
        Two::Mul => real(x * y),
        Two::Div | Two::Whole | Two::Mod if y == 0.0 => say("a number was divided by 0"),
        Two::Div => real(x / y),
        Two::Whole => real((x / y).trunc()),
        Two::Mod => real(x % y),
        Two::Pow => real(x.powf(y)),
        Two::And => bits(|x, y| x & y),
        Two::Or => bits(|x, y| x | y),
        Two::Xor => bits(|x, y| x ^ y),
        Two::Same => Ok(Value::truth(x == y)),
        Two::Differs => Ok(Value::truth(x != y)),
        Two::Less => Ok(Value::truth(x < y)),
        Two::More => Ok(Value::truth(x > y)),
        Two::LessSame => Ok(Value::truth(x <= y)),
        Two::MoreSame => Ok(Value::truth(x >= y)),
    }
}
