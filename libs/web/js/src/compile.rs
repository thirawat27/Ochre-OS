//! From the syntax tree to instructions: names are resolved to slots, shared
//! cells or globals, and `finally` and iterator closing are laid out.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::ast::*;
use crate::code::*;
use crate::heap::{Atoms, PropKey};
use crate::names;
use crate::parser::stack_mark;
use crate::value::{Value, array_index};

type R<T = ()> = Result<T, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VarKind {
    Var,
    Let,
    Const,
    /// The name of a function expression inside it.
    SelfName,
    /// `this` of a derived constructor: unset until `super()` returns.
    This,
}

struct Var {
    kind: VarKind,
    /// Its declaration was compiled, so later code of this function finds it set.
    set: bool,
    captured: bool,
    /// Some access tests for the unset state.
    checked: bool,
}

#[derive(Default)]
struct Scope {
    names: BTreeMap<Name, u32>,
    /// The hidden variable holding the object of a `with`.
    with: Option<Name>,
}

/// What leaving a construct early has to do.
enum Ctrl {
    Target {
        labels: Vec<Name>,
        is_loop: bool,
        plain: bool,
        breaks: Vec<usize>,
        continues: Vec<usize>,
    },
    /// An active exception handler.
    Try,
    /// The two values a loop keeps on the operand stack.
    Values,
    /// An iterator (and its handler) of a `for ... of`; true: async.
    Iter(bool),
    Finally {
        kind: u32,
        value: u32,
        exits: Vec<Exit>,
        jumps: Vec<usize>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Exit {
    Break(usize),
    Continue(usize),
    Return,
}

#[derive(Clone, Copy)]
enum Ref {
    Local(u32),
    Up(u32, bool),
    Global,
}

#[derive(Default)]
struct Fun {
    p: Proto,
    vars: Vec<Var>,
    scopes: Vec<Scope>,
    up_names: BTreeMap<Name, (u32, VarKind)>,
    ctrl: Vec<Ctrl>,
    /// Hidden variables and the instruction that fills each at the start.
    hidden: Vec<(Op, u32)>,
    /// Labels right before the statement being compiled.
    labels: Vec<Name>,
    /// Scripts keep the value of the last expression statement here.
    ret: Option<u32>,
    chain: Vec<Vec<usize>>,
    derived: bool,
}

pub struct Compiler<'a> {
    atoms: &'a mut Atoms,
    source: Rc<Source>,
    funs: Vec<Fun>,
    base: usize,
    limit: usize,
    withs: u32,
    module: bool,
}

pub struct Unit {
    pub proto: Rc<Proto>,
}

/// The names a module gets as shared cells: imports, and what it exports.
pub fn compile(prog: &Program, source: Rc<Source>, cells: Option<&[(Name, VarKind)]>, atoms: &mut Atoms, limit: usize) -> R<Unit> {
    let mut c = Compiler { atoms, source, funs: Vec::new(), base: stack_mark(), limit, withs: 0, module: cells.is_some() };
    let mut f = Fun::default();
    if let Some(cells) = cells {
        for (i, (n, k)) in cells.iter().enumerate() {
            f.up_names.insert(*n, (i as u32, *k));
        }
    }
    c.funs.push(f);
    c.func_body(&prog.func, None)?;
    let f = c.funs.pop().ok_or("compiler")?;
    Ok(Unit { proto: Rc::new(c.finish(f)?) })
}

fn is_anon(e: &Expr) -> bool {
    match e {
        Expr::Func(f) => f.name.is_none(),
        Expr::Class(c) => c.name.is_none(),
        _ => false,
    }
}

impl Compiler<'_> {
    fn f(&mut self) -> &mut Fun {
        // There is always at least the function being compiled.
        let n = self.funs.len() - 1;
        &mut self.funs[n]
    }
    fn emit(&mut self, op: Op) -> usize {
        let c = &mut self.f().p.code;
        c.push(op);
        c.len() - 1
    }
    fn here(&mut self) -> u32 {
        self.f().p.code.len() as u32
    }
    /// Make the jump at `at` go here.
    fn patch(&mut self, at: usize) {
        let t = self.here();
        let c = &mut self.f().p.code[at];
        *c = retarget(*c, |_| t);
    }
    fn mark(&mut self, start: u32, end: u32) {
        let pc = self.here();
        self.f().p.pos.push((pc, start, end));
    }
    fn constant(&mut self, v: Value) {
        let p = &mut self.f().p;
        p.consts.push(v);
        let i = p.consts.len() as u32 - 1;
        self.emit(Op::Const(i));
    }
    fn deep(&self) -> R {
        if self.base.abs_diff(stack_mark()) > self.limit { Err(String::from("program nested too deeply")) } else { Ok(()) }
    }
    fn key(&mut self, n: Name) -> u32 {
        array_index(&self.atoms.list[n as usize].text).and_then(PropKey::index).unwrap_or(PropKey::atom(n)).raw()
    }
    fn text(&self, n: Name) -> Value {
        Value::Str(self.atoms.list[n as usize].text.clone())
    }

    // ---- variables ----------------------------------------------------------------

    fn var(&mut self, kind: VarKind) -> u32 {
        let f = self.f();
        f.vars.push(Var { kind, set: matches!(kind, VarKind::Var | VarKind::SelfName), captured: false, checked: false });
        f.vars.len() as u32 - 1
    }
    fn declare(&mut self, n: Name, kind: VarKind) -> u32 {
        let v = self.var(kind);
        if let Some(s) = self.f().scopes.last_mut() {
            s.names.insert(n, v);
        }
        v
    }

    fn lookup(&mut self, fi: usize, n: Name, withs: &mut Vec<Name>) -> Option<(Ref, VarKind)> {
        let f = &self.funs[fi];
        for s in f.scopes.iter().rev() {
            if let Some(&v) = s.names.get(&n) {
                return Some((Ref::Local(v), f.vars[v as usize].kind));
            }
            withs.extend(s.with);
        }
        if let Some(&(i, k)) = f.up_names.get(&n) {
            // The function's own name and hidden variables are always set.
            return Some((Ref::Up(i, k != VarKind::Var && k != VarKind::SelfName), k));
        }
        let hidden = match n {
            names::H_THIS => Some(Op::This),
            names::H_FN => Some(Op::Callee),
            names::H_HOME => Some(Op::Home),
            names::H_TARGET => Some(Op::NewTarget),
            names::ARGUMENTS if fi > 0 => Some(Op::Arguments),
            _ => None,
        };
        if let Some(op) = hidden
            && !f.p.arrow
        {
            let f = &mut self.funs[fi];
            f.vars.push(Var { kind: VarKind::Var, set: true, captured: false, checked: false });
            let v = f.vars.len() as u32 - 1;
            f.hidden.push((op, v));
            f.p.keep_args |= op == Op::Arguments;
            f.scopes[0].names.insert(n, v);
            return Some((Ref::Local(v), VarKind::Var));
        }
        if fi == 0 {
            return None;
        }
        let (r, k) = self.lookup(fi - 1, n, withs)?;
        let up = match r {
            Ref::Local(v) => {
                self.funs[fi - 1].vars[v as usize].captured = true;
                Up::Local(v)
            }
            Ref::Up(i, _) => Up::Outer(i),
            Ref::Global => return None,
        };
        let f = &mut self.funs[fi];
        f.p.ups.push(up);
        let i = f.p.ups.len() as u32 - 1;
        // A shadowing `with` must be asked again each time.
        f.up_names.insert(n, (i, k));
        Some((Ref::Up(i, k != VarKind::Var && k != VarKind::SelfName), k))
    }
    fn resolve(&mut self, n: Name) -> (Ref, VarKind, Vec<Name>) {
        let mut withs = Vec::new();
        let (r, k) = self.lookup(self.funs.len() - 1, n, &mut withs).unwrap_or((Ref::Global, VarKind::Var));
        if self.withs > 0 && withs.is_empty() && !self.atoms.list[n as usize].text.starts_with('%') {
            // Variables found through the list of an outer function's names.
            withs = self.withs_outside(n);
        }
        (r, k, withs)
    }
    /// The `with` objects between here and the declaration of `n`.
    fn withs_outside(&self, n: Name) -> Vec<Name> {
        let mut out = Vec::new();
        for f in self.funs.iter().rev() {
            for s in f.scopes.iter().rev() {
                if s.names.contains_key(&n) {
                    return out;
                }
                out.extend(s.with);
            }
        }
        out
    }

