//! The syntax tree. Names are atoms (interned strings).

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use crate::value::JsStr;

pub type Name = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Ushr,
    Eq,
    Ne,
    SEq,
    SNe,
    Lt,
    Le,
    Gt,
    Ge,
    InstanceOf,
    In,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogOp {
    And,
    Or,
    Nullish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Plus,
    Not,
    BitNot,
    Typeof,
    Void,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Plain,
    Bin(BinOp),
    Log(LogOp),
}

#[derive(Debug)]
pub enum Expr {
    Num(f64),
    Str(JsStr),
    BigInt(String),
    Template(Vec<JsStr>, Vec<Expr>),
    /// The function, the (cooked, raw) parts and the values between them.
    Tagged(Box<Expr>, Vec<(Option<JsStr>, JsStr)>, Vec<Expr>),
    Regex(JsStr, JsStr),
    /// A name and where it is.
    Ident(Name, u32),
    This,
    /// `super` before `.x`, `[x]` or `(...)`.
    Super,
    NewTarget,
    ImportMeta,
    ImportCall(Box<Expr>),
    Null,
    Bool(bool),
    Array(Vec<Option<Expr>>),
    Object(Vec<Prop>),
    Func(Rc<Func>),
    Class(Box<Class>),
    Unary(UnOp, Box<Expr>),
    /// `++` (or `--`), whether before the operand.
    Update {
        inc: bool,
        prefix: bool,
        target: Box<Expr>,
    },
    Binary(BinOp, Box<Expr>, Box<Expr>, u32),
    Logical(LogOp, Box<Expr>, Box<Expr>),
    Assign(AssignOp, Box<Pat>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
        optional: bool,
        /// Source range of the callee (for messages).
        at: (u32, u32),
    },
    New(Box<Expr>, Vec<Expr>, (u32, u32)),
    Member {
        obj: Box<Expr>,
        prop: Key,
        optional: bool,
        at: u32,
    },
    /// `#x in o`.
    PrivateIn(Name, Box<Expr>),
    /// The end of an optional chain: a short-circuit inside gives undefined.
    Chain(Box<Expr>),
    Seq(Vec<Expr>),
    Spread(Box<Expr>),
    Yield(Option<Box<Expr>>, bool),
    Await(Box<Expr>),
    /// Parentheses, kept while they matter: `(a, b) =>`, `(a?.b).c`.
    Paren(Box<Expr>),
    /// `%name(args)`: an operation of the interpreter, only in its own library.
    Intrinsic(String, Vec<Expr>),
}

