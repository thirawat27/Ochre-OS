//! What scripts need from elsewhere: other scripts, modules, and the answers to
//! their requests. Nothing here waits. The embedding program takes the lists of
//! what is wanted, and hands over what came.

use alloc::rc::Rc;
use core::cell::RefCell;

use super::*;

/// Most requests of a page that wait for an answer.
const MAX_REQUESTS: usize = 200;

/// A `<script type=module>`.
struct Root {
    node: NodeId,
    url: String,
    /// It stood in the page: these run in their order, before the page is ready.
    in_page: bool,
}

/// The names of an import map with their addresses.
type Names = Rc<RefCell<Vec<(String, String)>>>;
/// What the names in scripts without an address of their own count from.
type Base = Rc<RefCell<String>>;

#[derive(Default)]
pub(super) struct Modules {
    roots: Vec<Root>,
    asked: BTreeSet<String>,
    to_ask: Vec<String>,
    failed: BTreeSet<String>,
    names: Names,
    base: Base,
    /// The page is ready only when its modules have run.
    holds: bool,
}

impl Modules {
    /// Finds the address of a module from its name.
    pub(super) fn resolver(&self) -> js::ResolveUrl {
        let (names, page) = (self.names.clone(), self.base.clone());
        Rc::new(move |base, name| {
            let page = page.borrow();
            let own = crate::url::resolve(&page, base);
            let base = own.as_deref().unwrap_or(&page);
            let names = names.borrow();
            // The longest name that fits; one that ends with a slash stands for a folder.
            let fits = names.iter().filter(|(k, _)| k == name || k.ends_with('/') && name.starts_with(k.as_str())).max_by_key(|x| x.0.len());
            if let Some((k, to)) = fits {
                return format!("{to}{}", &name[k.len()..]);
            }
            let is_address = name.starts_with(['/', '.']) || Url::parse(name, None).is_some();
            let full = if is_address { crate::url::resolve(base, name) } else { None };
            // What is no address cannot be loaded, and is named in the error.
            full.unwrap_or_else(|| String::from(name))
        })
    }

    fn ask(&mut self, url: &str) {
        if self.asked.insert(String::from(url)) {
            self.to_ask.push(String::from(url));
        }
    }
}

fn base(d: &Dom) -> String {
    d.doc.base_href().and_then(|b| crate::url::resolve(&d.url, b)).unwrap_or_else(|| d.url.clone())
}

/// Begin with a module script.
pub(super) fn add_root(it: &mut Interp, node: NodeId, in_page: bool) {
    let d = dom(it);
    let base = base(d);
    let src = d.doc.attr(node, "src").map(|u| crate::url::resolve(&base, u.trim()).unwrap_or_else(|| String::from(u)));
    let url = match src {
        Some(u) => {
            d.modules.ask(&u);
            u
        }
        None => {
            // One in the page has no address of its own.
            let url = format!("{}#module-{node}", base.split('#').next().unwrap_or(&base));
            let code = d.doc.text_content(node);
            d.modules.asked.insert(url.clone());
            add(it, &url, &base, &code);
            url
        }
    };
    dom(it).modules.roots.push(Root { node, url, in_page });
}

/// Read a module, and ask for those it needs.
fn add(it: &mut Interp, url: &str, base: &str, code: &str) {
    match it.add_module_from(url, base, code) {
        Ok(needs) => needs.iter().for_each(|n| dom(it).modules.ask(n)),
        Err(e) => {
            it.report(&e);
            dom(it).modules.failed.insert(String::from(url));
        }
    }
}

