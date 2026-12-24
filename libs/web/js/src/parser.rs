//! Recursive-descent parser with precedence climbing and automatic semicolon
//! insertion. Input nested so deeply that the native stack would run out is
//! refused.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::ast::*;
use crate::heap::Atoms;
use crate::lexer::{Lexer, Tok, Token};
use crate::names;
use crate::value::JsStr;

pub type PResult<T> = Result<T, String>;
/// Parameters and an optional rest parameter.
type Params = (Vec<(Pat, Option<Expr>)>, Option<Pat>);

/// Native stack in use, as an address: compared with one taken earlier it
/// tells how deep the recursion is, whatever each level needs.
#[inline(never)]
pub fn stack_mark() -> usize {
    let here = 0u8;
    core::hint::black_box(&raw const here) as usize
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    Script,
    Module,
    /// The interpreter's own library: `%operations` are allowed.
    Library,
}

/// What is declared in the function being read.
#[derive(Default)]
struct Decls {
    vars: Vec<Name>,
    blocks: Vec<Vec<Lex>>,
}

#[derive(Clone, Copy)]
struct Ctx {
    in_func: bool,
    is_async: bool,
    gener: bool,
    strict: bool,
}

pub struct Parser<'a> {
    lx: Lexer<'a>,
    t: Token,
    /// End of the token before.
    last: usize,
    atoms: &'a mut Atoms,
    cx: Ctx,
    decls: Vec<Decls>,
    base: usize,
    limit: usize,
    module: bool,
    imports: Vec<Import>,
    exports: Vec<Export>,
}

fn overflow() -> String {
    String::from("program nested too deeply")
}

/// Parse a whole script or module. `limit` is the native stack it may use.
pub fn parse(src: &str, goal: Goal, atoms: &mut Atoms, limit: usize) -> PResult<Program> {
    let module = goal == Goal::Module;
    let lx = Lexer { src, i: 0, library: goal == Goal::Library, module };
    let cx = Ctx { in_func: false, is_async: module, gener: false, strict: module };
    let t = Token { tok: Tok::Eof, nl: true, pos: 0, end: 0 };
    let mut p =
        Parser { lx, t, last: 0, atoms, cx, decls: vec![Decls::default()], base: stack_mark(), limit, module, imports: Vec::new(), exports: Vec::new() };
    p.advance(true)?;
    p.decls[0].blocks.push(Vec::new());
    p.directives()?;
    let strict = p.cx.strict;
    let mut out = Vec::new();
    while p.t.tok != Tok::Eof {
        out.push(p.item()?);
    }
    let (vars, lex) = p.close_scope()?;
    let func = Func {
        name: None,
        params: Vec::new(),
        rest: None,
        body: Body::Block(out),
        arrow: false,
        is_async: module,
        gener: false,
        method: true,
        ctor: Ctor::No,
        strict,
        self_name: false,
        vars,
        lex,
        src: (0, src.len() as u32),
    };
    Ok(Program { func, imports: p.imports, exports: p.exports })
}

/// The function `new Function(params, body)` makes, as the only statement of a program.
pub fn parse_function(params: &str, body: &str, head: &str, atoms: &mut Atoms, limit: usize) -> PResult<(Program, String)> {
    // Both parts must be complete on their own: no `*/` or `}) (` tricks.
    parse(&format!("({head} anonymous({params}\n) {{\n}})"), Goal::Script, atoms, limit)?;
    parse(&format!("({head} anonymous() {{\n{body}\n}})"), Goal::Script, atoms, limit)?;
    let src = format!("({head} anonymous({params}\n) {{\n{body}\n}})");
    Ok((parse(&src, Goal::Script, atoms, limit)?, src))
}