    fn get_ref(&mut self, n: Name, r: Ref, at: u32) {
        let op = match r {
            Ref::Local(v) => {
                let x = &mut self.f().vars[v as usize];
                if x.set {
                    Op::GetLoc(v)
                } else {
                    x.checked = true;
                    Op::GetLocChk(v)
                }
            }
            Ref::Up(i, true) => Op::GetUpChk(i),
            Ref::Up(i, false) => Op::GetUp(i),
            Ref::Global if n == names::UNDEFINED => Op::Undef,
            Ref::Global => Op::GetGlobal(n),
        };
        if !matches!(op, Op::GetLoc(_) | Op::GetUp(_)) {
            let end = at + self.atoms.list[n as usize].text.len() as u32;
            self.mark(at, end);
        }
        self.emit(op);
    }
    fn get(&mut self, n: Name, at: u32) {
        let (r, _, withs) = self.resolve(n);
        let mut done = Vec::new();
        for w in withs {
            self.get(w, at);
            let k = self.key(n);
            self.emit(Op::WithGet(k));
            done.push(self.emit(Op::IfTrue(0)));
        }
        self.get_ref(n, r, at);
        for j in done {
            self.patch(j);
        }
    }
    /// The value on the stack goes into a variable being declared.
    fn init(&mut self, n: Name) {
        let (r, ..) = self.resolve(n);
        match r {
            Ref::Local(v) => {
                self.emit(Op::SetLoc(v));
                self.f().vars[v as usize].set = true;
            }
            Ref::Up(i, _) => {
                self.emit(Op::SetUp(i));
            }
            Ref::Global => {
                self.emit(Op::InitGlobal(n));
            }
        }
    }
    /// The value on the stack is assigned to a variable (and dropped).
    fn set(&mut self, n: Name, at: u32) {
        let (r, k, withs) = self.resolve(n);
        let mut done = Vec::new();
        for w in withs {
            self.get(w, at);
            let key = self.key(n);
            self.emit(Op::WithHas(key));
            let no = self.emit(Op::IfFalse(0));
            self.emit(Op::Swap);
            self.emit(Op::PutProp(key));
            done.push(self.emit(Op::Jump(0)));
            self.patch(no);
            self.emit(Op::Pop);
        }
        let strict = self.f().p.strict;
        match (r, k) {
            (Ref::Local(_) | Ref::Up(..), VarKind::Const) => {
                self.emit(Op::ThrowConst(n));
            }
            (Ref::Local(_) | Ref::Up(..), VarKind::SelfName) => {
                self.emit(if strict { Op::ThrowConst(n) } else { Op::Pop });
            }
            (Ref::Local(v), _) => {
                let x = &mut self.f().vars[v as usize];
                x.checked |= !x.set;
                let op = if x.set { Op::SetLoc(v) } else { Op::SetLocChk(v) };
                self.emit(op);
            }
            (Ref::Up(i, chk), _) => {
                self.emit(if chk { Op::SetUpChk(i) } else { Op::SetUp(i) });
            }
            (Ref::Global, _) => {
                self.mark(at, at);
                self.emit(Op::SetGlobal(n, strict));
            }
        }
        for j in done {
            self.patch(j);
        }
    }

    /// `this`, wherever it comes from.
    fn this(&mut self) {
        let f = self.f();
        if f.p.arrow || f.derived {
            self.get(names::H_THIS, 0);
        } else {
            self.emit(Op::This);
        }
    }
    fn hidden(&mut self, n: Name, op: Op) {
        if self.f().p.arrow {
            self.get(n, 0);
        } else {
            self.emit(op);
        }
    }

    // ---- scopes and functions -----------------------------------------------------

    fn open(&mut self, lex: &[Lex]) {
        self.f().scopes.push(Scope::default());
        for (n, k) in lex {
            let v = self.declare(*n, lex_kind(*k));
            self.emit(Op::InitLex(v));
        }
    }
    fn close(&mut self) {
        self.f().scopes.pop();
    }
    /// Functions are ready before the first statement of their block runs.
    fn hoist(&mut self, body: &[Stmt]) -> R {
        for s in body {
            if let Stmt::Func(f) = s
                && let Some(n) = f.name
            {
                self.func(f, None)?;
                self.init(n);
            }
        }
        Ok(())
    }

    fn func(&mut self, f: &Rc<Func>, name: Option<Name>) -> R {
        self.deep()?;
        let mut n = Fun::default();
        n.p.name = f.name.or(name);
        self.funs.push(n);
        self.func_body(f, None)?;
        let n = self.funs.pop().ok_or("compiler")?;
        let p = self.finish(n)?;
        self.closure(p);
        Ok(())
    }
    fn closure(&mut self, p: Proto) {
        let ps = &mut self.f().p.protos;
        ps.push(Rc::new(p));
        let i = ps.len() as u32 - 1;
        self.emit(Op::Closure(i));
    }
    /// A function made of what `body` emits.
    fn synth(&mut self, name: Name, body: &mut dyn FnMut(&mut Self) -> R) -> R {
        let mut n = Fun::default();
        n.p.name = Some(name);
        n.p.strict = true;
        n.p.method = true;
        n.scopes.push(Scope::default());
        self.funs.push(n);
        body(self)?;
        self.emit(Op::ReturnUndef);
        let n = self.funs.pop().ok_or("compiler")?;
        let p = self.finish(n)?;
        self.closure(p);
        Ok(())
    }

    fn func_body(&mut self, f: &Func, class: Option<&Class>) -> R {
        let top = self.funs.len() == 1;
        let module = self.module;
        let p = &mut self.f().p;
        p.strict = f.strict;
        p.arrow = f.arrow;
        p.is_async = f.is_async;
        p.gener = f.gener;
        p.method = f.method;
        p.class = class.is_some();
        p.ctor = Some(f.ctor);
        p.src = class.map_or(f.src, |c| c.src);
        p.params = f.params.len() as u32;
        p.length = f.params.iter().take_while(|(_, d)| d.is_none()).count() as u32;
        self.f().derived = f.ctor == Ctor::Derived;
        self.f().scopes.push(Scope::default());
        // Parameters are the first slots.
        for (p, _) in &f.params {
            match p {
                Pat::Id(n, _) => self.declare(*n, VarKind::Var),
                _ => self.var(VarKind::Var),
            };
        }
        if f.self_name
            && let Some(n) = f.name
            && !self.f().scopes[0].names.contains_key(&n)
        {
            let v = self.declare(n, VarKind::SelfName);
            self.emit(Op::Callee);
            self.emit(Op::SetLoc(v));
        }
        if f.ctor == Ctor::Derived {
            let v = self.declare(names::H_THIS, VarKind::This);
            self.emit(Op::InitLex(v));
        }
        let mut names = Vec::new();
        f.params.iter().for_each(|(p, _)| {
            if !matches!(p, Pat::Id(..)) {
                pat_names(p, &mut names)
            }
        });
        if let Some(r) = &f.rest {
            pat_names(r, &mut names);
        }
        for n in names {
            self.declare(n, VarKind::Var);
        }
        for (i, (p, d)) in f.params.iter().enumerate() {
            let i = i as u32;
            if let Some(d) = d {
                self.emit(Op::GetLoc(i));
                let j = self.emit(Op::IfDefinedKeep(0));
                self.named(d, p)?;
                self.patch(j);
                self.emit(Op::SetLoc(i));
            }
            if !matches!(p, Pat::Id(..)) {
                self.emit(Op::GetLoc(i));
                self.bind(p, true)?;
            }
        }
        if let Some(r) = &f.rest {
            self.f().p.keep_args = true;
            self.emit(Op::Rest(f.params.len() as u32));
            self.bind(r, true)?;
        }
        if f.gener {
            self.emit(Op::InitialYield);
        }
        if f.ctor == Ctor::Base {
            self.emit(Op::This);
            self.emit(Op::Callee);
            self.emit(Op::InitFields);
        }
        let script = top && !module;
        for n in &f.vars {
            if script {
                self.emit(Op::DeclVar(*n));
            } else if !self.known(*n) {
                self.declare(*n, VarKind::Var);
            }
        }
        for (n, k) in &f.lex {
            if script {
                self.emit(Op::DeclLex(*n, *k == LexKind::Const));
            } else if !(top && self.f().up_names.contains_key(n)) {
                let v = self.declare(*n, lex_kind(*k));
                self.emit(Op::InitLex(v));
            }
        }
        match &f.body {
            Body::Expr(e) => {
                self.expr(e)?;
                self.emit(Op::Return);
            }
            Body::Block(b) => {
                if script {
                    let v = self.var(VarKind::Var);
                    self.f().ret = Some(v);
                    for s in b {
                        if let Stmt::Func(f) = s
                            && let Some(n) = f.name
                        {
                            self.func(f, None)?;
                            self.emit(Op::DeclFn(n));
                        }
                    }
                } else {
                    self.hoist(b)?;
                }
                if top && module {
                    // The functions are there; the rest waits until it is this module's turn.
                    self.f().p.keep_args = true;
                    self.emit(Op::Rest(0));
                    self.constant(Value::Num(0.0));
                    self.emit(Op::GetElem);
                    self.emit(Op::Await);
                    self.emit(Op::Pop);
                }
                self.stmts(b)?;
                match self.f().ret {
                    Some(v) => {
                        self.emit(Op::GetLoc(v));
                        self.emit(Op::Return);
                    }
                    None if f.ctor == Ctor::Derived => {
                        self.emit(Op::Undef);
                        self.this();
                        self.emit(Op::ReturnDerived);
                    }
                    None => {
                        self.emit(Op::ReturnUndef);
                    }
                }
            }
        }
        Ok(())
    }
    fn known(&mut self, n: Name) -> bool {
        let top = self.funs.len() == 1;
        let f = self.f();
        // A `var` with the name of the function itself takes its place.
        if let Some(&v) = f.scopes[0].names.get(&n) {
            return f.vars[v as usize].kind != VarKind::SelfName;
        }
        top && f.up_names.contains_key(&n)
    }