pub(super) fn install(it: &mut Interp, h: ObjId) {
    // Hands a request over; its number, by which the answer comes to `answer` in `net.js`.
    def(it, h, "request", 8, |it, _, a, _| {
        let (method, url) = (text_arg(it, &a, 0)?, text_arg(it, &a, 1)?);
        let mut headers = Vec::new();
        let list = arg(&a, 2);
        let count = it.get(&list, "length")?.as_num().unwrap_or(0.0) as usize;
        for i in 0..count.min(1000) {
            let pair = it.get(&list, &i.to_string())?;
            let (k, v) = (it.get(&pair, "0")?, it.get(&pair, "1")?);
            headers.push((it.to_string(&k)?.to_string(), it.to_string(&v)?.to_string()));
        }
        let body = match arg(&a, 3) {
            Value::Null => Vec::new(),
            b => it.byte_view(&b).unwrap_or_default(),
        };
        let mode = match &*text_arg(it, &a, 4)? {
            "same-origin" => fetch::Mode::SameOrigin,
            "no-cors" => fetch::Mode::NoCors,
            _ => fetch::Mode::Cors,
        };
        let credentials = match &*text_arg(it, &a, 5)? {
            "omit" => fetch::Credentials::Omit,
            "include" => fetch::Credentials::Include,
            _ => fetch::Credentials::SameOrigin,
        };
        let redirect = match &*text_arg(it, &a, 6)? {
            "error" => fetch::Redirect::Error,
            "manual" => fetch::Redirect::Manual,
            _ => fetch::Redirect::Follow,
        };
        let cache = match &*text_arg(it, &a, 7)? {
            "no-store" | "reload" => fetch::Cache::Off,
            "no-cache" => fetch::Cache::Check,
            _ => fetch::Cache::Default,
        };
        let d = dom(it);
        if d.requests.len() >= MAX_REQUESTS {
            return Err(it.range_error("too many requests at once"));
        }
        d.next_request += 1;
        let id = d.next_request;
        d.requests.push(fetch::Request { id, method, url, headers, body, mode, credentials, redirect, cache });
        Ok(Value::Num(id as f64))
    });
    def(it, h, "abort", 1, |it, _, a, _| {
        let id = it.to_number(&arg(&a, 0))? as u64;
        let d = dom(it);
        let count = d.requests.len();
        d.requests.retain(|r| r.id != id);
        if d.requests.len() == count {
            d.aborted.push(id);
        }
        Ok(Value::Undefined)
    });
}

impl ScriptHost {
    /// Call a function of the page's libraries as a task of its own.
    pub(super) fn call(&mut self, f: &Value, args: Vec<Value>) {
        self.it.steps = 0;
        if let Err(e) = self.it.call_from_host(f, Value::Undefined, args) {
            self.it.report(&e);
        }
    }

    /// Run the page's scripts in document order, `defer`red ones last (`fetch`
    /// loads `src` scripts), then fire DOMContentLoaded and load, unless there are
    /// modules: these are in [`ScriptHost::take_modules`] now, and the events come
    /// when they have run. Errors go to the console. Scripts added meanwhile wait in
    /// [`ScriptHost::take_scripts`].
    pub fn run_scripts(&mut self, fetch: &mut dyn FnMut(&str) -> Option<String>) {
        let d = self.dom();
        *d.modules.base.borrow_mut() = base(d);
        self.read_import_maps();
        let plant = self.dom().hooks.plant.clone();
        self.call(&plant, Vec::new());
        let d = self.dom();
        let scripts: Vec<NodeId> = d.doc.descendants(0).filter(|&n| d.doc.is_element(n, "script") && is_script(&d.doc, n)).collect();
        d.started.extend(&scripts);
        let (modules, classic): (Vec<NodeId>, Vec<NodeId>) = scripts.into_iter().partition(|&s| d.doc.is_module_script(s));
        let (late, now): (Vec<NodeId>, Vec<NodeId>) = classic.into_iter().partition(|&s| d.doc.attr(s, "src").is_some() && d.doc.attr(s, "defer").is_some());
        for s in now {
            self.run_element(s, fetch);
        }
        self.dom().ready = "interactive";
        self.reached(0);
        self.fire(0, "readystatechange");
        for s in late {
            self.run_element(s, fetch);
        }
        self.dom().modules.holds = true;
        for s in modules {
            add_root(&mut self.it, s, true);
        }
        self.advance();
    }

    /// Note when the page got so far.
    fn reached(&mut self, phase: usize) {
        let now = self.it.now();
        let d = self.dom();
        // Zero stands for what has not happened.
        d.phases[phase] = (now - d.began_ms).max(0.1);
    }