/// A property key in a member expression, object literal or class.
#[derive(Debug)]
pub enum Key {
    Name(Name),
    Private(Name),
    Computed(Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FnKind {
    Method,
    Get,
    Set,
}

#[derive(Debug)]
pub enum Prop {
    KeyValue(Key, Expr),
    Method(Key, Rc<Func>, FnKind),
    /// `{a = 1}`: only valid when it becomes a pattern.
    Cover(Name, u32, Expr),
    Spread(Expr),
}

/// Binding and assignment targets.
#[derive(Debug)]
pub enum Pat {
    Id(Name, u32),
    /// `{a, b: c = 1, ...rest}`.
    Obj(Vec<(Key, Pat, Option<Expr>)>, Option<Box<Pat>>),
    /// `[a, , b = 2, ...rest]`.
    Arr(Vec<Option<(Pat, Option<Expr>)>>, Option<Box<Pat>>),
    /// A member expression (assignment only).
    Expr(Box<Expr>),
}

#[derive(Debug)]
pub enum Body {
    Block(Vec<Stmt>),
    /// An arrow function's single expression.
    Expr(Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctor {
    No,
    Base,
    Derived,
}

#[derive(Debug)]
pub struct Func {
    pub name: Option<Name>,
    pub params: Vec<(Pat, Option<Expr>)>,
    pub rest: Option<Pat>,
    pub body: Body,
    pub arrow: bool,
    pub is_async: bool,
    pub gener: bool,
    /// Methods, getters and setters have no `prototype`.
    pub method: bool,
    pub ctor: Ctor,
    pub strict: bool,
    /// A function expression's own name is visible inside it.
    pub self_name: bool,
    pub vars: Vec<Name>,
    pub lex: Vec<Lex>,
    /// Source range (`toString`).
    pub src: (u32, u32),
}

#[derive(Debug)]
pub struct ClassMember {
    pub key: Key,
    pub is_static: bool,
    pub kind: MemberKind,
}

#[derive(Debug)]
pub enum MemberKind {
    Method(Rc<Func>, FnKind),
    Field(Option<Expr>),
    /// `static { ... }`.
    Block(Vec<Stmt>, Vec<Lex>, Vec<Name>),
}

#[derive(Debug)]
pub struct Class {
    pub name: Option<Name>,
    pub extends: Option<Expr>,
    pub ctor: Option<Rc<Func>>,
    pub members: Vec<ClassMember>,
    pub src: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclKind {
    Var,
    Let,
    Const,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LexKind {
    Let,
    Const,
    Class,
    Func,
}

/// A name declared in a block.
pub type Lex = (Name, LexKind);

#[derive(Debug)]
pub enum ForInit {
    Decl(DeclKind, Vec<(Pat, Option<Expr>)>),
    Expr(Expr),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Each {
    In,
    Of,
    AwaitOf,
}

#[derive(Debug)]
pub struct Import {
    pub from: JsStr,
    /// (name there, name here); no name there for `* as x`.
    pub names: Vec<(Option<Name>, Name)>,
}

#[derive(Debug)]
pub enum Export {
    /// (name here, name outside).
    Local(Vec<(Name, Name)>),
    /// (name there or `*`, name outside or everything) from another module.
    From(JsStr, Vec<(Option<Name>, Option<Name>)>),
}

#[derive(Debug)]
pub struct Case {
    pub test: Option<Expr>,
    pub body: Vec<Stmt>,
}

#[derive(Debug)]
pub enum Stmt {
    Expr(Expr),
    Decl(DeclKind, Vec<(Pat, Option<Expr>)>),
    Func(Rc<Func>),
    Class(Box<Class>),
    Return(Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    Block(Vec<Stmt>, Vec<Lex>),
    For {
        init: Option<ForInit>,
        test: Option<Expr>,
        update: Option<Expr>,
        body: Box<Stmt>,
    },
    /// `for (x in o)` / `for (const [k, v] of m)`.
    ForEach {
        decl: Option<DeclKind>,
        pat: Pat,
        obj: Expr,
        body: Box<Stmt>,
        each: Each,
    },
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    Break(Option<Name>),
    Continue(Option<Name>),
    Throw(Expr, u32),
    Try {
        block: Box<Stmt>,
        param: Option<Pat>,
        handler: Option<Box<Stmt>>,
        finalizer: Option<Box<Stmt>>,
    },
    Switch(Expr, Vec<Case>, Vec<Lex>),
    Labeled(Name, Box<Stmt>),
    With(Expr, Box<Stmt>),
    Export(Export),
    Empty,
}

/// A parsed script or module: its code as a function, and its links.
pub struct Program {
    pub func: Func,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
}

/// Names bound by a pattern, in order.
pub fn pat_names(p: &Pat, out: &mut Vec<Name>) {
    match p {
        Pat::Id(n, _) => out.push(*n),
        Pat::Obj(props, rest) => {
            props.iter().for_each(|(_, p, _)| pat_names(p, out));
            if let Some(r) = rest {
                pat_names(r, out);
            }
        }
        Pat::Arr(items, rest) => {
            items.iter().flatten().for_each(|(p, _)| pat_names(p, out));
            if let Some(r) = rest {
                pat_names(r, out);
            }
        }
        Pat::Expr(_) => {}
    }
}