    /// Turn what was emitted into final code: shared variables become cells,
    /// gaps are closed, frequent pairs are joined.
    fn finish(&mut self, f: Fun) -> R<Proto> {
        let mut p = f.p;
        if p.code.len() > 4_000_000 || f.vars.len() > 60_000 {
            return Err(String::from("function too large"));
        }
        let mut pre = Vec::new();
        let hidden: Vec<u32> = f.hidden.iter().map(|h| h.1).collect();
        for (i, v) in f.vars.iter().enumerate() {
            if v.captured && (matches!(v.kind, VarKind::Var | VarKind::SelfName)) && !hidden.contains(&(i as u32)) {
                pre.push(Op::BoxLoc(i as u32));
            }
        }
        for (op, v) in &f.hidden {
            pre.push(*op);
            pre.push(Op::SetLoc(*v));
            if f.vars[*v as usize].captured {
                pre.push(Op::BoxLoc(*v));
            }
        }
        for op in &mut p.code {
            let var = |v: u32| &f.vars[v as usize];
            *op = match *op {
                Op::GetLoc(v) if var(v).captured => Op::GetCell(v),
                Op::GetLocChk(v) if var(v).captured => Op::GetCellChk(v),
                Op::SetLoc(v) if var(v).captured => Op::SetCell(v),
                Op::SetLocChk(v) if var(v).captured => Op::SetCellChk(v),
                Op::InitLex(v) if var(v).captured => Op::NewCell(v),
                Op::InitLex(v) if var(v).checked || var(v).kind == VarKind::This => Op::SetEmpty(v),
                Op::Fresh(v) if var(v).captured => Op::FreshCell(v),
                Op::InitLex(_) | Op::Fresh(_) => Op::Nop,
                op => op,
            };
        }
        let mut target = vec![false; p.code.len() + 1];
        for op in &p.code {
            retarget(*op, |t| {
                target[t as usize] = true;
                t
            });
        }
        // Join pairs unless something jumps between them.
        let mut last: Option<usize> = None;
        for i in 0..p.code.len() {
            if p.code[i] == Op::Nop {
                continue;
            }
            if target[i] {
                last = None;
            }
            let small = |v: u32| v <= u16::MAX as u32;
            let joined = match (last.map(|l| p.code[l]), p.code[i]) {
                (Some(Op::GetLoc(a)), Op::GetLoc(b)) if small(a) && small(b) => Some(Op::GetLoc2(a as u16, b as u16)),
                (Some(Op::GetLoc(a)), Op::GetProp(k)) if small(a) => Some(Op::GetLocProp(a as u16, k)),
                (Some(Op::Int(k)), Op::Bin(BinOp::Add)) => Some(Op::AddInt(k)),
                (Some(Op::Int(k)), Op::Bin(BinOp::Sub)) if k != 0 && k != i32::MIN => Some(Op::AddInt(-k)),
                (Some(Op::Bin(b @ (BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::SEq | BinOp::SNe))), Op::IfFalse(t)) => Some(Op::CmpJump(b, t)),
                _ => None,
            };
            match (joined, last) {
                (Some(j), Some(l)) => {
                    // The joined instruction sits where the second was, with its messages.
                    p.code[l] = Op::Nop;
                    p.code[i] = j;
                    last = None;
                }
                _ => last = Some(i),
            }
        }
        let mut at = vec![0u32; p.code.len() + 1];
        let mut n = pre.len() as u32;
        for (i, op) in p.code.iter().enumerate() {
            at[i] = n;
            n += (*op != Op::Nop) as u32;
        }
        at[p.code.len()] = n;
        pre.extend(p.code.iter().filter(|o| **o != Op::Nop).map(|o| retarget(*o, |t| at[t as usize])));
        p.code = pre;
        p.pos.iter_mut().for_each(|x| x.0 = at[x.0 as usize]);
        p.pos.dedup_by_key(|x| x.0);
        p.locals = f.vars.len() as u32;
        p.source = Some(self.source.clone());
        for v in [&mut p.pos as &mut dyn Shrink, &mut p.consts, &mut p.code] {
            v.shrink();
        }
        Ok(p)
    }

    // ---- statements ---------------------------------------------------------------

    fn stmts(&mut self, b: &[Stmt]) -> R {
        b.iter().try_for_each(|s| self.stmt(s))
    }
    fn block(&mut self, b: &[Stmt], lex: &[Lex]) -> R {
        self.open(lex);
        self.hoist(b)?;
        self.stmts(b)?;
        self.close();
        Ok(())
    }
    fn target(&mut self, is_loop: bool, plain: bool) {
        let labels = core::mem::take(&mut self.f().labels);
        self.f().ctrl.push(Ctrl::Target { labels, is_loop, plain, breaks: Vec::new(), continues: Vec::new() });
    }
    fn end_target(&mut self) {
        if let Some(Ctrl::Target { breaks, .. }) = self.f().ctrl.pop() {
            for b in breaks {
                self.patch(b);
            }
        }
    }
    fn continue_here(&mut self) {
        let list = match self.f().ctrl.last_mut() {
            Some(Ctrl::Target { continues, .. }) => core::mem::take(continues),
            _ => Vec::new(),
        };
        for c in list {
            self.patch(c);
        }
    }