impl Parser<'_> {
    /// Read the next token; `regex`: an operand may start here.
    fn advance(&mut self, regex: bool) -> PResult<Token> {
        let t = self.lx.next(regex)?;
        self.last = self.t.end;
        Ok(core::mem::replace(&mut self.t, t))
    }
    /// The token after the current one.
    fn peek(&self) -> PResult<Token> {
        self.lx.clone().next(false)
    }
    /// The current token was read as division where an operand may start.
    fn operand(&mut self) -> PResult<()> {
        if matches!(self.t.tok, Tok::Punct("/" | "/=")) {
            let nl = self.t.nl;
            self.lx.i = self.t.pos;
            self.t = self.lx.next(true)?;
            self.t.nl = nl;
        }
        Ok(())
    }
    fn is(&self, p: &str) -> bool {
        matches!(&self.t.tok, Tok::Punct(q) | Tok::Kw(q) if *q == p)
    }
    fn eat(&mut self, p: &str) -> PResult<bool> {
        let hit = self.is(p);
        if hit {
            self.advance(false)?;
        }
        Ok(hit)
    }
    fn is_name(&mut self, n: Name) -> bool {
        matches!(&self.t.tok, Tok::Ident(s, false) if self.atoms.intern(s) == n)
    }
    fn unexpected(&self) -> String {
        match describe(&self.t.tok) {
            None => String::from("unexpected end of input"),
            Some(d) => format!("unexpected {d} at {}", self.t.pos),
        }
    }
    fn expect(&mut self, p: &str) -> PResult<()> {
        if self.eat(p)? {
            return Ok(());
        }
        Err(match describe(&self.t.tok) {
            None => String::from("unexpected end of input"),
            Some(d) => format!("expected '{p}' but found {d} at {}", self.t.pos),
        })
    }
    /// A statement ends: `;`, or a line break, `}` or the end (automatic insertion).
    fn semi(&mut self) -> PResult<()> {
        if self.eat(";")? || self.is("}") || self.t.tok == Tok::Eof || self.t.nl {
            return Ok(());
        }
        Err(self.unexpected())
    }
    fn deep(&self) -> PResult<()> {
        if self.base.abs_diff(stack_mark()) > self.limit { Err(overflow()) } else { Ok(()) }
    }

    /// Whether the current token can be a variable's name here.
    fn at_ident(&mut self) -> bool {
        let Tok::Ident(s, _) = &self.t.tok else { return false };
        match self.atoms.pin_str(s) {
            names::AWAIT => !self.cx.is_async && !self.module,
            names::YIELD => !self.cx.gener && !self.cx.strict,
            names::LET | names::STATIC => !self.cx.strict,
            _ => true,
        }
    }
    fn ident(&mut self) -> PResult<Name> {
        if !self.at_ident() {
            return Err(self.unexpected());
        }
        match self.advance(false)?.tok {
            Tok::Ident(s, _) => Ok(self.atoms.pin_str(&s)),
            _ => Err(self.unexpected()),
        }
    }
    /// Any name after `.` (keywords allowed), or `#private`.
    fn prop_name(&mut self) -> PResult<Key> {
        let n = match &self.t.tok {
            Tok::Ident(s, _) => Key::Name(self.atoms.pin_str(s)),
            Tok::Kw(k) => Key::Name(self.atoms.pin(k)),
            Tok::Private(s) => Key::Private(self.private(&s.clone())),
            _ => return Err(self.unexpected()),
        };
        self.advance(false)?;
        Ok(n)
    }
    fn private(&mut self, s: &JsStr) -> Name {
        self.atoms.pin(&format!("#{s}"))
    }

    // ---- scopes -------------------------------------------------------------------

    fn open_block(&mut self) {
        if let Some(d) = self.decls.last_mut() {
            d.blocks.push(Vec::new());
        }
    }
    fn close_block(&mut self) -> PResult<Vec<Lex>> {
        let lex = self.decls.last_mut().and_then(|d| d.blocks.pop()).unwrap_or_default();
        let mut seen: Vec<Lex> = lex.clone();
        seen.sort_by_key(|l| l.0);
        for w in seen.windows(2) {
            // Plain functions may be repeated in old code.
            if w[0].0 == w[1].0 && (self.cx.strict || w[0].1 != LexKind::Func || w[1].1 != LexKind::Func) {
                return Err(self.redeclared(w[0].0));
            }
        }
        Ok(lex)
    }
    fn redeclared(&self, n: Name) -> String {
        format!("identifier '{}' has already been declared", self.atoms.list[n as usize].text)
    }
    fn close_scope(&mut self) -> PResult<(Vec<Name>, Vec<Lex>)> {
        let lex = self.close_block()?;
        let mut vars = self.decls.pop().map(|d| d.vars).unwrap_or_default();
        vars.sort_unstable();
        vars.dedup();
        for (n, _) in &lex {
            if vars.binary_search(n).is_ok() {
                return Err(self.redeclared(*n));
            }
        }
        Ok((vars, lex))
    }
    fn declare(&mut self, kind: DeclKind, p: &Pat) {
        let mut names = Vec::new();
        pat_names(p, &mut names);
        let Some(d) = self.decls.last_mut() else { return };
        match kind {
            DeclKind::Var => d.vars.extend(names),
            _ => {
                let k = if kind == DeclKind::Const { LexKind::Const } else { LexKind::Let };
                if let Some(b) = d.blocks.last_mut() {
                    b.extend(names.into_iter().map(|n| (n, k)));
                }
            }
        }
    }
    fn declare_lex(&mut self, n: Name, k: LexKind) {
        let strict = self.cx.strict;
        let Some(d) = self.decls.last_mut() else { return };
        // Functions at the top of a function or script behave like `var`.
        if k == LexKind::Func && d.blocks.len() == 1 && !self.module {
            d.vars.push(n);
        } else if let Some(b) = d.blocks.last_mut() {
            b.push((n, k));
            // In old code a function in a block is also seen outside of it.
            if k == LexKind::Func && !strict && !d.blocks.iter().rev().skip(1).any(|b| b.iter().any(|l| l.0 == n)) {
                d.vars.push(n);
            }
        }
    }

    // ---- statements ---------------------------------------------------------------

    fn directives(&mut self) -> PResult<()> {
        let mut lx = self.lx.clone();
        let mut t = self.t.clone();
        while let Tok::Str(_) = t.tok {
            let text = &self.lx.src[t.pos + 1..t.end - 1];
            t = lx.next(false)?;
            if !(t.nl || matches!(t.tok, Tok::Punct(";" | "}") | Tok::Eof)) {
                break;
            }
            if text == "use strict" {
                self.cx.strict = true;
            }
            if t.tok == Tok::Punct(";") {
                t = lx.next(false)?;
            }
        }
        Ok(())
    }

    fn block(&mut self) -> PResult<Stmt> {
        self.open_block();
        self.expect("{")?;
        let mut out = Vec::new();
        while !self.eat("}")? {
            out.push(self.stmt()?);
        }
        Ok(Stmt::Block(out, self.close_block()?))
    }

    /// A statement, or an import or export at the top of a module.
    fn item(&mut self) -> PResult<Stmt> {
        if self.is("import") && !matches!(self.peek()?.tok, Tok::Punct("(" | ".")) {
            if !self.module {
                return Err(String::from("cannot use import statement outside a module"));
            }
            self.advance(false)?;
            return self.import();
        }
        if self.is("export") && self.module {
            self.advance(false)?;
            return self.export();
        }
        self.stmt()
    }

    fn module_name(&mut self) -> PResult<Name> {
        let n = match &self.t.tok {
            Tok::Ident(s, _) | Tok::Str(s) => self.atoms.pin_str(s),
            Tok::Kw(k) => self.atoms.pin(k),
            _ => return Err(self.unexpected()),
        };
        self.advance(false)?;
        Ok(n)
    }
    fn from(&mut self) -> PResult<JsStr> {
        if !self.is_name(names::FROM) {
            return Err(self.unexpected());
        }
        self.advance(false)?;
        self.specifier()
    }
    fn specifier(&mut self) -> PResult<JsStr> {
        let Tok::Str(s) = self.t.tok.clone() else { return Err(self.unexpected()) };
        self.advance(false)?;
        // `with { type: "json" }` says nothing that is needed here.
        if self.eat("with")? {
            while !self.eat("}")? {
                if self.t.tok == Tok::Eof {
                    return Err(self.unexpected());
                }
                self.advance(false)?;
            }
        }
        self.semi()?;
        Ok(s)
    }

    fn import(&mut self) -> PResult<Stmt> {
        let mut names = Vec::new();
        if matches!(self.t.tok, Tok::Str(_)) {
            let from = self.specifier()?;
            self.imports.push(Import { from, names });
            return Ok(Stmt::Empty);
        }
        if self.at_ident() {
            names.push((Some(names::DEFAULT), self.ident()?));
            if !self.eat(",")? && !self.is_name(names::FROM) {
                return Err(self.unexpected());
            }
        }
        if self.eat("*")? {
            if !self.is_name(names::AS) {
                return Err(self.unexpected());
            }
            self.advance(false)?;
            names.push((None, self.ident()?));
        } else if self.eat("{")? {
            while !self.eat("}")? {
                let there = self.module_name()?;
                let mut here = there;
                if self.is_name(names::AS) {
                    self.advance(false)?;
                    here = self.ident()?;
                }
                names.push((Some(there), here));
                if !self.is("}") {
                    self.expect(",")?;
                }
            }
        }
        let from = self.from()?;
        for (_, n) in &names {
            self.declare_lex(*n, LexKind::Const);
        }
        self.imports.push(Import { from, names });
        Ok(Stmt::Empty)
    }

    fn export(&mut self) -> PResult<Stmt> {
        if self.eat("*")? {
            let mut outside = None;
            if self.is_name(names::AS) {
                self.advance(false)?;
                outside = Some(self.module_name()?);
            }
            let from = self.from()?;
            self.exports.push(Export::From(from, vec![(None, outside)]));
            return Ok(Stmt::Empty);
        }
        if self.eat("{")? {
            let mut names = Vec::new();
            while !self.eat("}")? {
                let here = self.module_name()?;
                let mut outside = here;
                if self.is_name(names::AS) {
                    self.advance(false)?;
                    outside = self.module_name()?;
                }
                names.push((here, outside));
                if !self.is("}") {
                    self.expect(",")?;
                }
            }
            if self.is_name(names::FROM) {
                let from = self.from()?;
                self.exports.push(Export::From(from, names.into_iter().map(|(a, b)| (Some(a), Some(b))).collect()));
            } else {
                self.semi()?;
                self.exports.push(Export::Local(names));
            }
            return Ok(Stmt::Empty);
        }
        if self.is("default") {
            self.advance(true)?;
            let is_async = self.is_name(names::ASYNC) && matches!(self.peek()?.tok, Tok::Kw("function"));
            // A named function or class is also bound to its name.
            if self.is("function") || is_async || self.is("class") {
                let start = self.t.pos;
                if is_async {
                    self.advance(false)?;
                }
                let class = self.is("class");
                self.advance(false)?;
                let named = self.at_ident();
                let (n, s) = if class {
                    let c = self.class(start)?;
                    (c.name, Stmt::Class(Box::new(c)))
                } else {
                    let f = self.function(start, is_async, named)?;
                    (f.name, Stmt::Func(Rc::new(f)))
                };
                let here = n.unwrap_or(names::STAR_DEFAULT);
                self.exports.push(Export::Local(vec![(here, names::DEFAULT)]));
                self.declare_lex(here, if class { LexKind::Class } else { LexKind::Func });
                return Ok(match (named, s) {
                    (true, s) => s,
                    (_, Stmt::Class(c)) => default_const(Expr::Class(c)),
                    (_, Stmt::Func(f)) => default_const(Expr::Func(f)),
                    (_, s) => s,
                });
            }
            let e = self.assign(false)?;
            self.semi()?;
            self.declare_lex(names::STAR_DEFAULT, LexKind::Const);
            self.exports.push(Export::Local(vec![(names::STAR_DEFAULT, names::DEFAULT)]));
            return Ok(default_const(e));
        }
        let s = self.stmt()?;
        let mut names = Vec::new();
        match &s {
            Stmt::Decl(_, list) => list.iter().for_each(|(p, _)| pat_names(p, &mut names)),
            Stmt::Func(f) => names.extend(f.name),
            Stmt::Class(c) => names.extend(c.name),
            _ => return Err(String::from("unexpected statement after export")),
        }
        self.exports.push(Export::Local(names.into_iter().map(|n| (n, n)).collect()));
        Ok(s)
    }

    fn stmt(&mut self) -> PResult<Stmt> {
        self.deep()?;
        self.operand()?;
        let start = self.t.pos;
        match self.t.tok {
            Tok::Punct("{") => return self.block(),
            Tok::Punct(";") => {
                self.advance(true)?;
                return Ok(Stmt::Empty);
            }
            Tok::Kw(k) => {
                if let Some(s) = self.keyword(k, start)? {
                    return Ok(s);
                }
            }
            Tok::Ident(..) => {
                if self.is_name(names::LET) {
                    let n = self.peek()?;
                    if matches!(n.tok, Tok::Ident(..) | Tok::Punct("[" | "{")) && !(n.nl && !self.cx.strict && !matches!(n.tok, Tok::Ident(..))) {
                        return self.decl_stmt(DeclKind::Let);
                    }
                }
                if self.is_name(names::ASYNC) {
                    let n = self.peek()?;
                    if n.tok == Tok::Kw("function") && !n.nl {
                        self.advance(false)?;
                        return self.func_stmt(start, true);
                    }
                }
            }
            _ => {}
        }
        let e = self.expr(false)?;
        if let Expr::Ident(n, _) = &e
            && self.is(":")
        {
            self.advance(true)?;
            return Ok(Stmt::Labeled(*n, Box::new(self.stmt()?)));
        }
        self.semi()?;
        Ok(Stmt::Expr(e))
    }

    fn func_stmt(&mut self, start: usize, is_async: bool) -> PResult<Stmt> {
        self.advance(false)?;
        let f = self.function(start, is_async, true)?;
        if let Some(n) = f.name {
            self.declare_lex(n, LexKind::Func);
        }
        Ok(Stmt::Func(Rc::new(f)))
    }

    fn paren(&mut self) -> PResult<Expr> {
        self.expect("(")?;
        let e = self.expr(false)?;
        self.expect(")")?;
        self.operand()?;
        Ok(e)
    }

    /// A statement that starts with a keyword; none if it is an expression.
    fn keyword(&mut self, k: &'static str, start: usize) -> PResult<Option<Stmt>> {
        Ok(Some(match k {
            "var" => self.decl_stmt(DeclKind::Var)?,
            "const" => self.decl_stmt(DeclKind::Const)?,
            "function" => self.func_stmt(start, false)?,
            "class" => {
                self.advance(false)?;
                if !self.at_ident() {
                    return Err(self.unexpected());
                }
                let c = self.class(start)?;
                if let Some(n) = c.name {
                    self.declare_lex(n, LexKind::Class);
                }
                Stmt::Class(Box::new(c))
            }
            "return" => {
                if !self.cx.in_func {
                    return Err(String::from("return outside a function"));
                }
                self.advance(true)?;
                let e = if self.is(";") || self.is("}") || self.t.tok == Tok::Eof || self.t.nl { None } else { Some(self.expr(false)?) };
                self.semi()?;
                Stmt::Return(e)
            }
            "if" => {
                self.advance(false)?;
                let c = self.paren()?;
                let a = Box::new(self.stmt()?);
                let b = if self.eat("else")? { Some(Box::new(self.stmt()?)) } else { None };
                Stmt::If(c, a, b)
            }
            "while" => {
                self.advance(false)?;
                let c = self.paren()?;
                Stmt::While(c, Box::new(self.stmt()?))
            }
            "do" => {
                self.advance(true)?;
                let body = Box::new(self.stmt()?);
                self.expect("while")?;
                let c = self.paren()?;
                self.eat(";")?;
                Stmt::DoWhile(body, c)
            }
            "for" => {
                self.advance(false)?;
                self.open_block();
                let s = self.for_stmt()?;
                Stmt::Block(vec![s], self.close_block()?)
            }
            "break" | "continue" => {
                self.advance(false)?;
                let label = if !self.t.nl && self.at_ident() { Some(self.ident()?) } else { None };
                self.semi()?;
                if k == "break" { Stmt::Break(label) } else { Stmt::Continue(label) }
            }
            "throw" => {
                self.advance(true)?;
                if self.t.nl {
                    return Err(String::from("line break after throw"));
                }
                let e = self.expr(false)?;
                self.semi()?;
                Stmt::Throw(e, start as u32)
            }
            "try" => {
                self.advance(false)?;
                let block = Box::new(self.block()?);
                let (mut param, mut handler, mut finalizer) = (None, None, None);
                if self.eat("catch")? {
                    self.open_block();
                    if self.eat("(")? {
                        let p = self.binding()?;
                        self.declare(DeclKind::Let, &p);
                        param = Some(p);
                        self.expect(")")?;
                    }
                    let b = self.block()?;
                    let lex = self.close_block()?;
                    handler = Some(Box::new(Stmt::Block(vec![b], lex)));
                }
                if self.eat("finally")? {
                    finalizer = Some(Box::new(self.block()?));
                }
                if handler.is_none() && finalizer.is_none() {
                    return Err(String::from("try without catch or finally"));
                }
                Stmt::Try { block, param, handler, finalizer }
            }
            "switch" => {
                self.advance(false)?;
                let d = self.paren()?;
                self.expect("{")?;
                self.open_block();
                let mut cases: Vec<Case> = Vec::new();
                while !self.eat("}")? {
                    let test = if self.is("case") {
                        self.advance(true)?;
                        Some(self.expr(false)?)
                    } else {
                        self.expect("default")?;
                        if cases.iter().any(|c| c.test.is_none()) {
                            return Err(String::from("two default clauses"));
                        }
                        None
                    };
                    self.expect(":")?;
                    let mut body = Vec::new();
                    while !self.is("case") && !self.is("default") && !self.is("}") {
                        body.push(self.stmt()?);
                    }
                    cases.push(Case { test, body });
                }
                Stmt::Switch(d, cases, self.close_block()?)
            }
            "with" => {
                if self.cx.strict {
                    return Err(String::from("strict mode code may not include a with statement"));
                }
                self.advance(false)?;
                let o = self.paren()?;
                Stmt::With(o, Box::new(self.stmt()?))
            }
            "debugger" => {
                self.advance(false)?;
                self.semi()?;
                Stmt::Empty
            }
            _ => return Ok(None),
        }))
    }

    fn decl_list(&mut self, kind: DeclKind, no_in: bool) -> PResult<Vec<(Pat, Option<Expr>)>> {
        let mut out = Vec::new();
        loop {
            let p = self.binding()?;
            self.declare(kind, &p);
            let init = if self.eat("=")? { Some(self.assign(no_in)?) } else { None };
            if init.is_none() && !no_in {
                self.need_init(kind, &p)?;
            }
            out.push((p, init));
            if !self.eat(",")? {
                return Ok(out);
            }
        }
    }
    fn need_init(&self, kind: DeclKind, p: &Pat) -> PResult<()> {
        if kind == DeclKind::Const {
            return Err(String::from("const without a value"));
        }
        if !matches!(p, Pat::Id(..)) {
            return Err(String::from("missing initializer in destructuring declaration"));
        }
        Ok(())
    }

    fn decl_stmt(&mut self, kind: DeclKind) -> PResult<Stmt> {
        self.advance(false)?;
        let d = self.decl_list(kind, false)?;
        self.semi()?;
        Ok(Stmt::Decl(kind, d))
    }

    /// `of` or `in` after the variable of a loop.
    fn each(&mut self, awaited: bool) -> PResult<Option<Each>> {
        let each = if self.is("in") && !awaited {
            Each::In
        } else if self.is_name(names::OF) {
            if awaited { Each::AwaitOf } else { Each::Of }
        } else {
            return Ok(None);
        };
        self.advance(true)?;
        Ok(Some(each))
    }

    fn for_stmt(&mut self) -> PResult<Stmt> {
        let awaited = self.cx.is_async && self.is_name(names::AWAIT);
        if awaited {
            self.advance(false)?;
        }
        self.expect("(")?;
        self.operand()?;
        let mut init = None;
        if !self.is(";") {
            let is_let = self.is_name(names::LET);
            let kind = match self.t.tok {
                Tok::Kw("var") => Some(DeclKind::Var),
                Tok::Kw("const") => Some(DeclKind::Const),
                _ if is_let => match self.peek()?.tok {
                    Tok::Ident(..) | Tok::Punct("[" | "{") => Some(DeclKind::Let),
                    _ => None,
                },
                _ => None,
            };
            if let Some(kind) = kind {
                self.advance(false)?;
                let pat = self.binding()?;
                self.declare(kind, &pat);
                if let Some(each) = self.each(awaited)? {
                    return self.for_each(Some(kind), pat, each);
                }
                let mut list = vec![(pat, if self.eat("=")? { Some(self.assign(true)?) } else { None })];
                if self.eat(",")? {
                    list.extend(self.decl_list(kind, true)?);
                }
                for (p, i) in &list {
                    if i.is_none() {
                        self.need_init(kind, p)?;
                    }
                }
                init = Some(ForInit::Decl(kind, list));
            } else {
                let e = self.expr(true)?;
                if let Some(each) = self.each(awaited)? {
                    let pat = to_pat(e)?;
                    return self.for_each(None, pat, each);
                }
                init = Some(ForInit::Expr(e));
            }
        }
        self.expect(";")?;
        let test = if self.is(";") { None } else { Some(self.expr(false)?) };
        self.expect(";")?;
        let update = if self.is(")") { None } else { Some(self.expr(false)?) };
        self.expect(")")?;
        let body = Box::new(self.stmt()?);
        Ok(Stmt::For { init, test, update, body })
    }
    fn for_each(&mut self, decl: Option<DeclKind>, pat: Pat, each: Each) -> PResult<Stmt> {
        let obj = if each == Each::In { self.expr(false)? } else { self.assign(false)? };
        self.expect(")")?;
        let body = Box::new(self.stmt()?);
        Ok(Stmt::ForEach { decl, pat, obj, body, each })
    }

    // ---- patterns -----------------------------------------------------------------

    fn default_value(&mut self) -> PResult<Option<Expr>> {
        Ok(if self.eat("=")? { Some(self.assign(false)?) } else { None })
    }

    fn binding(&mut self) -> PResult<Pat> {
        self.deep()?;
        if self.eat("[")? {
            let mut items = Vec::new();
            while !self.eat("]")? {
                if self.eat(",")? {
                    items.push(None);
                    continue;
                }
                if self.eat("...")? {
                    let rest = self.binding()?;
                    self.expect("]")?;
                    return Ok(Pat::Arr(items, Some(Box::new(rest))));
                }
                let p = self.binding()?;
                items.push(Some((p, self.default_value()?)));
                if !self.is("]") {
                    self.expect(",")?;
                }
            }
            return Ok(Pat::Arr(items, None));
        }
        if self.eat("{")? {
            let mut props = Vec::new();
            while !self.eat("}")? {
                if self.eat("...")? {
                    let at = self.t.pos as u32;
                    let rest = Pat::Id(self.ident()?, at);
                    self.expect("}")?;
                    return Ok(Pat::Obj(props, Some(Box::new(rest))));
                }
                let at = self.t.pos as u32;
                let short = self.at_ident();
                let key = self.prop_key()?;
                let p = if self.eat(":")? {
                    self.binding()?
                } else {
                    match key {
                        Key::Name(n) if short => Pat::Id(n, at),
                        _ => return Err(self.unexpected()),
                    }
                };
                props.push((key, p, self.default_value()?));
                if !self.is("}") {
                    self.expect(",")?;
                }
            }
            return Ok(Pat::Obj(props, None));
        }
        let at = self.t.pos as u32;
        Ok(Pat::Id(self.ident()?, at))
    }

    /// A key in an object literal, pattern or class.
    fn prop_key(&mut self) -> PResult<Key> {
        let k = match &self.t.tok {
            Tok::Str(s) => Key::Name(self.atoms.pin_str(s)),
            Tok::Num(n) => Key::Name(self.atoms.pin(&crate::value::num_to_string(*n))),
            Tok::BigInt(s) => {
                let b = crate::bigint::BigInt::from_text(s).ok_or("bad number")?;
                Key::Name(self.atoms.pin(&b.to_text(10)))
            }
            Tok::Punct("[") => {
                self.advance(true)?;
                let e = self.assign(false)?;
                self.expect("]")?;
                return Ok(Key::Computed(Box::new(e)));
            }
            _ => return self.prop_name(),
        };
        self.advance(false)?;
        Ok(k)
    }

    // ---- functions and classes ----------------------------------------------------

    /// Read parameters and body in a scope of their own.
    #[allow(clippy::too_many_arguments)]
    fn func_rest(&mut self, start: usize, name: Option<Name>, params: Option<Params>, arrow: bool, is_async: bool, gener: bool, method: bool) -> PResult<Func> {
        self.deep()?;
        let old = self.cx;
        self.cx = Ctx { in_func: true, is_async, gener, strict: old.strict };
        self.decls.push(Decls::default());
        self.open_block();
        let (params, rest) = match params {
            Some(p) => p,
            None => self.params()?,
        };
        if arrow {
            self.expect("=>")?;
            self.operand()?;
        }
        let body = if arrow && !self.is("{") {
            Body::Expr(Box::new(self.assign(false)?))
        } else {
            self.expect("{")?;
            self.directives()?;
            let mut out = Vec::new();
            while !self.is("}") {
                out.push(self.stmt()?);
            }
            Body::Block(out)
        };
        let strict = self.cx.strict;
        let (vars, lex) = self.close_scope()?;
        self.cx = old;
        if matches!(body, Body::Block(_)) {
            // What follows `}` is read in the outer context.
            self.advance(false)?;
        }
        Ok(Func {
            name,
            params,
            rest,
            body,
            arrow,
            is_async,
            gener,
            method,
            ctor: Ctor::No,
            strict,
            self_name: false,
            vars,
            lex,
            src: (start as u32, self.last as u32),
        })
    }

    fn params(&mut self) -> PResult<Params> {
        self.expect("(")?;
        let mut ps = Vec::new();
        while !self.eat(")")? {
            if self.eat("...")? {
                let rest = self.binding()?;
                self.expect(")")?;
                return Ok((ps, Some(rest)));
            }
            let p = self.binding()?;
            ps.push((p, self.default_value()?));
            if !self.is(")") {
                self.expect(",")?;
            }
        }
        Ok((ps, None))
    }

    /// After `function`: optional `*`, name, parameters and body.
    fn function(&mut self, start: usize, is_async: bool, need_name: bool) -> PResult<Func> {
        let gener = self.eat("*")?;
        let fname = if matches!(self.t.tok, Tok::Ident(..)) {
            Some(self.ident()?)
        } else if need_name {
            return Err(self.unexpected());
        } else {
            None
        };
        self.func_rest(start, fname, None, false, is_async, gener, false)
    }

    fn class(&mut self, start: usize) -> PResult<Class> {
        self.deep()?;
        let old = self.cx.strict;
        self.cx.strict = true;
        let name = if self.at_ident() { Some(self.ident()?) } else { None };
        let extends = if self.eat("extends")? { Some(self.lhs()?) } else { None };
        self.expect("{")?;
        let mut ctor = None;
        let mut members = Vec::new();
        while !self.is("}") {
            if self.eat(";")? {
                continue;
            }
            let at = self.t.pos;
            let mut is_static = false;
            if self.is_name(names::STATIC) && !matches!(self.peek()?.tok, Tok::Punct("(" | "=" | ";" | "}")) {
                self.advance(false)?;
                is_static = true;
                if self.is("{") {
                    let cx = self.cx;
                    self.cx = Ctx { in_func: false, is_async: false, gener: false, strict: true };
                    self.decls.push(Decls::default());
                    let Stmt::Block(b, lex) = self.block()? else { return Err(self.unexpected()) };
                    let vars = self.decls.pop().map(|d| d.vars).unwrap_or_default();
                    self.cx = cx;
                    members.push(ClassMember { key: Key::Name(names::EMPTY), is_static, kind: MemberKind::Block(b, lex, vars) });
                    continue;
                }
            }
            let (is_async, gener, kind) = self.modifiers()?;
            let key = self.prop_key()?;
            if self.is("(") {
                let n = if let Key::Name(n) | Key::Private(n) = &key { Some(*n) } else { None };
                let mut f = self.func_rest(at, n, None, false, is_async, gener, true)?;
                if kind == FnKind::Method && !is_static && matches!(key, Key::Name(names::CONSTRUCTOR)) {
                    f.ctor = if extends.is_some() { Ctor::Derived } else { Ctor::Base };
                    f.method = false;
                    if ctor.is_some() {
                        return Err(String::from("a class may only have one constructor"));
                    }
                    ctor = Some(Rc::new(f));
                    continue;
                }
                members.push(ClassMember { key, is_static, kind: MemberKind::Method(Rc::new(f), kind) });
            } else {
                if is_async || gener || kind != FnKind::Method {
                    return Err(self.unexpected());
                }
                let cx = self.cx;
                self.cx = Ctx { in_func: true, is_async: false, gener: false, strict: true };
                let init = self.default_value()?;
                self.cx = cx;
                self.semi()?;
                members.push(ClassMember { key, is_static, kind: MemberKind::Field(init) });
            }
        }
        self.cx.strict = old;
        self.advance(false)?;
        Ok(Class { name, extends, ctor, members, src: (start as u32, self.last as u32) })
    }

    /// `async`, `*`, `get` and `set` before a method's name.
    fn modifiers(&mut self) -> PResult<(bool, bool, FnKind)> {
        let (mut is_async, mut kind) = (false, FnKind::Method);
        let word = match &self.t.tok {
            Tok::Ident(s, false) => self.atoms.intern(s),
            _ => names::EMPTY,
        };
        if matches!(word, names::ASYNC | names::GET | names::SET) {
            let n = self.peek()?;
            if !matches!(n.tok, Tok::Punct("(" | "=" | ";" | "}" | "," | ":")) && !(word == names::ASYNC && n.nl) && n.tok != Tok::Eof {
                match word {
                    names::ASYNC => is_async = true,
                    names::GET => kind = FnKind::Get,
                    _ => kind = FnKind::Set,
                }
                self.advance(false)?;
            }
        }
        let gener = kind == FnKind::Method && self.eat("*")?;
        Ok((is_async, gener, kind))
    }

    // ---- expressions --------------------------------------------------------------

    fn expr(&mut self, no_in: bool) -> PResult<Expr> {
        let e = self.assign(no_in)?;
        if !self.is(",") {
            return Ok(e);
        }
        let mut v = vec![e];
        while self.eat(",")? {
            v.push(self.assign(no_in)?);
        }
        Ok(Expr::Seq(v))
    }

    fn arrow(&mut self, start: usize, params: Vec<Expr>, rest: Option<Pat>, is_async: bool) -> PResult<Expr> {
        let mut ps = Vec::new();
        for e in params {
            ps.push(match e {
                Expr::Assign(AssignOp::Plain, p, d) => (*p, Some(*d)),
                e => (to_pat(e)?, None),
            });
        }
        let mut names = Vec::new();
        ps.iter().for_each(|(p, _)| pat_names(p, &mut names));
        if ps.iter().any(|(p, _)| has_member(p)) {
            return Err(String::from("invalid arrow function parameter"));
        }
        names.sort_unstable();
        if names.windows(2).any(|w| w[0] == w[1]) {
            return Err(String::from("duplicate parameter name"));
        }
        Ok(Expr::Func(Rc::new(self.func_rest(start, None, Some((ps, rest)), true, is_async, false, true)?)))
    }

    fn assign(&mut self, no_in: bool) -> PResult<Expr> {
        self.deep()?;
        self.operand()?;
        let start = self.t.pos;
        if self.cx.gener && self.is_name(names::YIELD) {
            self.advance(true)?;
            if !self.t.nl && self.is("*") {
                self.advance(true)?;
                return Ok(Expr::Yield(Some(Box::new(self.assign(no_in)?)), true));
            }
            let none = self.t.nl || matches!(self.t.tok, Tok::Eof | Tok::Punct(")" | "]" | "}" | "," | ";" | ":") | Tok::Kw("in"));
            return Ok(Expr::Yield(if none { None } else { Some(Box::new(self.assign(no_in)?)) }, false));
        }
        if self.is_name(names::ASYNC) {
            let n = self.peek()?;
            if matches!(n.tok, Tok::Ident(..)) && !n.nl {
                self.advance(false)?;
                let at = self.t.pos as u32;
                let p = self.ident()?;
                return self.arrow(start, vec![Expr::Ident(p, at)], None, true);
            }
        }
        let lhs = self.cond(no_in)?;
        if self.is("=>") && !self.t.nl {
            return match lhs {
                Expr::Ident(..) => self.arrow(start, vec![lhs], None, false),
                Expr::Paren(e) => match *e {
                    Expr::Seq(v) => self.arrow(start, v, None, false),
                    e => self.arrow(start, vec![e], None, false),
                },
                // `async (a, b) =>` was read as a call.
                Expr::Call { callee, mut args, optional: false, .. } if matches!(*callee, Expr::Ident(names::ASYNC, _)) => {
                    let rest = match args.pop() {
                        Some(Expr::Spread(e)) => Some(to_pat(*e)?),
                        Some(e) => {
                            args.push(e);
                            None
                        }
                        None => None,
                    };
                    self.arrow(start, args, rest, true)
                }
                _ => Err(self.unexpected()),
            };
        }
        let Tok::Punct(op) = self.t.tok else { return Ok(lhs) };
        let aop = match op {
            "=" => AssignOp::Plain,
            "+=" => AssignOp::Bin(BinOp::Add),
            "-=" => AssignOp::Bin(BinOp::Sub),
            "*=" => AssignOp::Bin(BinOp::Mul),
            "/=" => AssignOp::Bin(BinOp::Div),
            "%=" => AssignOp::Bin(BinOp::Mod),
            "**=" => AssignOp::Bin(BinOp::Exp),
            "<<=" => AssignOp::Bin(BinOp::Shl),
            ">>=" => AssignOp::Bin(BinOp::Shr),
            ">>>=" => AssignOp::Bin(BinOp::Ushr),
            "&=" => AssignOp::Bin(BinOp::BitAnd),
            "|=" => AssignOp::Bin(BinOp::BitOr),
            "^=" => AssignOp::Bin(BinOp::BitXor),
            "&&=" => AssignOp::Log(LogOp::And),
            "||=" => AssignOp::Log(LogOp::Or),
            "??=" => AssignOp::Log(LogOp::Nullish),
            _ => return Ok(lhs),
        };
        let target = match aop {
            AssignOp::Plain => to_pat(lhs)?,
            _ => simple_target(lhs)?,
        };
        self.advance(true)?;
        Ok(Expr::Assign(aop, Box::new(target), Box::new(self.assign(no_in)?)))
    }

    fn cond(&mut self, no_in: bool) -> PResult<Expr> {
        let c = self.binary(0, no_in)?;
        if self.is("?") {
            self.advance(true)?;
            let a = self.assign(false)?;
            self.expect(":")?;
            let b = self.assign(no_in)?;
            return Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn binop(&self, no_in: bool) -> Option<(Result<BinOp, LogOp>, u8)> {
        let (Tok::Punct(p) | Tok::Kw(p)) = &self.t.tok else { return None };
        Some(match *p {
            "??" => (Err(LogOp::Nullish), 1),
            "||" => (Err(LogOp::Or), 2),
            "&&" => (Err(LogOp::And), 3),
            "|" => (Ok(BinOp::BitOr), 4),
            "^" => (Ok(BinOp::BitXor), 5),
            "&" => (Ok(BinOp::BitAnd), 6),
            "==" => (Ok(BinOp::Eq), 7),
            "!=" => (Ok(BinOp::Ne), 7),
            "===" => (Ok(BinOp::SEq), 7),
            "!==" => (Ok(BinOp::SNe), 7),
            "<" => (Ok(BinOp::Lt), 8),
            ">" => (Ok(BinOp::Gt), 8),
            "<=" => (Ok(BinOp::Le), 8),
            ">=" => (Ok(BinOp::Ge), 8),
            "instanceof" => (Ok(BinOp::InstanceOf), 8),
            "in" if !no_in => (Ok(BinOp::In), 8),
            "<<" => (Ok(BinOp::Shl), 9),
            ">>" => (Ok(BinOp::Shr), 9),
            ">>>" => (Ok(BinOp::Ushr), 9),
            "+" => (Ok(BinOp::Add), 10),
            "-" => (Ok(BinOp::Sub), 10),
            "*" => (Ok(BinOp::Mul), 11),
            "/" => (Ok(BinOp::Div), 11),
            "%" => (Ok(BinOp::Mod), 11),
            "**" => (Ok(BinOp::Exp), 12),
            _ => return None,
        })
    }

    fn binary(&mut self, min: u8, no_in: bool) -> PResult<Expr> {
        self.deep()?;
        self.operand()?;
        let mut lhs = if let Tok::Private(s) = self.t.tok.clone() {
            self.advance(false)?;
            let n = self.private(&s);
            self.expect("in")?;
            Expr::PrivateIn(n, Box::new(self.binary(9, no_in)?))
        } else {
            self.unary()?
        };
        // Operators binding less tightly than `min` belong to an outer level.
        while let Some((op, prec)) = self.binop(no_in).filter(|o| o.1 >= min) {
            let at = self.t.pos as u32;
            if prec == 12 && matches!(lhs, Expr::Unary(..) | Expr::Await(_)) {
                return Err(String::from("unary operator before ** needs parentheses"));
            }
            self.advance(true)?;
            // `**` groups to the right.
            let rhs = self.binary(if prec == 12 { 12 } else { prec + 1 }, no_in)?;
            lhs = match op {
                Ok(op) => Expr::Binary(op, Box::new(lhs), Box::new(rhs), at),
                Err(op) => {
                    let mixed = |e: &Expr| matches!(e, Expr::Logical(o, ..) if (*o == LogOp::Nullish) != (op == LogOp::Nullish));
                    if mixed(&lhs) || mixed(&rhs) {
                        return Err(String::from("mixing ?? with && or || needs parentheses"));
                    }
                    Expr::Logical(op, Box::new(lhs), Box::new(rhs))
                }
            };
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> PResult<Expr> {
        self.operand()?;
        let wait = self.cx.is_async && self.is_name(names::AWAIT);
        let op = match self.t.tok {
            Tok::Punct("!") => UnOp::Not,
            Tok::Punct("~") => UnOp::BitNot,
            Tok::Punct("+") => UnOp::Plus,
            Tok::Punct("-") => UnOp::Neg,
            Tok::Kw("typeof") => UnOp::Typeof,
            Tok::Kw("void") => UnOp::Void,
            Tok::Kw("delete") => UnOp::Delete,
            Tok::Punct(p @ ("++" | "--")) => {
                self.deep()?;
                self.advance(true)?;
                let t = self.unary()?;
                return update(p == "++", true, t);
            }
            _ if wait => {
                self.deep()?;
                self.advance(true)?;
                return Ok(Expr::Await(Box::new(self.unary()?)));
            }
            _ => {
                let e = self.lhs()?;
                if let Tok::Punct(p @ ("++" | "--")) = self.t.tok
                    && !self.t.nl
                {
                    self.advance(false)?;
                    return update(p == "++", false, e);
                }
                return Ok(e);
            }
        };
        self.deep()?;
        self.advance(true)?;
        let e = self.unary()?;
        Ok(Expr::Unary(op, Box::new(e)))
    }

    fn args(&mut self) -> PResult<Vec<Expr>> {
        self.expect("(")?;
        let mut out = Vec::new();
        while !self.eat(")")? {
            out.push(if self.eat("...")? { Expr::Spread(Box::new(self.assign(false)?)) } else { self.assign(false)? });
            if !self.is(")") {
                self.expect(",")?;
            }
        }
        Ok(out)
    }

    /// A template from its first piece to its end.
    #[allow(clippy::type_complexity)]
    fn template(&mut self) -> PResult<(Vec<(Option<JsStr>, JsStr)>, Vec<Expr>)> {
        let (mut parts, mut exprs) = (Vec::new(), Vec::new());
        while let Tok::Template(c, r, last) = self.t.tok.clone() {
            parts.push((c, r));
            if last {
                self.advance(false)?;
                return Ok((parts, exprs));
            }
            self.advance(true)?;
            exprs.push(self.expr(false)?);
            if !self.is("}") {
                return Err(self.unexpected());
            }
            // The text goes on right after the brace.
            self.lx.i = self.t.end;
            self.t.tok = self.lx.template()?;
            self.t.end = self.lx.i;
        }
        Err(self.unexpected())
    }

    fn new_expr(&mut self) -> PResult<Expr> {
        self.deep()?;
        self.advance(false)?;
        if self.eat(".")? {
            if !self.is_name(names::TARGET) {
                return Err(self.unexpected());
            }
            self.advance(false)?;
            return Ok(Expr::NewTarget);
        }
        let start = self.t.pos as u32;
        let first = if self.is("new") { self.new_expr()? } else { self.primary()? };
        let callee = self.members(first, start, false)?;
        let at = (start, self.last as u32);
        let args = if self.is("(") { self.args()? } else { Vec::new() };
        Ok(Expr::New(Box::new(callee), args, at))
    }

    fn lhs(&mut self) -> PResult<Expr> {
        let start = self.t.pos as u32;
        let e = if self.is("new") { self.new_expr()? } else { self.primary()? };
        self.members(e, start, true)
    }

    /// Member accesses, templates and (if `calls`) calls after an operand.
    fn members(&mut self, mut e: Expr, start: u32, calls: bool) -> PResult<Expr> {
        let mut chained = false;
        let mut n = 0;
        loop {
            // Each link nests the tree one deeper.
            n += 1;
            if n > 4000 {
                return Err(overflow());
            }
            let at = self.t.pos as u32;
            let optional = calls && self.eat("?.")?;
            chained |= optional;
            if self.is("(") && calls {
                let r = (start, self.last as u32);
                let args = self.args()?;
                e = Expr::Call { callee: Box::new(e), args, optional, at: r };
            } else if self.eat("[")? {
                let k = self.expr(false)?;
                self.expect("]")?;
                e = Expr::Member { obj: Box::new(e), prop: Key::Computed(Box::new(k)), optional, at };
            } else if optional || self.eat(".")? {
                let prop = self.prop_name()?;
                e = Expr::Member { obj: Box::new(e), prop, optional, at };
            } else if matches!(self.t.tok, Tok::Template(..)) {
                if chained {
                    return Err(String::from("template after an optional chain"));
                }
                let (parts, exprs) = self.template()?;
                e = Expr::Tagged(Box::new(e), parts, exprs);
            } else {
                return Ok(if chained { Expr::Chain(Box::new(e)) } else { e });
            }
        }
    }

    fn primary(&mut self) -> PResult<Expr> {
        self.operand()?;
        let start = self.t.pos;
        match self.t.tok {
            Tok::Ident(..) => {
                if self.is_name(names::ASYNC) {
                    let n = self.peek()?;
                    if n.tok == Tok::Kw("function") && !n.nl {
                        self.advance(false)?;
                        self.advance(false)?;
                        let mut f = self.function(start, true, false)?;
                        f.self_name = f.name.is_some();
                        return Ok(Expr::Func(Rc::new(f)));
                    }
                }
                return Ok(Expr::Ident(self.ident()?, start as u32));
            }
            Tok::Template(..) => {
                let (parts, exprs) = self.template()?;
                let parts: Option<Vec<JsStr>> = parts.into_iter().map(|p| p.0).collect();
                return Ok(Expr::Template(parts.ok_or("bad escape in template")?, exprs));
            }
            Tok::Punct("(") => return self.group(),
            Tok::Punct("[") => {
                self.advance(true)?;
                let mut items = Vec::new();
                while !self.eat("]")? {
                    if self.eat(",")? {
                        items.push(None);
                        continue;
                    }
                    items.push(Some(if self.eat("...")? { Expr::Spread(Box::new(self.assign(false)?)) } else { self.assign(false)? }));
                    if !self.is("]") {
                        self.expect(",")?;
                    }
                }
                return Ok(Expr::Array(items));
            }
            Tok::Punct("{") => return self.object(),
            _ => {}
        }
        if !matches!(
            self.t.tok,
            Tok::Num(_)
                | Tok::BigInt(_)
                | Tok::Str(_)
                | Tok::Regex(..)
                | Tok::Intrinsic(_)
                | Tok::Kw("this" | "null" | "true" | "false" | "function" | "class" | "super" | "import")
        ) {
            return Err(self.unexpected());
        }
        Ok(match self.advance(false)?.tok {
            Tok::Num(n) => Expr::Num(n),
            Tok::BigInt(s) => Expr::BigInt(s),
            Tok::Str(s) => Expr::Str(s),
            Tok::Regex(p, f) => {
                crate::regex::Regex::new(&p, &f).map_err(|e| format!("invalid regular expression /{p}/: {e}"))?;
                Expr::Regex(p, f)
            }
            Tok::Intrinsic(s) => Expr::Intrinsic(s, self.args()?),
            Tok::Kw("this") => Expr::This,
            Tok::Kw("null") => Expr::Null,
            Tok::Kw("true") => Expr::Bool(true),
            Tok::Kw("false") => Expr::Bool(false),
            Tok::Kw("function") => {
                let mut f = self.function(start, false, false)?;
                f.self_name = f.name.is_some();
                Expr::Func(Rc::new(f))
            }
            Tok::Kw("class") => Expr::Class(Box::new(self.class(start)?)),
            Tok::Kw("super") if self.is("(") || self.is(".") || self.is("[") => Expr::Super,
            Tok::Kw("import") => {
                if self.eat(".")? {
                    if !self.is_name(names::META) || !self.module {
                        return Err(String::from("import.meta outside a module"));
                    }
                    self.advance(false)?;
                    Expr::ImportMeta
                } else {
                    let mut a = self.args()?;
                    if a.is_empty() {
                        return Err(self.unexpected());
                    }
                    Expr::ImportCall(Box::new(a.swap_remove(0)))
                }
            }
            _ => return Err(self.unexpected()),
        })
    }

    /// `( ... )`: a grouped expression, or the parameters of an arrow function.
    fn group(&mut self) -> PResult<Expr> {
        let start = self.t.pos;
        self.advance(true)?;
        let mut items = Vec::new();
        let mut only_params = self.is(")");
        let mut rest = None;
        while !self.is(")") {
            if self.eat("...")? {
                rest = Some(self.binding()?);
                only_params = true;
                break;
            }
            items.push(self.assign(false)?);
            if !self.is(")") {
                self.expect(",")?;
                only_params = self.is(")");
            }
        }
        self.expect(")")?;
        if only_params {
            if !self.is("=>") || self.t.nl {
                return Err(self.unexpected());
            }
            return self.arrow(start, items, rest, false);
        }
        let e = if items.len() == 1 { items.pop() } else { None };
        Ok(Expr::Paren(Box::new(e.unwrap_or(Expr::Seq(items)))))
    }

    fn object(&mut self) -> PResult<Expr> {
        self.advance(false)?;
        let mut props = Vec::new();
        while !self.eat("}")? {
            let start = self.t.pos;
            if self.eat("...")? {
                props.push(Prop::Spread(self.assign(false)?));
            } else {
                let (is_async, gener, kind) = self.modifiers()?;
                let short = self.at_ident();
                let key = self.prop_key()?;
                if self.is("(") {
                    let n = if let Key::Name(n) = &key { Some(*n) } else { None };
                    let f = self.func_rest(start, n, None, false, is_async, gener, true)?;
                    props.push(Prop::Method(key, Rc::new(f), kind));
                } else if kind != FnKind::Method || is_async || gener {
                    return Err(self.unexpected());
                } else if self.eat(":")? {
                    props.push(Prop::KeyValue(key, self.assign(false)?));
                } else if short && let Key::Name(n) = key {
                    if self.eat("=")? {
                        props.push(Prop::Cover(n, start as u32, self.assign(false)?));
                    } else {
                        props.push(Prop::KeyValue(key, Expr::Ident(n, start as u32)));
                    }
                } else {
                    return Err(self.unexpected());
                }
            }
            if !self.is("}") {
                self.expect(",")?;
            }
        }
        Ok(Expr::Object(props))
    }
}

fn default_const(e: Expr) -> Stmt {
    Stmt::Decl(DeclKind::Const, vec![(Pat::Id(names::STAR_DEFAULT, 0), Some(e))])
}

fn has_member(p: &Pat) -> bool {
    match p {
        Pat::Id(..) => false,
        Pat::Expr(_) => true,
        Pat::Obj(v, r) => v.iter().any(|x| has_member(&x.1)) || r.as_ref().is_some_and(|r| has_member(r)),
        Pat::Arr(v, r) => v.iter().flatten().any(|x| has_member(&x.0)) || r.as_ref().is_some_and(|r| has_member(r)),
    }
}

fn simple_target(e: Expr) -> PResult<Pat> {
    match e {
        Expr::Ident(n, at) => Ok(Pat::Id(n, at)),
        e @ Expr::Member { .. } => Ok(Pat::Expr(Box::new(e))),
        Expr::Paren(e) => simple_target(*e),
        _ => Err(String::from("invalid assignment target")),
    }
}

fn update(inc: bool, prefix: bool, e: Expr) -> PResult<Expr> {
    let target = match simple_target(e).map_err(|_| "invalid increment target")? {
        Pat::Expr(e) => e,
        Pat::Id(n, at) => Box::new(Expr::Ident(n, at)),
        _ => return Err(String::from("invalid increment target")),
    };
    Ok(Expr::Update { inc, prefix, target })
}

/// An expression on the left of `=` (or in `for ... of`) as a pattern.
fn to_pat(e: Expr) -> PResult<Pat> {
    let with_default = |e: Expr| -> PResult<(Pat, Option<Expr>)> {
        Ok(match e {
            Expr::Assign(AssignOp::Plain, p, d) => (*p, Some(*d)),
            e => (to_pat(e)?, None),
        })
    };
    Ok(match e {
        Expr::Array(items) => {
            let mut out = Vec::new();
            let mut rest = None;
            let n = items.len();
            for (i, it) in items.into_iter().enumerate() {
                match it {
                    None => out.push(None),
                    Some(Expr::Spread(inner)) if i + 1 == n => rest = Some(Box::new(to_pat(*inner)?)),
                    Some(e) => out.push(Some(with_default(e)?)),
                }
            }
            Pat::Arr(out, rest)
        }
        Expr::Object(props) => {
            let mut out = Vec::new();
            let mut rest = None;
            for p in props {
                match p {
                    Prop::Spread(e) if rest.is_none() => rest = Some(Box::new(to_pat(e)?)),
                    Prop::Cover(n, at, d) => out.push((Key::Name(n), Pat::Id(n, at), Some(d))),
                    Prop::KeyValue(k, v) if rest.is_none() => {
                        let (p, d) = with_default(v)?;
                        out.push((k, p, d));
                    }
                    _ => return Err(String::from("invalid destructuring target")),
                }
            }
            Pat::Obj(out, rest)
        }
        e => simple_target(e)?,
    })
}

fn describe(t: &Tok) -> Option<String> {
    Some(match t {
        Tok::Num(n) => format!("number {n}"),
        Tok::BigInt(s) => format!("number {s}"),
        Tok::Str(_) => String::from("string"),
        Tok::Template(..) => String::from("template"),
        Tok::Ident(s, _) => format!("'{s}'"),
        Tok::Private(s) => format!("'#{s}'"),
        Tok::Intrinsic(s) => format!("'%{s}'"),
        Tok::Kw(k) | Tok::Punct(k) => format!("'{k}'"),
        Tok::Regex(..) => String::from("regular expression"),
        Tok::Eof => return None,
    })
}
