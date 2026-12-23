//! Modules. The embedding program loads their text ([`Interp::add_module`]
//! names what each needs); they are linked by sharing variable cells.

use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::ast::{Export, Import, LexKind};
use crate::code::{Proto, Source};
use crate::compile::VarKind;
use crate::heap::*;
use crate::interp::*;
use crate::names;
use crate::parser::Goal;
use crate::value::*;

/// Most modules of a page.
const MAX_MODULES: usize = 2000;

pub struct Module {
    /// Where it came from in the end: what it needs is found from there.
    base: String,
    proto: Rc<Proto>,
    /// Shared variables by their names in the module.
    locals: BTreeMap<u32, CellRef>,
    imports: Vec<Import>,
    exports: Vec<Export>,
    /// Addresses of the modules it needs, in order.
    needs: Vec<String>,
    /// Names of the cells the code expects first (imports), then `locals`.
    cells: Vec<u32>,
    started: bool,
    namespace: ObjId,
    /// Settles when the module has run.
    done: ObjId,
}

impl Module {
    pub fn trace(&self, m: &mut Marker) {
        self.locals.values().for_each(|c| m.value(&c.borrow()));
        m.obj(self.namespace);
        m.obj(self.done);
    }
}

impl Interp {
    fn module(&self, url: &str) -> Option<usize> {
        self.module_at.get(url).copied()
    }

    /// Read a module. Returns the addresses of the modules it needs; those
    /// that are not known yet must be added before it can run.
    pub fn add_module(&mut self, url: &str, src: &str) -> Result<Vec<String>, Value> {
        self.add_module_from(url, url, src)
    }

    /// Like [`Interp::add_module`], for a module that a server sent from another address, `base`.
    pub fn add_module_from(&mut self, url: &str, base: &str, src: &str) -> Result<Vec<String>, Value> {
        if let Some(i) = self.module(url) {
            return Ok(self.modules[i].needs.clone());
        }
        match self.read_module(base, src) {
            Ok(m) => {
                let needs = m.needs.clone();
                self.module_at.insert(url.to_string(), self.modules.len());
                self.modules.push(m);
                Ok(needs)
            }
            Err(Ctl::Throw(e)) => Err(e),
            Err(Ctl::Halt(m)) => Err(Value::str(m)),
        }
    }

    fn read_module(&mut self, base: &str, src: &str) -> Result<Module, Ctl> {
        if self.modules.len() >= MAX_MODULES {
            return Err(Ctl::Halt("out of memory: too many modules"));
        }
        let prog = crate::parser::parse(src, Goal::Module, &mut self.atoms, NATIVE_STACK).map_err(|e| self.syntax_error(&e))?;
        let mut needs: Vec<String> = Vec::new();
        let from = prog.imports.iter().map(|i| &i.from).chain(prog.exports.iter().filter_map(|e| if let Export::From(f, _) = e { Some(f) } else { None }));
        for f in from {
            let u = (self.resolve_url)(base, f);
            if !needs.contains(&u) {
                needs.push(u);
            }
        }
        let mut cells: Vec<(u32, VarKind)> = prog.imports.iter().flat_map(|i| i.names.iter().map(|n| (n.1, VarKind::Const))).collect();
        let mut locals = BTreeMap::new();
        for e in &prog.exports {
            let Export::Local(list) = e else { continue };
            for (here, _) in list {
                if cells.iter().any(|c| c.0 == *here) {
                    continue;
                }
                let lex = prog.func.lex.iter().find(|l| l.0 == *here).map(|l| l.1);
                let kind = match lex {
                    Some(LexKind::Const) => VarKind::Const,
                    Some(LexKind::Let | LexKind::Class) => VarKind::Let,
                    Some(LexKind::Func) => VarKind::Var,
                    None if prog.func.vars.contains(here) => VarKind::Var,
                    None => {
                        let n = self.atoms.list[*here as usize].text.clone();
                        return Err(self.syntax_error(&format!("export '{n}' is not defined in the module")));
                    }
                };
                cells.push((*here, kind));
                let v = if kind == VarKind::Var { Value::Undefined } else { Value::Empty };
                locals.insert(*here, Rc::new(RefCell::new(v)));
            }
        }
        let source = Rc::new(Source { url: JsStr::from(base), text: JsStr::from(src), library: false });
        let unit = crate::compile::compile(&prog, source, Some(&cells), &mut self.atoms, NATIVE_STACK).map_err(|e| self.syntax_error(&e))?;
        let done = self.new_promise()?;
        Ok(Module {
            base: base.to_string(),
            proto: unit.proto,
            locals,
            imports: prog.imports,
            exports: prog.exports,
            needs,
            cells: cells.iter().map(|c| c.0).collect(),
            started: false,
            namespace: NONE,
            done,
        })
    }