    fn stmt(&mut self, s: &Stmt) -> R {
        self.deep()?;
        if !matches!(s, Stmt::For { .. } | Stmt::ForEach { .. } | Stmt::While(..) | Stmt::DoWhile(..) | Stmt::Labeled(..) | Stmt::Block(..)) {
            self.f().labels.clear();
        }
        match s {
            Stmt::Empty => {}
            Stmt::Expr(e) => match self.f().ret {
                Some(v) => {
                    self.expr(e)?;
                    self.emit(Op::SetLoc(v));
                }
                None => self.void(e)?,
            },
            Stmt::Decl(k, list) => {
                for (p, init) in list {
                    match init {
                        Some(e) => {
                            self.named(e, p)?;
                            self.bind(p, *k != DeclKind::Var)?;
                        }
                        None if *k != DeclKind::Var => {
                            self.emit(Op::Undef);
                            self.bind(p, true)?;
                        }
                        None => {}
                    }
                }
            }
            Stmt::Func(f) => {
                // In old code a function in a block is also seen outside of it.
                if let Some(n) = f.name
                    && !self.f().p.strict
                    && (self.f().scopes.len() > 1)
                {
                    self.get(n, 0);
                    match self.f().scopes[0].names.get(&n).copied() {
                        Some(v) => self.emit(Op::SetLoc(v)),
                        None if self.funs.len() == 1 => self.emit(Op::SetGlobal(n, false)),
                        None => self.emit(Op::Pop),
                    };
                }
            }
            Stmt::Class(c) => {
                self.class(c, None)?;
                if let Some(n) = c.name {
                    self.init(n);
                }
            }
            Stmt::Return(e) => {
                match e {
                    Some(e) => self.expr(e)?,
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                if e.is_some() && self.f().p.gener && self.f().p.is_async {
                    self.emit(Op::Await);
                }
                self.ret()?;
            }
            Stmt::If(c, a, b) => {
                self.expr(c)?;
                let no = self.emit(Op::IfFalse(0));
                self.stmt(a)?;
                match b {
                    Some(b) => {
                        let end = self.emit(Op::Jump(0));
                        self.patch(no);
                        self.stmt(b)?;
                        self.patch(end);
                    }
                    None => self.patch(no),
                }
            }
            Stmt::Block(b, lex) => {
                // `for` comes wrapped in the block of its variables; labels go to it.
                let wraps = matches!(b[..], [Stmt::For { .. } | Stmt::ForEach { .. }]);
                if wraps || self.f().labels.is_empty() {
                    return self.block(b, lex);
                }
                self.target(false, false);
                self.block(b, lex)?;
                self.end_target();
            }
            Stmt::While(c, body) => {
                self.target(true, true);
                let top = self.here();
                self.expr(c)?;
                let out = self.emit(Op::IfFalse(0));
                self.stmt(body)?;
                self.continue_here();
                self.emit(Op::Loop(top));
                self.patch(out);
                self.end_target();
            }
            Stmt::DoWhile(body, c) => {
                self.target(true, true);
                let top = self.here();
                self.stmt(body)?;
                self.continue_here();
                self.expr(c)?;
                let out = self.emit(Op::IfFalse(0));
                self.emit(Op::Loop(top));
                self.patch(out);
                self.end_target();
            }
            Stmt::For { init, test, update, body } => {
                let mut fresh = Vec::new();
                match init {
                    Some(ForInit::Decl(k, list)) => {
                        if *k == DeclKind::Let {
                            list.iter().for_each(|(p, _)| pat_names(p, &mut fresh));
                        }
                        // Labels are for the loop, not its first statement.
                        let labels = core::mem::take(&mut self.f().labels);
                        for (p, i) in list {
                            match i {
                                Some(e) => self.named(e, p)?,
                                None if *k == DeclKind::Var => continue,
                                None => {
                                    self.emit(Op::Undef);
                                }
                            }
                            self.bind(p, *k != DeclKind::Var)?;
                        }
                        self.f().labels = labels;
                    }
                    Some(ForInit::Expr(e)) => self.void(e)?,
                    None => {}
                }
                self.target(true, true);
                let top = self.here();
                let out = match test {
                    Some(t) => {
                        self.expr(t)?;
                        Some(self.emit(Op::IfFalse(0)))
                    }
                    None => None,
                };
                self.stmt(body)?;
                self.continue_here();
                // Each round has its own variables for closures to keep.
                for n in fresh {
                    if let (Ref::Local(v), ..) = self.resolve(n) {
                        self.emit(Op::Fresh(v));
                    }
                }
                if let Some(u) = update {
                    self.void(u)?;
                }
                self.emit(Op::Loop(top));
                if let Some(o) = out {
                    self.patch(o);
                }
                self.end_target();
            }
            Stmt::ForEach { decl, pat, obj, body, each } => self.for_each(*decl, pat, obj, body, *each)?,
            Stmt::Break(l) => {
                let i = self.find_target(*l, false)?;
                self.leave(Exit::Break(i))?;
            }
            Stmt::Continue(l) => {
                let i = self.find_target(*l, true)?;
                self.leave(Exit::Continue(i))?;
            }
            Stmt::Throw(e, at) => {
                self.expr(e)?;
                self.mark(*at, *at);
                self.emit(Op::Throw);
            }
            Stmt::Try { block, param, handler, finalizer } => match finalizer {
                None => self.try_catch(block, param.as_ref(), handler.as_deref())?,
                Some(f) => {
                    let (kind, value) = (self.var(VarKind::Var), self.var(VarKind::Var));
                    let on_throw = self.emit(Op::PushTry(0));
                    self.f().ctrl.push(Ctrl::Finally { kind, value, exits: Vec::new(), jumps: Vec::new() });
                    if handler.is_some() {
                        self.try_catch(block, param.as_ref(), handler.as_deref())?;
                    } else {
                        self.stmt(block)?;
                    }
                    let Some(Ctrl::Finally { exits, mut jumps, .. }) = self.f().ctrl.pop() else { return Err(String::from("compiler")) };
                    self.emit(Op::PopTry);
                    self.emit(Op::Int(0));
                    self.emit(Op::SetLoc(kind));
                    jumps.push(self.emit(Op::Jump(0)));
                    self.patch(on_throw);
                    self.emit(Op::SetLoc(value));
                    self.emit(Op::Int(1));
                    self.emit(Op::SetLoc(kind));
                    for j in jumps {
                        self.patch(j);
                    }
                    let ret = self.f().ret.take();
                    self.stmt(f)?;
                    self.f().ret = ret;
                    // Go on with what the block was doing.
                    let mut next = self.when(kind, 1);
                    self.emit(Op::GetLoc(value));
                    self.emit(Op::Throw);
                    for (i, e) in exits.into_iter().enumerate() {
                        self.patch(next);
                        next = self.when(kind, i as i32 + 2);
                        if e == Exit::Return {
                            self.emit(Op::GetLoc(value));
                            self.ret()?;
                        } else {
                            self.leave(e)?;
                        }
                    }
                    self.patch(next);
                }
            },
            Stmt::Switch(d, cases, lex) => {
                self.expr(d)?;
                let v = self.var(VarKind::Var);
                self.emit(Op::SetLoc(v));
                self.target(false, true);
                self.open(lex);
                for c in cases {
                    self.hoist(&c.body)?;
                }
                let mut jumps = Vec::new();
                for c in cases {
                    if let Some(t) = &c.test {
                        self.emit(Op::GetLoc(v));
                        self.expr(t)?;
                        self.emit(Op::Bin(BinOp::SEq));
                        jumps.push(self.emit(Op::IfTrue(0)));
                    }
                }
                let other = self.emit(Op::Jump(0));
                let mut jumps = jumps.into_iter();
                let mut has_default = false;
                for c in cases {
                    match c.test {
                        Some(_) => {
                            if let Some(j) = jumps.next() {
                                self.patch(j);
                            }
                        }
                        None => {
                            has_default = true;
                            self.patch(other);
                        }
                    }
                    self.stmts(&c.body)?;
                    // Another case may be entered without these declarations having run.
                    for (n, _) in lex {
                        if let (Ref::Local(x), k, _) = self.resolve(*n)
                            && k != VarKind::Var
                        {
                            self.f().vars[x as usize].set = false;
                        }
                    }
                }
                if !has_default {
                    self.patch(other);
                }
                self.close();
                self.end_target();
            }
            Stmt::Labeled(l, body) => {
                self.f().labels.push(*l);
                if matches!(**body, Stmt::While(..) | Stmt::DoWhile(..) | Stmt::Labeled(..) | Stmt::Block(..)) {
                    return self.stmt(body);
                }
                self.target(false, false);
                self.stmt(body)?;
                self.end_target();
            }
            Stmt::With(o, body) => {
                self.withs += 1;
                self.expr(o)?;
                self.emit(Op::CheckObj);
                let n = self.atoms.pin(&format!("%with{}", self.withs + self.funs.len() as u32 * 1000));
                self.f().scopes.push(Scope::default());
                let v = self.declare(n, VarKind::Var);
                self.emit(Op::SetLoc(v));
                if let Some(s) = self.f().scopes.last_mut() {
                    s.with = Some(n);
                }
                self.stmt(body)?;
                self.close();
                self.withs -= 1;
            }
            Stmt::Export(_) => {}
        }
        Ok(())
    }

    /// Skip the following code unless the `finally` record says `k`.
    fn when(&mut self, kind: u32, k: i32) -> usize {
        self.emit(Op::GetLoc(kind));
        self.emit(Op::Int(k));
        self.emit(Op::Bin(BinOp::SEq));
        self.emit(Op::IfFalse(0))
    }

    fn try_catch(&mut self, block: &Stmt, param: Option<&Pat>, handler: Option<&Stmt>) -> R {
        let on_throw = self.emit(Op::PushTry(0));
        self.f().ctrl.push(Ctrl::Try);
        self.stmt(block)?;
        self.f().ctrl.pop();
        self.emit(Op::PopTry);
        let end = self.emit(Op::Jump(0));
        self.patch(on_throw);
        if let Some(Stmt::Block(b, lex)) = handler {
            self.open(lex);
            match param {
                Some(p) => self.bind(p, true)?,
                None => {
                    self.emit(Op::Pop);
                }
            }
            self.stmts(b)?;
            self.close();
        }
        self.patch(end);
        Ok(())
    }

    fn for_each(&mut self, decl: Option<DeclKind>, pat: &Pat, obj: &Expr, body: &Stmt, each: Each) -> R {
        let lexical = matches!(decl, Some(DeclKind::Let | DeclKind::Const));
        let labels = core::mem::take(&mut self.f().labels);
        self.expr(obj)?;
        self.f().labels = labels;
        let mut names = Vec::new();
        if lexical {
            pat_names(pat, &mut names);
        }
        let vars: Vec<u32> = names.iter().filter_map(|n| if let (Ref::Local(v), ..) = self.resolve(*n) { Some(v) } else { None }).collect();
        if each == Each::In {
            self.emit(Op::ForInStart);
            // Only exits that go further than this loop drop the keys themselves.
            self.f().ctrl.push(Ctrl::Values);
            self.target(true, true);
            let top = self.here();
            let out = self.emit(Op::ForIn(0));
            vars.iter().for_each(|v| {
                self.emit(Op::InitLex(*v));
            });
            self.bind(pat, lexical)?;
            self.stmt(body)?;
            self.continue_here();
            self.emit(Op::Loop(top));
            self.patch(out);
            self.end_target();
            self.f().ctrl.pop();
            self.emit(Op::Pop);
            self.emit(Op::Pop);
            return Ok(());
        }
        let is_async = each == Each::AwaitOf;
        self.emit(if is_async { Op::GetAsyncIter } else { Op::GetIter });
        self.target(true, true);
        let top = self.here();
        let mut outs = Vec::new();
        if is_async {
            self.emit(Op::IterCallNext);
            self.emit(Op::Await);
        } else {
            outs.push(self.emit(Op::ForOf(0)));
        }
        outs.push(self.emit(Op::IterUnpack(0)));
        // An exception in the body closes the iterator. The value waits below
        // the handler's stack mark, so it is taken first.
        let v = self.var(VarKind::Var);
        self.emit(Op::SetLoc(v));
        let on_throw = self.emit(Op::PushTry(0));
        self.f().ctrl.push(Ctrl::Iter(is_async));
        vars.iter().for_each(|v| {
            self.emit(Op::InitLex(*v));
        });
        self.emit(Op::GetLoc(v));
        self.bind(pat, lexical)?;
        self.stmt(body)?;
        self.f().ctrl.pop();
        self.continue_here();
        self.emit(Op::PopTry);
        self.emit(Op::Loop(top));
        self.patch(on_throw);
        // it st error: errors of closing give way to the first one.
        let e = self.var(VarKind::Var);
        self.emit(Op::SetLoc(e));
        let quiet = self.emit(Op::PushTry(0));
        if is_async {
            self.emit(Op::AsyncClose);
            self.emit(Op::Await);
            self.emit(Op::Pop);
        } else {
            self.emit(Op::IterClose);
        }
        self.emit(Op::PopTry);
        self.emit(Op::Undef);
        self.patch(quiet);
        self.emit(Op::Pop);
        self.emit(Op::GetLoc(e));
        self.emit(Op::Throw);
        for o in outs {
            self.patch(o);
        }
        self.emit(Op::Pop);
        self.emit(Op::Pop);
        self.end_target();
        Ok(())
    }
    fn find_target(&mut self, label: Option<Name>, cont: bool) -> R<usize> {
        self.f()
            .ctrl
            .iter()
            .rposition(|c| match (c, label) {
                (Ctrl::Target { labels, is_loop, .. }, Some(l)) => labels.contains(&l) && (*is_loop || !cont),
                (Ctrl::Target { is_loop, plain, .. }, None) => {
                    if cont {
                        *is_loop
                    } else {
                        *plain
                    }
                }
                _ => false,
            })
            .ok_or_else(|| match (label, cont) {
                (Some(l), _) => format!("undefined label '{}'", self.atoms.list[l as usize].text),
                (None, true) => String::from("continue outside a loop"),
                (None, false) => String::from("break outside a loop or switch"),
            })
    }

    /// Jump out of enclosing constructs, tidying each on the way.
    fn leave(&mut self, e: Exit) -> R {
        let (Exit::Break(t) | Exit::Continue(t)) = e else { return Ok(()) };
        let n = self.f().ctrl.len();
        for i in (t + 1..n).rev() {
            // `continue` of a `for ... of` goes on inside its handler.
            if matches!(e, Exit::Continue(_)) && i == t + 1 && matches!(self.f().ctrl[i], Ctrl::Iter(_)) {
                break;
            }
            if self.tidy(i, e) {
                return Ok(());
            }
        }
        let j = self.emit(Op::Jump(0));
        if let Ctrl::Target { breaks, continues, .. } = &mut self.f().ctrl[t] {
            if matches!(e, Exit::Break(_)) { breaks.push(j) } else { continues.push(j) }
        }
        Ok(())
    }
    /// Undo construct `i`; true if a `finally` took over.
    fn tidy(&mut self, i: usize, e: Exit) -> bool {
        match &mut self.f().ctrl[i] {
            Ctrl::Target { .. } => {}
            Ctrl::Try => {
                self.emit(Op::PopTry);
            }
            Ctrl::Values => {
                self.emit(Op::Pop);
                self.emit(Op::Pop);
            }
            Ctrl::Iter(is_async) => {
                let is_async = *is_async;
                self.emit(Op::PopTry);
                if is_async {
                    self.emit(Op::AsyncClose);
                    self.emit(Op::Await);
                    self.emit(Op::Pop);
                } else {
                    self.emit(Op::IterClose);
                }
            }
            Ctrl::Finally { kind, exits, .. } => {
                let kind = *kind;
                let k = exits.iter().position(|x| *x == e).unwrap_or_else(|| {
                    exits.push(e);
                    exits.len() - 1
                });
                self.emit(Op::PopTry);
                self.emit(Op::Int(k as i32 + 2));
                self.emit(Op::SetLoc(kind));
                let j = self.emit(Op::Jump(0));
                if let Ctrl::Finally { jumps, .. } = &mut self.f().ctrl[i] {
                    jumps.push(j);
                }
                return true;
            }
        }
        false
    }

    /// Return the value on the stack.
    fn ret(&mut self) -> R {
        let n = self.f().ctrl.len();
        if self.f().ctrl.iter().any(|c| !matches!(c, Ctrl::Target { .. })) {
            // The outermost `finally` on the way keeps the value for later.
            let slot = self.f().ctrl.iter().rev().find_map(|c| if let Ctrl::Finally { value, .. } = c { Some(*value) } else { None });
            let slot = match slot {
                Some(s) => s,
                None => self.var(VarKind::Var),
            };
            self.emit(Op::SetLoc(slot));
            for i in (0..n).rev() {
                if self.tidy(i, Exit::Return) {
                    return Ok(());
                }
            }
            self.emit(Op::GetLoc(slot));
        }
        if self.f().derived && !self.f().p.arrow {
            // `this` may still be unset if an object is returned.
            let (r, ..) = self.resolve(names::H_THIS);
            if let Ref::Local(v) = r {
                self.emit(Op::GetLoc(v));
            }
            self.emit(Op::ReturnDerived);
        } else {
            self.emit(Op::Return);
        }
        Ok(())
    }

    // ---- patterns -----------------------------------------------------------------

    /// An expression whose value goes to `p`: functions take its name.
    fn named(&mut self, e: &Expr, p: &Pat) -> R {
        match p {
            Pat::Id(n, _) if is_anon(e) => self.expr_named(e, *n),
            _ => self.expr(e),
        }
    }
    fn expr_named(&mut self, e: &Expr, n: Name) -> R {
        match e {
            Expr::Func(f) if f.name.is_none() => self.func(f, Some(n)),
            Expr::Class(c) if c.name.is_none() => self.class(c, Some(n)),
            e => self.expr(e),
        }
    }

    /// Store the value on the stack into a pattern (and drop it).
    fn bind(&mut self, p: &Pat, init: bool) -> R {
        self.deep()?;
        match p {
            Pat::Id(n, _) if init => self.init(*n),
            Pat::Id(n, at) => self.set(*n, *at),
            Pat::Expr(e) => {
                if let Expr::Member { obj, prop, .. } = &**e {
                    self.member_base(obj, prop)?;
                    match self.member_size(obj, prop) {
                        1 => self.emit(Op::Swap),
                        2 => self.emit(Op::RotUp),
                        _ => return Err(String::from("invalid assignment target")),
                    };
                    self.member_set(obj, prop)?;
                    self.emit(Op::Pop);
                }
            }
            Pat::Obj(props, rest) => {
                self.emit(Op::CheckObj);
                let mut keys = Vec::new();
                for (k, p, d) in props {
                    self.emit(Op::Dup);
                    match k {
                        Key::Computed(e) => {
                            self.expr(e)?;
                            self.emit(Op::ToKey);
                            if rest.is_some() {
                                let v = self.var(VarKind::Var);
                                self.emit(Op::Dup);
                                self.emit(Op::SetLoc(v));
                                keys.push(Err(v));
                            }
                            self.emit(Op::GetElem);
                        }
                        Key::Name(n) | Key::Private(n) => {
                            keys.push(Ok(*n));
                            let k = self.key(*n);
                            self.emit(Op::GetProp(k));
                        }
                    }
                    self.bind_default(p, d.as_ref(), init)?;
                }
                match rest {
                    Some(r) => {
                        let n = keys.len() as u32;
                        for k in keys {
                            match k {
                                Ok(n) => {
                                    let t = self.text(n);
                                    self.constant(t);
                                }
                                Err(v) => {
                                    self.emit(Op::GetLoc(v));
                                }
                            }
                        }
                        self.emit(Op::ObjRest(n));
                        self.bind(r, init)?;
                    }
                    None => {
                        self.emit(Op::Pop);
                    }
                }
            }
            Pat::Arr(items, rest) => {
                self.emit(Op::GetIter);
                for i in items {
                    self.emit(Op::IterStep);
                    match i {
                        Some((p, d)) => self.bind_default(p, d.as_ref(), init)?,
                        None => {
                            self.emit(Op::Pop);
                        }
                    }
                }
                match rest {
                    Some(r) => {
                        self.emit(Op::IterRest);
                        self.bind(r, init)?;
                        self.emit(Op::Pop);
                        self.emit(Op::Pop);
                    }
                    None => {
                        self.emit(Op::IterClose);
                    }
                }
            }
        }
        Ok(())
    }
    fn bind_default(&mut self, p: &Pat, d: Option<&Expr>, init: bool) -> R {
        if let Some(d) = d {
            let j = self.emit(Op::IfDefinedKeep(0));
            self.named(d, p)?;
            self.patch(j);
        }
        self.bind(p, init)
    }

    // ---- members ------------------------------------------------------------------

    /// How many values `member_base` leaves.
    fn member_size(&self, obj: &Expr, prop: &Key) -> u32 {
        match (obj, prop) {
            (Expr::Super, _) => 3,
            (_, Key::Name(_)) => 1,
            _ => 2,
        }
    }
    /// Push what an access needs: the object, then a key unless it is a name.
    fn member_base(&mut self, obj: &Expr, prop: &Key) -> R {
        if matches!(obj, Expr::Super) {
            self.this();
            self.hidden(names::H_HOME, Op::Home);
        } else {
            self.expr(obj)?;
        }
        match prop {
            Key::Computed(e) => self.expr(e)?,
            Key::Private(n) => self.private(*n)?,
            Key::Name(n) if matches!(obj, Expr::Super) => {
                let t = self.text(*n);
                self.constant(t);
            }
            Key::Name(_) => {}
        }
        Ok(())
    }
    fn private(&mut self, n: Name) -> R {
        if matches!(self.resolve(n).0, Ref::Global) {
            return Err(format!("private field '{}' must be declared in an enclosing class", self.atoms.list[n as usize].text));
        }
        self.get(n, 0);
        Ok(())
    }
    fn member_get(&mut self, obj: &Expr, prop: &Key) {
        let op = match (obj, prop) {
            (Expr::Super, _) => Op::GetSuper,
            (_, Key::Name(n)) => Op::GetProp(self.key(*n)),
            (_, Key::Computed(_)) => Op::GetElem,
            (_, Key::Private(_)) => Op::GetPriv,
        };
        self.emit(op);
    }
    fn member_set(&mut self, obj: &Expr, prop: &Key) -> R {
        let op = match (obj, prop) {
            (Expr::Super, _) => Op::SetSuper,
            (_, Key::Name(n)) => Op::SetProp(self.key(*n)),
            (_, Key::Computed(_)) => Op::SetElem,
            (_, Key::Private(_)) => Op::SetPriv,
        };
        self.emit(op);
        Ok(())
    }
    fn dup_n(&mut self, n: u32) -> R {
        match n {
            1 => self.emit(Op::Dup),
            2 => self.emit(Op::Dup2),
            _ => return Err(String::from("invalid assignment target")),
        };
        Ok(())
    }

    // ---- expressions --------------------------------------------------------------

    /// Evaluate for the effects only.
    fn void(&mut self, e: &Expr) -> R {
        match e {
            Expr::Update { inc, target, .. } => {
                if let Expr::Ident(n, at) = &**target {
                    if let (Ref::Local(v), VarKind::Var | VarKind::Let, w) = self.resolve(*n)
                        && w.is_empty()
                        && self.f().vars[v as usize].set
                    {
                        // Joined into one instruction later unless the variable is shared.
                        self.emit(Op::GetLoc(v));
                        self.emit(if *inc { Op::Inc } else { Op::Dec });
                        self.emit(Op::SetLoc(v));
                        return Ok(());
                    }
                    self.get(*n, *at);
                    self.emit(if *inc { Op::Inc } else { Op::Dec });
                    self.set(*n, *at);
                    return Ok(());
                }
                self.expr(e)?;
                self.emit(Op::Pop);
            }
            Expr::Assign(AssignOp::Plain, p, v) if matches!(**p, Pat::Id(..)) => {
                self.named(v, p)?;
                self.bind(p, false)?;
            }
            Expr::Assign(AssignOp::Bin(op), p, v) if matches!(**p, Pat::Id(..)) => {
                if let Pat::Id(n, at) = &**p {
                    self.get(*n, *at);
                    self.expr(v)?;
                    self.emit(Op::Bin(*op));
                    self.set(*n, *at);
                }
            }
            Expr::Seq(v) => v.iter().try_for_each(|e| self.void(e))?,
            Expr::Paren(e) => self.void(e)?,
            Expr::Logical(op @ (LogOp::And | LogOp::Or), a, b) => {
                self.expr(a)?;
                let j = self.emit(if *op == LogOp::And { Op::IfFalse(0) } else { Op::IfTrue(0) });
                self.void(b)?;
                self.patch(j);
            }
            Expr::Cond(c, a, b) => {
                self.expr(c)?;
                let no = self.emit(Op::IfFalse(0));
                self.void(a)?;
                let end = self.emit(Op::Jump(0));
                self.patch(no);
                self.void(b)?;
                self.patch(end);
            }
            e => {
                self.expr(e)?;
                self.emit(Op::Pop);
            }
        }
        Ok(())
    }

    fn args(&mut self, args: &[Expr]) -> R<Option<u32>> {
        if args.iter().any(|a| matches!(a, Expr::Spread(_))) {
            self.array(args.iter().map(Some))?;
            return Ok(None);
        }
        args.iter().try_for_each(|a| self.expr(a))?;
        Ok(Some(args.len() as u32))
    }
    fn array<'e>(&mut self, items: impl Iterator<Item = Option<&'e Expr>>) -> R {
        // Leading plain items are collected from the stack at once.
        let mut n = Some(0);
        for i in items {
            let plain = matches!(i, Some(e) if !matches!(e, Expr::Spread(_)));
            if let Some(k) = n
                && (!plain || k == 60_000)
            {
                self.emit(Op::Array(k));
                n = None;
            }
            match i {
                None => {
                    self.emit(Op::ArrayHole);
                }
                Some(Expr::Spread(e)) => {
                    self.expr(e)?;
                    self.emit(Op::ArraySpread);
                }
                Some(e) => {
                    self.expr(e)?;
                    match &mut n {
                        Some(k) => *k += 1,
                        None => {
                            self.emit(Op::ArrayPush);
                        }
                    }
                }
            }
        }
        if let Some(k) = n {
            self.emit(Op::Array(k));
        }
        Ok(())
    }

