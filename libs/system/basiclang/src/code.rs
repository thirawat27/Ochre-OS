//! The steps that a script becomes.

use crate::words::{Command, Function};

/// Where a variable is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Var {
    Global(u32),
    /// Of the SUB or FUNCTION that runs.
    Local(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Out {
    Screen,
    /// The variable has the number of the file.
    File(Var),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Print {
    /// What is on the stack.
    Value,
    /// To the next zone, after a comma.
    Zone,
    Line,
    /// To a column.
    Tab,
    Spaces,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Two {
    Add,
    Sub,
    Mul,
    Div,
    /// `\`
    Whole,
    Mod,
    Pow,
    /// `&`
    Join,
    And,
    Or,
    Xor,
    Same,
    Differs,
    Less,
    More,
    LessSame,
    MoreSame,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Num(f64),
    /// Text number so of the script.
    Text(u32),
    /// The variable, or `0` or an empty text (`true`) if it has no value.
    Load(Var, bool),
    Store(Var),
    /// The array itself, for a call.
    LoadArray(Var, bool),
    /// An element. So many indices are on the stack.
    Element(Var, u8),
    /// The same, and the indices stay for a [`Op::StoreElement`].
    KeepElement(Var, u8, bool),
    /// The indices are below the value.
    StoreElement(Var, u8),
    /// First and last index of so many dimensions are on the stack.
    Dim {
        var: Var,
        dims: u8,
        is_text: bool,
        keep: bool,
    },
    Neg,
    Not,
    /// To a whole number, for names with `%`.
    Round,
    Two(Two),
    Jump(u32),
    JumpFalse(u32),
    /// Takes the limit and the step from two variables: jumps when the loop is over.
    ForTest {
        var: Var,
        limit: Var,
        to: u32,
    },
    ForNext {
        var: Var,
        limit: Var,
    },
    /// A step of 0 would never end.
    ForStep,
    /// Goes to one of the next so many jumps.
    Choose {
        count: u16,
        gosub: bool,
    },
    Gosub(u32),
    /// RETURN: from GOSUB, or else from the SUB.
    Return,
    /// The end of a SUB or FUNCTION.
    Leave,
    Call(u32),
    Function(Function, u8),
    Command(Command, u8),
    Print(Print, Out),
    /// Reads a line from the user into the variables from this one on. The text says of which kind.
    Input {
        first: Var,
        kinds: u32,
    },
    LineInput,
    /// The file number is on the stack.
    FileField(bool),
    FileLine,
    Open(crate::Mode),
    Close,
    CloseAll,
    Read(bool),
    Restore(u32),
    End,
    /// The end of what was typed or of the script.
    Stop,
}

#[derive(Debug, Clone, Default)]
pub struct Routine {
    pub name: String,
    pub start: u32,
    pub params: u32,
    /// Its variables, the parameters among them. The first one of a FUNCTION is its result.
    pub locals: u32,
    pub is_function: bool,
    pub is_text: bool,
}

/// Between these steps an error goes to `to`.
#[derive(Debug, Clone, Copy)]
pub struct Guard {
    pub from: u32,
    pub end: u32,
    pub to: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Code {
    pub ops: Vec<Op>,
    /// The line of each step.
    pub lines: Vec<u32>,
    pub texts: Vec<String>,
    pub routines: Vec<Routine>,
    pub guards: Vec<Guard>,
    pub data: Vec<(String, bool)>,
    pub globals: u32,
}

impl Code {
    /// How long everything is, for [`Self::back_to`].
    pub fn mark(&self) -> (usize, usize) {
        (self.ops.len(), self.texts.len())
    }

    /// Forgets the steps since then.
    pub fn back_to(&mut self, (ops, texts): (usize, usize)) {
        self.ops.truncate(ops);
        self.lines.truncate(ops);
        self.texts.truncate(texts);
    }
}