    /// Modules needed to run `url` that were not added yet.
    pub fn missing_modules(&self, url: &str) -> Vec<String> {
        let (mut seen, mut left) = (BTreeSet::from([url]), VecDeque::from([url]));
        let mut out = Vec::new();
        while let Some(u) = left.pop_front() {
            match self.module(u) {
                Some(m) => left.extend(self.modules[m].needs.iter().map(String::as_str).filter(|n| seen.insert(n))),
                None => out.push(String::from(u)),
            }
        }
        out
    }

    /// The variable behind an exported name.
    fn exported(&mut self, m: usize, name: u32, seen: &mut Vec<(usize, u32)>) -> Result<Option<CellRef>, Ctl> {
        if seen.contains(&(m, name)) {
            return Ok(None);
        }
        seen.push((m, name));
        let mut found = None;
        let mut stars = Vec::new();
        for e in &self.modules[m].exports {
            match e {
                Export::Local(list) => {
                    if let Some((here, _)) = list.iter().find(|x| x.1 == name) {
                        found = Some((None, Some(*here)));
                    }
                }
                Export::From(from, list) => {
                    for (there, outside) in list {
                        match (there, outside) {
                            (None, None) => stars.push(from.clone()),
                            (t, Some(o)) if *o == name => found = Some((Some(from.clone()), *t)),
                            _ => {}
                        }
                    }
                }
            }
        }
        match found {
            Some((None, Some(here))) => {
                if let Some(c) = self.modules[m].locals.get(&here) {
                    return Ok(Some(c.clone()));
                }
                // An imported name exported again.
                let i = self.modules[m].imports.iter().find_map(|i| i.names.iter().find(|n| n.1 == here).map(|n| (i.from.clone(), n.0)));
                match i {
                    Some((from, there)) => self.imported(m, &from, there, seen),
                    None => Ok(None),
                }
            }
            Some((Some(from), there)) => self.imported(m, &from, there, seen),
            _ if name == names::DEFAULT => Ok(None),
            _ => {
                for from in stars {
                    if let Some(c) = self.imported(m, &from, Some(name), seen)? {
                        return Ok(Some(c));
                    }
                }
                Ok(None)
            }
        }
    }
    fn imported(&mut self, m: usize, from: &JsStr, name: Option<u32>, seen: &mut Vec<(usize, u32)>) -> Result<Option<CellRef>, Ctl> {
        let u = (self.resolve_url)(&self.modules[m].base, from);
        let Some(t) = self.module(&u) else { return Err(self.type_error(&format!("module '{u}' was not loaded"))) };
        match name {
            Some(n) => self.exported(t, n, seen),
            None => Ok(Some(Rc::new(RefCell::new(Value::Obj(self.namespace(t)?))))),
        }
    }