    fn expr(&mut self, e: &Expr) -> R {
        self.deep()?;
        match e {
            Expr::Num(n) => {
                if *n == *n as i32 as f64 && (*n != 0.0 || n.is_sign_positive()) {
                    self.emit(Op::Int(*n as i32));
                } else {
                    self.constant(Value::Num(*n));
                }
            }
            Expr::Str(s) => self.constant(Value::Str(s.clone())),
            Expr::BigInt(s) => {
                let b = crate::bigint::BigInt::from_text(s).ok_or("BigInt literal too large")?;
                self.constant(Value::BigInt(Rc::new(b)));
            }
            Expr::Template(parts, exprs) => {
                let mut n = 0;
                for (i, p) in parts.iter().enumerate() {
                    if !p.is_empty() || i == 0 {
                        self.constant(Value::Str(p.clone()));
                        n += 1;
                    }
                    if let Some(e) = exprs.get(i) {
                        self.expr(e)?;
                        n += 1;
                    }
                }
                self.emit(Op::Concat(n));
            }
            Expr::Tagged(f, parts, exprs) => {
                self.callee(f)?;
                let t = &mut self.f().p.templates;
                t.push((parts.iter().map(|p| p.0.clone()).collect(), parts.iter().map(|p| p.1.clone()).collect()));
                let i = t.len() as u32 - 1;
                self.emit(Op::TemplateObj(i));
                exprs.iter().try_for_each(|e| self.expr(e))?;
                self.emit(Op::Call(exprs.len() as u32 + 1));
            }
            Expr::Regex(p, f) => {
                self.constant(Value::Str(p.clone()));
                self.constant(Value::Str(f.clone()));
                self.emit(Op::Regex(0));
            }
            Expr::Ident(n, at) => self.get(*n, *at),
            Expr::This => self.this(),
            Expr::Super => return Err(String::from("'super' keyword unexpected here")),
            Expr::NewTarget => self.hidden(names::H_TARGET, Op::NewTarget),
            Expr::ImportMeta => {
                self.emit(Op::ImportMeta);
            }
            Expr::ImportCall(e) => {
                self.expr(e)?;
                self.emit(Op::ImportCall);
            }
            Expr::Null => {
                self.emit(Op::Null);
            }
            Expr::Bool(b) => {
                self.emit(Op::Bool(*b));
            }
            Expr::Array(items) => self.array(items.iter().map(|i| i.as_ref()))?,
            Expr::Object(props) => self.object(props)?,
            Expr::Func(f) => self.func(f, None)?,
            Expr::Class(c) => self.class(c, None)?,
            Expr::Unary(op, a) => self.unary(*op, a)?,
            Expr::Update { inc, prefix, target } => self.update(*inc, *prefix, target)?,
            Expr::Binary(op, a, b, at) => {
                // Long chains (`a + b + c + ...`) nest to the left: no recursion.
                let mut chain = vec![(*op, b, *at)];
                let mut first = a;
                while let Expr::Binary(op, a, b, at) = &**first {
                    chain.push((*op, b, *at));
                    first = a;
                }
                self.expr(first)?;
                for (op, b, at) in chain.into_iter().rev() {
                    self.expr(b)?;
                    if matches!(op, BinOp::In | BinOp::InstanceOf) {
                        self.mark(at, at);
                    }
                    self.emit(Op::Bin(op));
                }
            }
            Expr::Logical(op, a, b) => {
                self.expr(a)?;
                let j = self.emit(keep(*op));
                self.expr(b)?;
                self.patch(j);
            }
            Expr::Assign(op, p, v) => self.assign(*op, p, v)?,
            Expr::Cond(c, a, b) => {
                self.expr(c)?;
                let no = self.emit(Op::IfFalse(0));
                self.expr(a)?;
                let end = self.emit(Op::Jump(0));
                self.patch(no);
                self.expr(b)?;
                self.patch(end);
            }
            Expr::Call { callee, args, optional, at } => self.call(callee, args, *optional, *at)?,
            Expr::New(c, args, at) => {
                self.expr(c)?;
                let n = self.args(args)?;
                self.mark(at.0, at.1);
                self.emit(n.map_or(Op::NewSpread, Op::New));
            }
            Expr::Member { obj, prop, optional, at } => {
                if *optional {
                    self.expr(obj)?;
                    self.short(Op::IfNullish(0));
                    match prop {
                        Key::Computed(e) => self.expr(e)?,
                        Key::Private(n) => self.private(*n)?,
                        Key::Name(_) => {}
                    }
                } else {
                    self.member_base(obj, prop)?;
                }
                self.mark(*at, *at);
                self.member_get(obj, prop);
            }
            Expr::PrivateIn(n, o) => {
                self.expr(o)?;
                self.private(*n)?;
                self.emit(Op::HasPriv);
            }
            Expr::Chain(e) => {
                self.f().chain.push(Vec::new());
                self.expr(e)?;
                self.end_chain(Op::Undef);
            }
            Expr::Seq(v) => {
                if let Some((last, first)) = v.split_last() {
                    first.iter().try_for_each(|e| self.void(e))?;
                    self.expr(last)?;
                }
            }
            Expr::Spread(_) => return Err(String::from("unexpected spread")),
            Expr::Yield(v, false) => {
                match v {
                    Some(v) => self.expr(v)?,
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                let wait = self.f().p.is_async;
                self.yield_value(wait)?;
            }
            Expr::Yield(Some(v), true) if !self.f().p.is_async => {
                self.expr(v)?;
                self.emit(Op::GetIterSlow);
                self.emit(Op::Undef);
                self.emit(Op::Int(0));
                let j = self.emit(Op::YieldStar(0));
                self.ret()?;
                self.patch(j);
            }
            Expr::Yield(v, _) => {
                // In an async generator: await and yield each value in turn.
                if let Some(v) = v {
                    self.expr(v)?;
                }
                self.emit(Op::GetAsyncIter);
                let top = self.here();
                self.emit(Op::IterCallNext);
                self.emit(Op::Await);
                let out = self.emit(Op::IterUnpack(0));
                self.f().ctrl.push(Ctrl::Values);
                self.yield_value(false)?;
                self.f().ctrl.pop();
                self.emit(Op::Pop);
                self.emit(Op::Loop(top));
                self.patch(out);
                self.emit(Op::Pop);
                self.emit(Op::Pop);
                self.emit(Op::Undef);
            }
            Expr::Await(e) => {
                self.expr(e)?;
                self.emit(Op::Await);
            }
            Expr::Paren(e) => self.expr(e)?,
            Expr::Intrinsic(name, args) => {
                if name == "call" {
                    args.iter().try_for_each(|a| self.expr(a))?;
                    self.emit(Op::Call(args.len() as u32 - 2));
                    return Ok(());
                }
                let i = crate::vm::INTRINSICS.iter().position(|n| n == name).ok_or_else(|| format!("no %{name}"))?;
                args.iter().try_for_each(|a| self.expr(a))?;
                self.emit(Op::Intrinsic(i as u8, args.len() as u8));
            }
        }
        Ok(())
    }

    fn yield_value(&mut self, wait: bool) -> R {
        let is_async = self.f().p.is_async;
        if wait {
            self.emit(Op::Await);
        }
        let j = self.emit(Op::Yield(0));
        // `return(v)` was called on the generator: do as `return v` here.
        if is_async {
            self.emit(Op::Await);
        }
        self.ret()?;
        self.patch(j);
        Ok(())
    }

    /// Leave the optional chain around here if the value is missing.
    fn short(&mut self, op: Op) {
        let j = self.emit(op);
        if let Some(c) = self.f().chain.last_mut() {
            c.push(j);
        }
    }
    fn end_chain(&mut self, missing: Op) {
        let js = self.f().chain.pop().unwrap_or_default();
        let end = self.emit(Op::Jump(0));
        for j in js {
            self.patch(j);
        }
        self.emit(missing);
        self.patch(end);
    }

    /// Push a function and its `this`.
    fn callee(&mut self, c: &Expr) -> R {
        match c {
            Expr::Paren(e) if !matches!(**e, Expr::Chain(_)) => self.callee(e)?,
            Expr::Member { obj, prop, optional, at } => {
                if matches!(**obj, Expr::Super) {
                    self.expr(c)?;
                    self.this();
                    return Ok(());
                }
                self.expr(obj)?;
                if *optional {
                    self.short(Op::IfNullish(0));
                }
                match prop {
                    Key::Name(n) => {
                        let k = self.key(*n);
                        self.mark(*at, *at);
                        self.emit(Op::GetMethod(k));
                    }
                    Key::Computed(e) => {
                        self.expr(e)?;
                        self.mark(*at, *at);
                        self.emit(Op::GetMethodElem);
                    }
                    Key::Private(n) => {
                        self.emit(Op::Dup);
                        self.private(*n)?;
                        self.emit(Op::GetPriv);
                        self.emit(Op::Swap);
                    }
                }
            }
            Expr::Ident(n, at) => {
                let (r, _, withs) = self.resolve(*n);
                let mut done = Vec::new();
                for w in withs {
                    // A method of the `with` object gets it as `this`.
                    let k = self.key(*n);
                    self.get(w, 0);
                    self.emit(Op::WithHas(k));
                    let no = self.emit(Op::IfFalse(0));
                    self.emit(Op::GetMethod(k));
                    done.push(self.emit(Op::Jump(0)));
                    self.patch(no);
                    self.emit(Op::Pop);
                }
                self.get_ref(*n, r, *at);
                self.emit(Op::Undef);
                for j in done {
                    self.patch(j);
                }
            }
            e => {
                self.expr(e)?;
                self.emit(Op::Undef);
            }
        }
        Ok(())
    }

    fn call(&mut self, callee: &Expr, args: &[Expr], optional: bool, at: (u32, u32)) -> R {
        if matches!(callee, Expr::Super) {
            self.hidden(names::H_FN, Op::Callee);
            self.emit(Op::SuperCtor);
            self.hidden(names::H_TARGET, Op::NewTarget);
            let n = self.args(args)?;
            self.mark(at.0, at.1);
            self.emit(n.map_or(Op::SuperSpread, Op::SuperCall));
            self.emit(Op::Dup);
            self.init(names::H_THIS);
            // Not set for code that runs before `super()`, for instance in an earlier loop round.
            if let (Ref::Local(v), ..) = self.resolve(names::H_THIS) {
                self.f().vars[v as usize].set = false;
                self.f().vars[v as usize].checked = true;
            }
            self.emit(Op::Dup);
            self.hidden(names::H_FN, Op::Callee);
            self.emit(Op::InitFields);
            return Ok(());
        }
        self.callee(callee)?;
        if optional {
            self.short(Op::IfNullishCall(0));
        }
        let n = self.args(args)?;
        self.mark(at.0, at.1);
        self.emit(n.map_or(Op::CallSpread, Op::Call));
        Ok(())
    }

    fn unary(&mut self, op: UnOp, a: &Expr) -> R {
        let op = match op {
            UnOp::Typeof => {
                if let Expr::Ident(n, _) = a {
                    let (r, _, w) = self.resolve(*n);
                    if matches!(r, Ref::Global) && w.is_empty() && *n != names::UNDEFINED {
                        self.emit(Op::TypeofGlobal(*n));
                        return Ok(());
                    }
                }
                Op::Typeof
            }
            UnOp::Delete => return self.delete(a),
            UnOp::Void => {
                self.void(a)?;
                self.emit(Op::Undef);
                return Ok(());
            }
            UnOp::Neg => {
                if let Expr::Num(n) = a {
                    return self.expr(&Expr::Num(-n));
                }
                Op::Neg
            }
            UnOp::Plus => Op::Plus,
            UnOp::Not => Op::Not,
            UnOp::BitNot => Op::BitNot,
        };
        self.expr(a)?;
        self.emit(op);
        Ok(())
    }

    fn delete(&mut self, a: &Expr) -> R {
        let strict = self.f().p.strict;
        match a {
            Expr::Paren(e) => return self.delete(e),
            Expr::Chain(e) => {
                self.f().chain.push(Vec::new());
                self.delete(e)?;
                self.end_chain(Op::Bool(true));
            }
            Expr::Member { obj, prop, optional, .. } => {
                self.expr(obj)?;
                if *optional {
                    self.short(Op::IfNullish(0));
                }
                match prop {
                    Key::Name(n) => {
                        let k = self.key(*n);
                        self.emit(Op::DelProp(k, strict));
                    }
                    Key::Computed(k) => {
                        self.expr(k)?;
                        self.emit(Op::DelElem(strict));
                    }
                    Key::Private(_) => return Err(String::from("private fields cannot be deleted")),
                }
            }
            Expr::Ident(n, _) => {
                if strict {
                    return Err(String::from("delete of an unqualified identifier in strict mode"));
                }
                if matches!(self.resolve(*n).0, Ref::Global) {
                    let g = self.atoms.pin("globalThis");
                    self.get(g, 0);
                    let k = self.key(*n);
                    self.emit(Op::DelProp(k, false));
                } else {
                    self.emit(Op::Bool(false));
                }
            }
            e => {
                self.void(e)?;
                self.emit(Op::Bool(true));
            }
        }
        Ok(())
    }

    fn update(&mut self, inc: bool, prefix: bool, target: &Expr) -> R {
        let op = if inc { Op::Inc } else { Op::Dec };
        match target {
            Expr::Ident(n, at) => {
                self.get(*n, *at);
                if prefix {
                    self.emit(op);
                    self.emit(Op::Dup);
                } else {
                    self.emit(Op::ToNumeric);
                    self.emit(Op::Dup);
                    self.emit(op);
                }
                self.set(*n, *at);
            }
            Expr::Member { obj, prop, at, .. } => {
                self.member_base(obj, prop)?;
                let size = self.member_size(obj, prop);
                if matches!(prop, Key::Computed(_)) && size == 2 {
                    self.emit(Op::ToKey);
                }
                self.dup_n(size)?;
                self.mark(*at, *at);
                self.member_get(obj, prop);
                if prefix {
                    self.emit(op);
                    self.member_set(obj, prop)?;
                } else {
                    // The old value goes below the operands.
                    self.emit(Op::ToNumeric);
                    self.emit(Op::Dup);
                    self.emit(if size == 1 { Op::RotUp } else { Op::RotDown4 });
                    if size == 1 {
                        // o n n -> n n o: put the object between the values.
                        self.emit(Op::Swap);
                    }
                    self.emit(op);
                    self.member_set(obj, prop)?;
                    self.emit(Op::Pop);
                }
            }
            _ => return Err(String::from("invalid increment target")),
        }
        Ok(())
    }

    fn assign(&mut self, op: AssignOp, p: &Pat, v: &Expr) -> R {
        match (op, p) {
            (AssignOp::Plain, Pat::Expr(m)) => {
                let Expr::Member { obj, prop, at, .. } = &**m else { return Err(String::from("invalid assignment target")) };
                self.member_base(obj, prop)?;
                self.expr(v)?;
                self.mark(*at, *at);
                self.member_set(obj, prop)?;
            }
            (AssignOp::Plain, _) => {
                self.named(v, p)?;
                self.emit(Op::Dup);
                self.bind(p, false)?;
            }
            (AssignOp::Bin(op), Pat::Id(n, at)) => {
                self.get(*n, *at);
                self.expr(v)?;
                self.emit(Op::Bin(op));
                self.emit(Op::Dup);
                self.set(*n, *at);
            }
            (AssignOp::Log(op), Pat::Id(n, at)) => {
                self.get(*n, *at);
                let j = self.emit(keep(op));
                self.named(v, p)?;
                self.emit(Op::Dup);
                self.set(*n, *at);
                self.patch(j);
            }
            (_, Pat::Expr(m)) => {
                let Expr::Member { obj, prop, at, .. } = &**m else { return Err(String::from("invalid assignment target")) };
                self.member_base(obj, prop)?;
                let size = self.member_size(obj, prop);
                if matches!(prop, Key::Computed(_)) && size == 2 {
                    self.emit(Op::ToKey);
                }
                self.dup_n(size)?;
                self.mark(*at, *at);
                self.member_get(obj, prop);
                match op {
                    AssignOp::Log(op) => {
                        let j = self.emit(keep(op));
                        self.expr(v)?;
                        self.member_set(obj, prop)?;
                        let end = self.emit(Op::Jump(0));
                        self.patch(j);
                        // Drop the operands below the value that stays.
                        for _ in 0..size {
                            self.emit(Op::Swap);
                            self.emit(Op::Pop);
                        }
                        self.patch(end);
                    }
                    AssignOp::Bin(op) => {
                        self.expr(v)?;
                        self.emit(Op::Bin(op));
                        self.member_set(obj, prop)?;
                    }
                    AssignOp::Plain => {}
                }
            }
            _ => return Err(String::from("invalid assignment target")),
        }
        Ok(())
    }

    fn push_key(&mut self, k: &Key) -> R {
        match k {
            Key::Name(n) => {
                let t = self.text(*n);
                self.constant(t);
            }
            Key::Private(n) => self.private(*n)?,
            Key::Computed(e) => {
                self.expr(e)?;
                self.emit(Op::ToKey);
            }
        }
        Ok(())
    }

    fn object(&mut self, props: &[Prop]) -> R {
        self.emit(Op::Object);
        for p in props {
            match p {
                Prop::KeyValue(Key::Name(names::PROTO), v) if !matches!(v, Expr::Ident(names::PROTO, _)) => {
                    self.expr(v)?;
                    self.emit(Op::SetProto);
                }
                Prop::KeyValue(Key::Name(n), v) => {
                    self.expr_named(v, *n)?;
                    let k = self.key(*n);
                    self.emit(Op::DefField(k));
                }
                Prop::KeyValue(k, v) => {
                    self.push_key(k)?;
                    self.expr(v)?;
                    if is_anon(v) {
                        self.emit(Op::NameElem);
                    }
                    self.emit(Op::DefElem);
                }
                Prop::Method(k, f, kind) => {
                    self.push_key(k)?;
                    self.func(f, None)?;
                    self.emit(Op::DefMethod(method_flags(*kind) | 4));
                }
                Prop::Spread(e) => {
                    self.expr(e)?;
                    self.emit(Op::CopyProps);
                }
                Prop::Cover(..) => return Err(String::from("invalid shorthand property initializer")),
            }
        }
        Ok(())
    }

    fn class(&mut self, c: &Class, name: Option<Name>) -> R {
        self.deep()?;
        self.f().scopes.push(Scope::default());
        if let Some(n) = c.name {
            let v = self.declare(n, VarKind::Const);
            self.emit(Op::InitLex(v));
        }
        // Each evaluation of a class has private names of its own.
        let mut privates: Vec<Name> = Vec::new();
        for m in &c.members {
            if let Key::Private(n) = m.key
                && !privates.contains(&n)
            {
                privates.push(n);
                self.declare(n, VarKind::Var);
                self.emit(Op::NewPrivate(n));
                self.init(n);
            }
        }
        match &c.extends {
            Some(e) => self.expr(e)?,
            None => {
                self.emit(Op::Empty);
            }
        }
        let default;
        let ctor = match &c.ctor {
            Some(f) => f,
            None => {
                default = Rc::new(default_ctor(c));
                &default
            }
        };
        let mut n = Fun::default();
        n.p.name = c.name.or(name);
        self.funs.push(n);
        self.func_body(ctor, Some(c))?;
        let n = self.funs.pop().ok_or("compiler")?;
        let p = self.finish(n)?;
        let ps = &mut self.f().p.protos;
        ps.push(Rc::new(p));
        let i = ps.len() as u32 - 1;
        self.emit(Op::Class(i));
        // Keys are computed once, in order; private methods are made once too.
        let mut computed: Vec<Option<Name>> = Vec::new();
        for (i, m) in c.members.iter().enumerate() {
            computed.push(None);
            if let (Key::Private(n), MemberKind::Method(f, kind)) = (&m.key, &m.kind) {
                self.func(f, None)?;
                self.emit(Op::SetHome(if m.is_static { 2 } else { 1 }));
                let h = self.private_fn(*n, *kind);
                self.declare(h, VarKind::Var);
                self.init(h);
                continue;
            }
            match &m.kind {
                MemberKind::Method(f, kind) => {
                    if m.is_static {
                        self.emit(Op::Swap);
                    }
                    self.push_key(&m.key)?;
                    self.func(f, None)?;
                    self.emit(Op::DefMethod(method_flags(*kind)));
                    if m.is_static {
                        self.emit(Op::Swap);
                    }
                }
                MemberKind::Field(_) => {
                    if let Key::Computed(_) = &m.key {
                        self.push_key(&m.key)?;
                        let h = self.atoms.pin(&format!("%key{}.{i}", self.funs.len()));
                        self.declare(h, VarKind::Var);
                        self.init(h);
                        computed[i] = Some(h);
                    }
                }
                MemberKind::Block(..) => {}
            }
        }
        let has = |st: bool| c.members.iter().any(|m| m.is_static == st && (!matches!(m.kind, MemberKind::Method(..)) || matches!(m.key, Key::Private(_))));
        if has(false) {
            self.synth(names::H_FIELDS, &mut |s| s.fields(c, &computed, false))?;
            self.emit(Op::SetFields);
        }
        self.emit(Op::Pop);
        if let Some(n) = c.name {
            self.emit(Op::Dup);
            self.init(n);
        }
        if has(true) {
            self.synth(names::H_FIELDS, &mut |s| s.fields(c, &computed, true))?;
            self.emit(Op::StaticInit);
        }
        self.close();
        Ok(())
    }
    /// The hidden variable that holds the function of a private method.
    fn private_fn(&mut self, n: Name, kind: FnKind) -> Name {
        let t = format!("%{}{}", self.atoms.list[n as usize].text, method_flags(kind));
        self.atoms.pin(&t)
    }

    /// The body of the function that sets up an instance (or the class itself).
    fn fields(&mut self, c: &Class, computed: &[Option<Name>], is_static: bool) -> R {
        let members = || c.members.iter().enumerate().filter(move |(_, m)| m.is_static == is_static);
        for (_, m) in members() {
            if let (Key::Private(n), MemberKind::Method(_, kind)) = (&m.key, &m.kind) {
                self.emit(Op::This);
                self.private(*n)?;
                let h = self.private_fn(*n, *kind);
                self.get(h, 0);
                self.emit(Op::DefPriv(method_flags(*kind) | 8));
                self.emit(Op::Pop);
            }
        }
        for (i, m) in members() {
            match &m.kind {
                MemberKind::Field(v) => {
                    self.emit(Op::This);
                    match (&m.key, computed[i]) {
                        (_, Some(h)) => self.get(h, 0),
                        (k, _) => self.push_key(k)?,
                    }
                    match (v, &m.key) {
                        (Some(e), Key::Name(n) | Key::Private(n)) => self.expr_named(e, *n)?,
                        (Some(e), _) => {
                            self.expr(e)?;
                            if is_anon(e) {
                                self.emit(Op::NameElem);
                            }
                        }
                        (None, _) => {
                            self.emit(Op::Undef);
                        }
                    }
                    self.emit(if matches!(m.key, Key::Private(_)) { Op::DefPriv(0) } else { Op::DefElem });
                    self.emit(Op::Pop);
                }
                MemberKind::Block(b, lex, vars) => {
                    self.f().scopes.push(Scope::default());
                    for n in vars {
                        self.declare(*n, VarKind::Var);
                    }
                    self.block(b, lex)?;
                    self.close();
                }
                MemberKind::Method(..) => {}
            }
        }
        Ok(())
    }
}

trait Shrink {
    fn shrink(&mut self);
}
impl<T> Shrink for Vec<T> {
    fn shrink(&mut self) {
        self.shrink_to_fit();
    }
}

fn lex_kind(k: LexKind) -> VarKind {
    match k {
        LexKind::Const => VarKind::Const,
        LexKind::Func => VarKind::Var,
        LexKind::Let | LexKind::Class => VarKind::Let,
    }
}

fn method_flags(k: FnKind) -> u8 {
    match k {
        FnKind::Method => 0,
        FnKind::Get => 1,
        FnKind::Set => 2,
    }
}

fn keep(op: LogOp) -> Op {
    match op {
        LogOp::And => Op::IfFalseKeep(0),
        LogOp::Or => Op::IfTrueKeep(0),
        LogOp::Nullish => Op::IfNotNullKeep(0),
    }
}

/// `constructor() {}` or `constructor(...args) { super(...args) }`.
fn default_ctor(c: &Class) -> Func {
    let derived = c.extends.is_some();
    let args = || Expr::Ident(names::H_ARGS, 0);
    let call = || Expr::Call { callee: Box::new(Expr::Super), args: vec![Expr::Spread(Box::new(args()))], optional: false, at: c.src };
    Func {
        name: c.name,
        params: Vec::new(),
        rest: derived.then_some(Pat::Id(names::H_ARGS, 0)),
        body: Body::Block(if derived { vec![Stmt::Expr(call())] } else { Vec::new() }),
        arrow: false,
        is_async: false,
        gener: false,
        method: false,
        ctor: if derived { Ctor::Derived } else { Ctor::Base },
        strict: true,
        self_name: false,
        vars: Vec::new(),
        lex: Vec::new(),
        src: c.src,
    }
}

/// The instruction with its jump target changed by `f` (others unchanged).
fn retarget(op: Op, mut f: impl FnMut(u32) -> u32) -> Op {
    match op {
        Op::Jump(t) => Op::Jump(f(t)),
        Op::Loop(t) => Op::Loop(f(t)),
        Op::IfFalse(t) => Op::IfFalse(f(t)),
        Op::IfTrue(t) => Op::IfTrue(f(t)),
        Op::IfFalseKeep(t) => Op::IfFalseKeep(f(t)),
        Op::IfTrueKeep(t) => Op::IfTrueKeep(f(t)),
        Op::IfNotNullKeep(t) => Op::IfNotNullKeep(f(t)),
        Op::IfDefinedKeep(t) => Op::IfDefinedKeep(f(t)),
        Op::IfNullish(t) => Op::IfNullish(f(t)),
        Op::IfNullishCall(t) => Op::IfNullishCall(f(t)),
        Op::PushTry(t) => Op::PushTry(f(t)),
        Op::ForOf(t) => Op::ForOf(f(t)),
        Op::IterUnpack(t) => Op::IterUnpack(f(t)),
        Op::ForIn(t) => Op::ForIn(f(t)),
        Op::Yield(t) => Op::Yield(f(t)),
        Op::YieldStar(t) => Op::YieldStar(f(t)),
        Op::CmpJump(b, t) => Op::CmpJump(b, f(t)),
        op => op,
    }
}