    fn run_element(&mut self, s: NodeId, fetch: &mut dyn FnMut(&str) -> Option<String>) {
        let d = self.dom();
        match d.doc.attr(s, "src").map(|u| String::from(u.trim())) {
            Some(u) => {
                let code = fetch(&u);
                self.finish_script(s, &u, code.as_deref());
            }
            None => {
                let code = d.doc.text_content(s);
                d.current_script = Some(s);
                self.run_task(&code);
                self.dom().current_script = None;
            }
        }
    }

    /// `<script type=importmap>`: which addresses names of modules stand for. The part `scopes`
    /// is not used.
    fn read_import_maps(&mut self) {
        let d = self.dom();
        let is_map = |n: &NodeId| d.doc.is_element(*n, "script") && d.doc.attr(*n, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("importmap"));
        let maps: Vec<String> = d.doc.descendants(0).filter(is_map).map(|n| d.doc.text_content(n)).collect();
        for text in maps {
            let f = self.dom().hooks.import_map.clone();
            self.it.steps = 0;
            let mut all = Vec::new();
            match self.it.call_from_host(&f, Value::Undefined, vec![Value::str(&text)]) {
                Ok(list) => {
                    self.it.roots.push(list.clone());
                    let count = self.it.get(&list, "length").ok().and_then(|n| n.as_num()).unwrap_or(0.0) as usize;
                    for i in 0..count.min(10_000) {
                        let s = self.it.get(&list, &i.to_string()).unwrap_or_default();
                        all.push(self.it.to_display_string(&s));
                    }
                    self.it.roots.pop();
                }
                Err(e) => self.it.report(&e),
            }
            let names = self.dom().modules.names.clone();
            let mut names = names.borrow_mut();
            for [name, to] in all.as_chunks().0 {
                if !names.iter().any(|n| n.0 == *name) {
                    names.push((name.clone(), to.clone()));
                }
            }
        }
    }

    /// Scripts with a `src` that scripts added to the page: load each and hand it to
    /// [`ScriptHost::finish_script`].
    pub fn take_scripts(&mut self) -> Vec<Wanted> {
        core::mem::take(&mut self.dom().wanted)
    }

    /// Run a loaded script element (`None`: loading failed) and tell its listeners.
    pub fn finish_script(&mut self, node: NodeId, src: &str, code: Option<&str>) {
        if node >= self.doc().nodes.len() {
            return;
        }
        let Some(code) = code else {
            self.it.console.push(format!("error: could not load script {src}"));
            self.fire(node, "error");
            return;
        };
        self.dom().current_script = Some(node);
        self.it.steps = 0;
        if let Err(e) = self.it.run_named(code, src) {
            self.it.report(&e);
        }
        self.dom().current_script = None;
        self.fire(node, "load");
    }

    /// The addresses of modules to load, each once: hand them to [`ScriptHost::finish_module`].
    pub fn take_modules(&mut self) -> Vec<String> {
        let wanted: Vec<String> = self.it.wanted.iter().map(|w| w.0.clone()).collect();
        if !wanted.is_empty() {
            wanted.iter().for_each(|u| self.dom().modules.ask(u));
            // Some may be here already.
            self.advance();
        }
        core::mem::take(&mut self.dom().modules.to_ask)
    }

    /// The text of a module and the address it came from in the end (`None`: loading failed).
    pub fn finish_module(&mut self, url: &str, got: Option<(&str, &str)>) {
        self.it.steps = 0;
        match got {
            Some((from, code)) => add(&mut self.it, url, from, code),
            None => {
                self.it.console.push(format!("error: could not load module {url}"));
                self.dom().modules.failed.insert(String::from(url));
            }
        }
        self.advance();
    }