    fn export_names(&self, m: usize, seen: &mut Vec<usize>, out: &mut Vec<u32>) {
        if seen.contains(&m) {
            return;
        }
        let top = seen.is_empty();
        seen.push(m);
        for e in &self.modules[m].exports {
            match e {
                Export::Local(l) => out.extend(l.iter().map(|x| x.1).filter(|n| top || *n != names::DEFAULT)),
                Export::From(from, l) => {
                    for x in l {
                        match x.1 {
                            Some(o) => out.push(o),
                            None => {
                                if let Some(t) = self.module(&(self.resolve_url)(&self.modules[m].base, from)) {
                                    self.export_names(t, seen, out);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// The object `import * as x` gives: a getter for every export.
    fn namespace(&mut self, m: usize) -> Result<ObjId, Ctl> {
        if self.modules[m].namespace != NONE {
            return Ok(self.modules[m].namespace);
        }
        let o = self.alloc(Kind::Ordinary, None)?;
        self.modules[m].namespace = o;
        let mut list = Vec::new();
        self.export_names(m, &mut Vec::new(), &mut list);
        list.sort_by(|a, b| self.atoms.list[*a as usize].text.cmp(&self.atoms.list[*b as usize].text));
        list.dedup();
        for n in list {
            let Some(c) = self.exported(m, n, &mut Vec::new())? else { continue };
            let get: NativeFn = |it, _, _, nc| match &nc.data {
                Value::Cell(c) if !matches!(&*c.borrow(), Value::Empty) => Ok(c.borrow().clone()),
                _ => Err(it.reference_error("cannot access an export before initialization")),
            };
            let g = self.native("", 0, get, Value::Cell(c))?;
            self.heap.get_mut(o).props.push(PropKey::atom(n), Value::Accessor(g, NONE), ENUM);
        }
        let tag = Value::str("Module");
        self.heap.get_mut(o).props.push(PropKey::sym(names::sym::TO_STRING_TAG), tag, 0);
        self.heap.get_mut(o).extensible = false;
        Ok(o)
    }

    /// Run a module after those it needs. All of them must have been added.
    pub fn run_module(&mut self, url: &str) -> Result<(), Value> {
        // Depth first, without recursion.
        let mut order = Vec::new();
        let mut todo = alloc::vec![(String::from(url), false)];
        let mut seen = BTreeSet::new();
        while let Some((u, ready)) = todo.pop() {
            if ready {
                order.push(u);
                continue;
            }
            if !seen.insert(u.clone()) {
                continue;
            }
            let Some(m) = self.module(&u) else {
                let p = self.protos.type_error;
                return Err(self.make_error(p, &format!("module '{u}' was not loaded")));
            };
            todo.push((u, true));
            todo.extend(self.modules[m].needs.iter().rev().map(|n| (n.clone(), false)));
        }
        // Everything is linked before anything runs.
        let mut linked = Vec::new();
        for u in &order {
            let Some(m) = self.module(u) else { continue };
            if self.modules[m].started {
                // What needs a module that failed fails like it.
                self.failure(m)?;
                continue;
            }
            match self.link(m) {
                Ok(c) => linked.push((m, c)),
                Err(Ctl::Throw(e)) => return Err(e),
                Err(Ctl::Halt(e)) => return Err(Value::str(e)),
            }
        }
        // Then each makes its functions, so that modules that need each other can call them.
        let kept = self.roots.len();
        let mut waiting = Vec::new();
        let mut result = Ok(());
        for (m, cells) in linked {
            match self.prepare(m, cells) {
                Ok((begin, end)) => waiting.push((m, begin, end)),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        for (m, begin, end) in waiting {
            if result.is_err() {
                break;
            }
            self.modules[m].started = true;
            let done = self.modules[m].done;
            let promise = Value::Obj(done);
            // The code is an async function: exceptions arrive in its promise.
            self.react(end, Reaction::Then { ok: Value::Undefined, err: Value::Undefined, resolve: Value::Undefined, reject: Value::Undefined, promise });
            self.settle(begin, Value::Undefined, true);
            self.run_microtasks();
            result = self.failure(m);
        }
        self.roots.truncate(kept);
        result
    }

    /// Why a module that has run did not get to its end.
    fn failure(&mut self, m: usize) -> Result<(), Value> {
        let done = self.modules[m].done;
        if let Kind::Promise(d) = &mut self.heap.get_mut(done).kind
            && let PromiseState::Rejected(e) = &d.state
        {
            d.handled = true;
            return Err(e.clone());
        }
        Ok(())
    }

    /// Start the code of a module: it makes its functions and waits for the first of these
    /// promises; the second one is that of its end.
    fn prepare(&mut self, m: usize, cells: Rc<[CellRef]>) -> Result<(ObjId, ObjId), Value> {
        let full = |_| Value::str("out of memory: too many objects");
        let proto = self.modules[m].proto.clone();
        let begin = self.new_promise().map_err(full)?;
        self.roots.push(Value::Obj(begin));
        let f = self.root_closure(&proto, cells).map_err(full)?;
        let end = self.call_from_host(&Value::Obj(f), Value::Undefined, alloc::vec![Value::Obj(begin)])?;
        self.roots.push(end.clone());
        end.as_obj().map(|end| (begin, end)).ok_or(Value::Undefined)
    }

    fn link(&mut self, m: usize) -> Result<Rc<[CellRef]>, Ctl> {
        let mut cells = Vec::new();
        let wanted: Vec<(JsStr, Option<u32>)> = self.modules[m].imports.iter().flat_map(|i| i.names.iter().map(|n| (i.from.clone(), n.0))).collect();
        for (from, name) in &wanted {
            match self.imported(m, from, *name, &mut Vec::new())? {
                Some(c) => cells.push(c),
                None => {
                    let n = name.map_or(JsStr::from("*"), |n| self.atoms.list[n as usize].text.clone());
                    return Err(self.syntax_error(&format!("module '{from}' has no export named '{n}'")));
                }
            }
        }
        let md = &self.modules[m];
        cells.extend(md.cells[wanted.len()..].iter().filter_map(|n| md.locals.get(n).cloned()));
        Ok(cells.into())
    }

    /// `import(name)`: a promise of the module's exports.
    pub(crate) fn import_call(&mut self, v: &Value, base: &JsStr) -> Res {
        let p = self.new_promise()?;
        match self.to_string(v) {
            Ok(s) => {
                let u = (self.resolve_url)(base, &s);
                self.wanted.push((u, p));
            }
            Err(Ctl::Throw(e)) => self.settle(p, e, false),
            Err(e) => return Err(e),
        }
        Ok(Value::Obj(p))
    }

    /// Modules that `import()`s wait for. The embedding program loads them
    /// (with [`Interp::add_module`]) and then calls [`Interp::finish_imports`].
    pub fn wanted_modules(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (u, _) in &self.wanted {
            for m in self.missing_modules(u) {
                if !out.contains(&m) {
                    out.push(m);
                }
            }
        }
        out
    }
    /// Settle the `import()`s whose modules are there; those of `failed` addresses are rejected.
    pub fn finish_imports(&mut self, failed: &[String]) {
        let mut i = 0;
        while let Some((u, _)) = self.wanted.get(i) {
            let missing = self.missing_modules(u);
            let bad = missing.iter().find(|m| failed.contains(m));
            if bad.is_none() && !missing.is_empty() {
                i += 1;
                continue;
            }
            // The others stay in the list, where they are not collected.
            let (u, p) = self.wanted.remove(i);
            if let Some(bad) = bad {
                let e = self.make_error(self.protos.type_error, &format!("failed to load module '{bad}'"));
                self.settle(p, e, false);
            } else {
                self.roots.push(Value::Obj(p));
                let r = self.run_module(&u);
                self.roots.pop();
                match r {
                    Err(e) => self.settle(p, e, false),
                    Ok(()) => {
                        let Some(m) = self.module(&u) else { continue };
                        let done = self.modules[m].done;
                        if let Ok(ns) = self.namespace(m)
                            && let Ok(f) = self.native("", 0, |_, _, _, nc| Ok(nc.data.clone()), Value::Obj(ns))
                        {
                            self.react(
                                done,
                                Reaction::Then {
                                    ok: Value::Obj(f),
                                    err: Value::Undefined,
                                    resolve: Value::Undefined,
                                    reject: Value::Undefined,
                                    promise: Value::Obj(p),
                                },
                            );
                        }
                    }
                }
            }
        }
        self.run_microtasks();
    }
}