    /// Run the modules that have all they need.
    fn advance(&mut self) {
        loop {
            let mut first = true;
            let mut next = None;
            for (i, r) in self.seen().modules.roots.iter().enumerate() {
                // Those of the page wait for each other.
                if r.in_page && !core::mem::take(&mut first) {
                    continue;
                }
                let missing = self.it.missing_modules(&r.url);
                let failed = missing.iter().any(|m| self.seen().modules.failed.contains(m));
                if missing.is_empty() || failed {
                    next = Some((i, failed));
                    break;
                }
            }
            let Some((i, failed)) = next else { break };
            let r = self.dom().modules.roots.remove(i);
            self.it.steps = 0;
            if !failed && let Err(e) = self.it.run_module(&r.url) {
                self.it.report(&e);
            }
            self.fire(r.node, if failed { "error" } else { "load" });
        }
        if !self.it.wanted.is_empty() {
            let failed: Vec<String> = self.dom().modules.failed.iter().cloned().collect();
            self.it.steps = 0;
            self.it.finish_imports(&failed);
        }
        let m = &mut self.dom().modules;
        if m.holds && !m.roots.iter().any(|r| r.in_page) {
            m.holds = false;
            self.reached(1);
            self.fire(0, "DOMContentLoaded");
            self.reached(2);
            self.dom().ready = "complete";
            self.reached(3);
            self.fire(0, "readystatechange");
            self.reached(4);
            self.fire(WINDOW, "load");
            self.reached(5);
        }
    }

    pub(super) fn seen(&self) -> &Dom {
        let host: &dyn core::any::Any = &**self.it.host.as_ref().expect("DOM host");
        host.downcast_ref::<Dom>().expect("DOM host")
    }

    /// What scripts ask servers for. Carry each out with [`fetch::run`] and hand the answer to
    /// [`ScriptHost::finish_request`].
    pub fn take_requests(&mut self) -> Vec<fetch::Request> {
        core::mem::take(&mut self.dom().requests)
    }

    /// Requests whose answers nobody waits for any more.
    pub fn take_aborted(&mut self) -> Vec<u64> {
        core::mem::take(&mut self.dom().aborted)
    }

    /// The answer to a request, or why there is none.
    pub fn finish_request(&mut self, id: u64, r: Result<fetch::Response, String>) {
        let f = self.dom().hooks.answer.clone();
        let args = self.answer(id, r).unwrap_or_else(|_| vec![Value::Num(id as f64), Value::str("out of memory")]);
        self.call(&f, args);
    }

    fn answer(&mut self, id: u64, r: Result<fetch::Response, String>) -> Result<Vec<Value>, Ctl> {
        let it = &mut self.it;
        let mut args = vec![Value::Num(id as f64)];
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                args.push(Value::str(&e));
                return Ok(args);
            }
        };
        let mut headers = Vec::with_capacity(r.headers.len());
        for (k, v) in &r.headers {
            // A script could not write other letters either.
            let v: String = v.chars().filter(|c| !matches!(c, '\0' | '\r' | '\n') && (*c as u32) < 256).collect();
            if fetch::is_token(k) {
                headers.push(it.new_array(vec![Value::str(k), Value::str(&v)])?);
            }
        }
        args.extend([Value::Null, Value::str(r.kind), Value::str(&r.url), Value::Bool(r.redirected), Value::Num(f64::from(r.status)), Value::str(&r.reason)]);
        args.push(it.new_array(headers)?);
        args.push(it.new_bytes(r.body)?);
        Ok(args)
    }

    /// The addresses this page has in the history, and which one is shown; true if a script added
    /// one after the others. `None` if nothing changed since the last call.
    pub fn take_entries(&mut self) -> Option<(Vec<String>, usize, bool)> {
        let d = self.dom();
        let added = d.entered.take()?;
        Some((d.entries.0.clone(), d.entries.1, added))
    }

    /// Go `by` entries through the history within this page.
    pub fn go(&mut self, by: i32) {
        let f = self.dom().hooks.go.clone();
        self.call(&f, vec![Value::Num(f64::from(by))]);
    }

    /// The page goes to a part of itself: another address with the same page and a `#name`.
    pub fn go_to_part(&mut self, url: &str, replace: bool) {
        let f = self.dom().hooks.go_hash.clone();
        self.call(&f, vec![Value::str(url), Value::Bool(replace)]);
    }

    /// How many pages back (or forward) a script wants to go, past the entries of this one.
    pub fn take_travel(&mut self) -> Option<i32> {
        self.dom().travel.take()
    }
}
