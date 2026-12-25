//! Scripts on a page: the DOM for the JavaScript engine (`libs/web/js`).
//!
//! A [`ScriptHost`] owns the page's [`Document`] inside the interpreter. Each
//! DOM node a script touches gets one wrapper object (so `a === b` holds for
//! the same node). Element properties are accessors on shared prototypes; what
//! is easier to say in JavaScript (`URL`, `classList`, `location`, ...) is in
//! `page.js`. Changes mark the document dirty so the embedding program lays it
//! out again; `alert`, navigation, scripts to load and console output are
//! collected for it.
//!
//! A document fragment, and the content of a `<template>`, is a node of kind
//! `Document` other than node 0; it is never part of the page.

use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use js::{Ctl, Interp, Kind, Marker, NOT_THERE, NativeFn, ObjId, Res, Value};

use crate::Limits;
use crate::css::selector::{self, MatchCtx, Selector};
use crate::dom::{Attr, Document, NodeData, NodeId};
use crate::fetch;
use crate::url::Url;

pub mod canvas;
mod load;
mod watch;

use watch::{Change, note, react};

/// The window as an event target.
const WINDOW: NodeId = usize::MAX;
/// Most event listeners a page may add.
const MAX_LISTENERS: usize = 10_000;
/// Most nodes scripts may create.
const MAX_NODES: usize = 200_000;
/// Most text (in nodes, attributes and controls) scripts may put into a page.
const MAX_TEXT: usize = 128 << 20;
/// How far up is looked for the `<svg>` that an element is in.
const MAX_UP: usize = 512;
/// The namespaces of elements.
const HTML: &str = "http://www.w3.org/1999/xhtml";
const SVG: &str = "http://www.w3.org/2000/svg";
const MATH: &str = "http://www.w3.org/1998/Math/MathML";
/// Largest `localStorage` and `sessionStorage` of a site (bytes of keys and values).
pub const MAX_STORAGE: usize = 5 << 20;
/// What `navigator.userAgent` says: the same as `rt::http::user_agent`.
const USER_AGENT: &str = if cfg!(target_arch = "aarch64") {
    concat!("Mozilla/5.0 (Ochre OS; aarch64) Ochre/", env!("CARGO_PKG_VERSION"))
} else {
    concat!("Mozilla/5.0 (Ochre OS; x86_64) Ochre/", env!("CARGO_PKG_VERSION"))
};

struct Listener {
    id: u64,
    target: NodeId,
    kind: String,
    f: Value,
    capture: bool,
    once: bool,
    passive: bool,
}

/// An event on its way through the tree.
struct Flow {
    event: ObjId,
    stop: bool,
    stop_now: bool,
    /// The listener running now promised not to cancel the event.
    passive: bool,
}

/// What a form control holds now (its attributes only give the default).
#[derive(Default)]
struct Control {
    value: Option<String>,
    checked: Option<bool>,
    /// A script wrote the value / the check mark last (not the user).
    value_by_script: bool,
    checked_by_script: bool,
}

/// The cookies of the browser, by the address of the page.
#[derive(Clone, Copy)]
pub struct Cookies {
    /// All that scripts may see, as `document.cookie` shows them.
    pub read: fn(&str) -> String,
    /// One, as it is written to `document.cookie`.
    pub write: fn(&str, &str),
}

/// Where `localStorage` is kept, by the origin of the page.
#[derive(Clone, Copy)]
pub struct Storage {
    pub get: fn(&str, &str) -> Option<String>,
    pub keys: fn(&str) -> Vec<String>,
    /// Keeps a value, or forgets it (`None`). False if there is no room.
    pub set: fn(&str, &str, Option<&str>) -> bool,
}

/// What the layout engine says a style property of an element is.
pub type Computed = Box<dyn Fn(NodeId, &str) -> Option<String>>;

/// A script to load that scripts put into the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub node: NodeId,
    /// The address as it was written.
    pub src: String,
    /// It must not run before the ones that were wanted in order earlier.
    pub in_order: bool,
}

/// The inside of a box: how far it is scrolled (x, y), the size of all in it, how wide the left
/// and the top border are, and the size without borders.
pub type Inside = [f64; 8];

/// How a script changes the page that is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Going {
    #[default]
    Push,
    /// The new page takes the place of this one in the history.
    Replace,
    Reload,
    /// The page stays; only a part of it (`#name`) comes into sight.
    Part,
}

/// Functions of the page's libraries that are called from here.
#[derive(Default)]
struct Hooks {
    answer: Value,
    changed: Value,
    looked: Value,
    /// Makes the shadow trees that are written in the page.
    plant: Value,
    go: Value,
    go_hash: Value,
    import_map: Value,
}

/// The page state the DOM functions work on.
pub struct Dom {
    pub doc: Document,
    /// The address shown; `history.pushState` changes it.
    pub url: String,
    pub viewport: (i32, i32),
    /// How far the page is scrolled (set by the embedding program).
    pub scroll: (i32, i32),
    wrappers: BTreeMap<NodeId, ObjId>,
    listeners: Vec<Listener>,
    next_listener: u64,
    flows: Vec<Flow>,
    /// Functions made from `on...` attributes, with their source.
    handlers: BTreeMap<(NodeId, String), (String, Value)>,
    /// Bytes of text that scripts put into the page.
    text: usize,
    pub dirty: bool,
    pub alerts: Vec<String>,
    pub navigate: Option<String>,
    pub going: Going,
    /// Where `document.cookie` comes from. Without it there are none.
    pub cookies: Option<Cookies>,
    /// Fills a buffer with random bytes fit for keys. Without it there is no `crypto`.
    pub random: Option<fn(&mut [u8])>,
    /// Without it `localStorage` lasts as long as the page.
    pub local: Option<Storage>,
    /// `localStorage` (if it is not kept elsewhere) and `sessionStorage`.
    storage: [Vec<(String, String)>; 2],
    controls: BTreeMap<NodeId, Control>,
    /// Laid-out boxes (x, y, w, h) by node, for getBoundingClientRect.
    pub rects: BTreeMap<NodeId, (i32, i32, i32, i32)>,
    /// What scripts can know of the inside of a box, by node (see [`Inside`]).
    pub boxes: BTreeMap<NodeId, Inside>,
    /// How far scripts want boxes scrolled.
    box_scrolls: BTreeMap<NodeId, (f64, f64)>,
    /// The namespaces of elements that scripts made or saw, unless it is that of HTML.
    spaces: BTreeMap<NodeId, Cow<'static, str>>,
    /// The prototype for each kind of element: by its tag, or by `svg` and its tag.
    kinds: BTreeMap<String, ObjId>,
    /// When the page got ready, step by step: see `navigation` in `time.js`.
    phases: [f64; 6],
    /// The content of templates that a script asked for.
    contents: BTreeMap<NodeId, NodeId>,
    /// Scripts that ran, wait to be loaded, or never run (from `innerHTML`).
    started: BTreeSet<NodeId>,
    wanted: Vec<Wanted>,
    /// Scripts that said they are not `async`.
    in_order: BTreeSet<NodeId>,
    modules: load::Modules,
    current_script: Option<NodeId>,
    /// The script that called `document.write` last, and the last node it wrote.
    written: Option<(NodeId, NodeId)>,
    ready: &'static str,
    focus: Option<NodeId>,
    focus_asked: Option<Option<NodeId>>,
    scroll_asked: Option<(i32, i32)>,
    submits: Vec<(NodeId, Option<NodeId>)>,
    requests: Vec<fetch::Request>,
    aborted: Vec<u64>,
    next_request: u64,
    /// Someone wants to know of changes: these happened since `react`.
    watching: bool,
    changes: Vec<Change>,
    lists: Lists,
    /// Observers want to know where elements are after each layout.
    looking: bool,
    /// The shadow tree of an element, and the element of a shadow tree.
    shadows: BTreeMap<NodeId, NodeId>,
    hosts: BTreeMap<NodeId, NodeId>,
    /// The style sheets that scripts made, as elements, for each tree that took them over
    /// (0 is the page).
    adopted: BTreeMap<NodeId, Vec<NodeId>>,
    /// All that were ever taken over.
    sheets: BTreeSet<NodeId>,
    pub computed: Option<Computed>,
    /// What draws on `<canvas>`.
    pub canvas: Option<Box<dyn canvas::Canvas>>,
    /// The entries that this page has in the history, and which one is shown.
    entries: (Vec<String>, usize),
    /// They changed; true if one was added after this one.
    entered: Option<bool>,
    travel: Option<i32>,
    hooks: Hooks,
    began_ms: f64,
    protos: Protos,
}

#[derive(Default, Clone, Copy)]
struct Protos {
    node: ObjId,
    element: ObjId,
    text: ObjId,
    comment: ObjId,
    document: ObjId,
    fragment: ObjId,
    node_list: ObjId,
    doctype: ObjId,
    html: ObjId,
    svg: ObjId,
    unknown: ObjId,
    event: ObjId,
    mouse_event: ObjId,
    key_event: ObjId,
    input_event: ObjId,
    focus_event: ObjId,
    animation_event: ObjId,
    transition_event: ObjId,
    dom_exception: ObjId,
}

impl js::Host for Dom {
    // Wrappers stay as long as the page: scripts keep properties on them. Nodes
    // are limited, so this is too.
    fn trace(&mut self, h: u64, m: &mut Marker) {
        if h != u64::MAX {
            return;
        }
        self.wrappers.values().for_each(|&o| m.obj(o));
        self.listeners.iter().for_each(|l| m.value(&l.f));
        self.handlers.values().for_each(|(_, f)| m.value(f));
        self.flows.iter().for_each(|f| m.obj(f.event));
        let k = &self.hooks;
        [&k.answer, &k.changed, &k.looked, &k.plant, &k.go, &k.go_hash, &k.import_map].into_iter().for_each(|f| m.value(f));
        let p = self.protos;
        [p.node, p.element, p.text, p.comment, p.document, p.fragment, p.node_list, p.doctype, p.html, p.svg, p.unknown].into_iter().for_each(|o| m.obj(o));
        self.kinds.values().for_each(|&o| m.obj(o));
        self.lists.all.iter().for_each(|l| m.obj(l.2));
        [p.event, p.mouse_event, p.key_event, p.input_event, p.focus_event, p.animation_event, p.transition_event, p.dom_exception]
            .into_iter()
            .for_each(|o| m.obj(o));
    }
    fn dropped(&mut self, _: u64, _: ObjId) {}
}

fn dom(it: &mut Interp) -> &mut Dom {
    let host: &mut dyn core::any::Any = &mut **it.host.as_mut().expect("DOM host");
    host.downcast_mut::<Dom>().expect("DOM host")
}

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn node_of(it: &mut Interp, v: &Value) -> Result<NodeId, Ctl> {
    if let Value::Obj(id) = v
        && let Kind::Host(n) = it.obj(*id).kind
    {
        let n = n as NodeId;
        if n < dom(it).doc.nodes.len() {
            return Ok(n);
        }
    }
    Err(it.type_error("not a DOM node"))
}

fn opt_node(it: &mut Interp, v: &Value) -> Option<NodeId> {
    let n = match v {
        Value::Obj(id) => match it.obj(*id).kind {
            Kind::Host(n) => n as usize,
            _ => return None,
        },
        _ => return None,
    };
    (n < dom(it).doc.nodes.len()).then_some(n)
}

/// An error like the DOM's own, with a `name` scripts can test.
fn dom_error(it: &mut Interp, name: &str, msg: &str) -> Ctl {
    let p = dom(it).protos.dom_exception;
    let e = it.make_error(p, msg);
    if let Value::Obj(o) = e {
        it.define(o, "name", Value::str(name));
    }
    Ctl::Throw(e)
}

/// The namespace of an element: what it was made with, or that of what it is in.
fn space(d: &Dom, n: NodeId) -> &str {
    let mut at = Some(n);
    for _ in 0..MAX_UP {
        let Some(x) = at else { break };
        match d.doc.tag(x) {
            Some("svg") => return SVG,
            Some("math") => return MATH,
            Some("foreignObject") if x != n => return HTML,
            _ => {}
        }
        if let Some(s) = d.spaces.get(&x) {
            return s;
        }
        at = d.doc.nodes[x].parent;
    }
    HTML
}

fn element_proto(d: &mut Dom, n: NodeId) -> ObjId {
    let own = match space(d, n) {
        HTML => None,
        SVG => Some(Cow::Borrowed(SVG)),
        MATH => Some(Cow::Borrowed(MATH)),
        s => Some(Cow::Owned(String::from(s))),
    };
    let tag = d.doc.tag(n).unwrap_or("");
    let p = &d.protos;
    let proto = match own.as_deref() {
        None => d.kinds.get(tag).copied().unwrap_or(if tag.contains('-') { p.html } else { p.unknown }),
        Some(SVG) => d.kinds.get(&format!("svg {tag}")).copied().unwrap_or(p.svg),
        Some(MATH) => d.kinds.get("math").copied().unwrap_or(p.element),
        Some(_) => p.element,
    };
    // It keeps its kind where scripts move it.
    if let Some(s) = own {
        d.spaces.insert(n, s);
    }
    proto
}

/// The one wrapper object of a node.
pub fn wrap(it: &mut Interp, n: NodeId) -> Res {
    if let Some(&o) = dom(it).wrappers.get(&n) {
        return Ok(Value::Obj(o));
    }
    let d = dom(it);
    let proto = match &d.doc.nodes[n].data {
        NodeData::Element { .. } => element_proto(d, n),
        NodeData::Doctype(_) => d.protos.doctype,
        NodeData::Document if n == 0 => d.protos.document,
        NodeData::Document => d.protos.fragment,
        NodeData::Text(_) => d.protos.text,
        NodeData::Comment(_) => d.protos.comment,
    };
    let o = it.alloc(Kind::Host(n as u64), Some(proto))?;
    dom(it).wrappers.insert(n, o);
    Ok(Value::Obj(o))
}

fn wrap_opt(it: &mut Interp, n: Option<NodeId>) -> Res {
    match n {
        Some(n) => wrap(it, n),
        None => Ok(Value::Null),
    }
}

fn wrap_list(it: &mut Interp, ns: Vec<NodeId>) -> Res {
    let mut v = Vec::with_capacity(ns.len());
    for n in ns {
        v.push(wrap(it, n)?);
    }
    let p = dom(it).protos.node_list;
    Ok(Value::Obj(it.alloc(Kind::Array(v), Some(p))?))
}

/// What is in a list that follows the document.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Find {
    Nodes,
    Children,
    Tag(String),
    Class(String),
}

/// The lists that follow the document. One that a script looks at has its elements until the next
/// change of the document, then they are looked for again when they are needed.
#[derive(Default)]
struct Lists {
    all: Vec<(NodeId, Find, ObjId)>,
    by_name: BTreeMap<(NodeId, Find), usize>,
    /// Those that have their elements.
    ready: Vec<usize>,
    /// The document changed since.
    old: bool,
}

/// More lists than this are not kept: they stay as they were when they were made.
const MAX_LISTS: usize = 100_000;

fn live_list(it: &mut Interp, n: NodeId, what: Find) -> Res {
    outdate(it);
    let key = (n, what);
    let d = dom(it);
    if let Some(&i) = d.lists.by_name.get(&key) {
        return Ok(Value::Obj(d.lists.all[i].2));
    }
    if d.lists.all.len() >= MAX_LISTS {
        let found = find_all(it, n, &key.1);
        return wrap_list(it, found);
    }
    let (i, p) = (d.lists.all.len(), d.protos.node_list);
    let o = it.alloc(Kind::Stale(i as u64), Some(p))?;
    let d = dom(it);
    d.lists.all.push((n, key.1.clone(), o));
    d.lists.by_name.insert(key, i);
    Ok(Value::Obj(o))
}

fn find_all(it: &mut Interp, n: NodeId, what: &Find) -> Vec<NodeId> {
    let d = dom(it);
    let below = || d.doc.descendants(n).skip(1);
    let (found, looked): (Vec<NodeId>, usize) = match what {
        Find::Nodes => (d.doc.children(n).collect(), 0),
        Find::Children => (d.doc.children(n).filter(|&c| is_el(d, c)).collect(), 0),
        Find::Tag(t) => {
            let mut looked = 0;
            let is = |x: &NodeId| d.doc.tag(*x).is_some_and(|name| t == "*" || name.eq_ignore_ascii_case(t));
            (below().inspect(|_| looked += 1).filter(is).collect(), looked)
        }
        Find::Class(c) => {
            let mut looked = 0;
            let want: Vec<&str> = c.split_whitespace().collect();
            let has = |class: &str| !want.is_empty() && want.iter().all(|w| class.split_whitespace().any(|z| z == *w));
            (below().inspect(|_| looked += 1).filter(|&x| d.doc.attr(x, "class").is_some_and(has)).collect(), looked)
        }
    };
    it.steps += looked as u64 / 8;
    found
}

/// The elements of list `i`, for the engine.
fn renew(it: &mut Interp, i: u64) -> Result<Vec<Value>, Ctl> {
    let i = i as usize;
    let Some((n, what, _)) = dom(it).lists.all.get(i).cloned() else { return Ok(Vec::new()) };
    let found = find_all(it, n, &what);
    let v = found.into_iter().map(|n| wrap(it, n)).collect::<Result<Vec<_>, _>>()?;
    dom(it).lists.ready.push(i);
    Ok(v)
}

/// Let go of the elements of the lists if the document changed.
fn outdate(it: &mut Interp) {
    let l = &mut dom(it).lists;
    if !core::mem::take(&mut l.old) {
        return;
    }
    let ready: Vec<(usize, ObjId)> = core::mem::take(&mut l.ready).into_iter().map(|i| (i, l.all[i].2)).collect();
    for (i, o) in ready {
        it.obj_mut(o).kind = Kind::Stale(i as u64);
    }
}

fn is_el(d: &Dom, n: NodeId) -> bool {
    matches!(d.doc.nodes[n].data, NodeData::Element { .. })
}

fn attrs_mut(d: &mut Dom, n: NodeId) -> Option<&mut Vec<Attr>> {
    match &mut d.doc.nodes[n].data {
        NodeData::Element { attrs, .. } => Some(attrs),
        _ => None,
    }
}

/// How an attribute of `n` is written: the names in SVG have capital letters, others do not.
fn attr_key(d: &Dom, n: NodeId, name: &str) -> String {
    if !name.bytes().any(|c| c.is_ascii_uppercase()) || d.doc.attr(n, name).is_some() || space(d, n) != HTML {
        return String::from(name);
    }
    name.to_ascii_lowercase()
}

fn set_attr(d: &mut Dom, n: NodeId, name: &str, value: &str) {
    let name = attr_key(d, n, name);
    let Some(attrs) = attrs_mut(d, n) else { return };
    let old = match attrs.iter_mut().find(|a| a.name == name) {
        Some(a) => Some(core::mem::replace(&mut a.value, String::from(value))),
        None => {
            attrs.push(Attr { name: name.clone(), value: String::from(value) });
            None
        }
    };
    d.dirty |= old.as_deref() != Some(value);
    note(d, || Change::Attr(n, name, old));
}

fn remove_attr(d: &mut Dom, n: NodeId, name: &str) {
    let name = attr_key(d, n, name);
    let Some(attrs) = attrs_mut(d, n) else { return };
    let Some(i) = attrs.iter().position(|a| a.name == name) else { return };
    let old = attrs.remove(i);
    d.dirty = true;
    note(d, || Change::Attr(n, name, Some(old.value)));
}

fn get_attr(d: &Dom, n: NodeId, name: &str) -> Option<String> {
    d.doc.attr(n, &attr_key(d, n, name)).map(String::from)
}

/// The parent, or for a shadow tree the element it belongs to.
fn above(d: &Dom, n: NodeId) -> Option<NodeId> {
    d.doc.nodes[n].parent.or_else(|| d.hosts.get(&n).copied())
}

/// Whether a node is in the page, maybe in a shadow tree.
fn is_connected(d: &Dom, mut n: NodeId) -> bool {
    while let Some(p) = above(d, n) {
        n = p;
    }
    n == 0
}

/// Take a node out of the tree.
fn unlink(d: &mut Dom, c: NodeId) {
    let Some(p) = d.doc.nodes[c].parent else { return };
    let (prev, next) = (d.doc.nodes[c].prev_sibling, d.doc.nodes[c].next_sibling);
    d.doc.detach(c);
    d.dirty = true;
    note(d, || Change::Children { target: p, added: Vec::new(), removed: vec![c], prev, next });
}

fn check_nodes(it: &mut Interp) -> Result<(), Ctl> {
    if dom(it).doc.nodes.len() >= MAX_NODES {
        return Err(it.range_error("too many DOM nodes"));
    }
    Ok(())
}

/// Account for `new` bytes of text in place of `old`.
fn room(it: &mut Interp, new: usize, old: usize) -> Result<(), Ctl> {
    let d = dom(it);
    let sum = d.text.saturating_sub(old).saturating_add(new);
    if sum > MAX_TEXT && new > old {
        return Err(it.range_error("too much text in the page"));
    }
    d.text = sum;
    Ok(())
}

fn text_size(data: &NodeData) -> usize {
    match data {
        NodeData::Text(t) | NodeData::Comment(t) | NodeData::Doctype(t) => t.len(),
        NodeData::Element { name, attrs } => name.len() + attrs.iter().map(|a| a.name.len() + a.value.len()).sum::<usize>(),
        NodeData::Document => 0,
    }
}

/// Create a node with text.
fn create(it: &mut Interp, data: NodeData) -> Result<NodeId, Ctl> {
    check_nodes(it)?;
    room(it, text_size(&data), 0)?;
    Ok(dom(it).doc.create(data))
}

/// Set an attribute for a script.
fn write_attr(it: &mut Interp, n: NodeId, name: &str, value: &str) -> Result<(), Ctl> {
    let old = get_attr(dom(it), n, name).map_or(0, |v| name.len() + v.len());
    room(it, name.len() + value.len(), old)?;
    set_attr(dom(it), n, name, value);
    Ok(())
}

/// Insert `c` (or the children of a fragment) into `p` before `before` (or at the end).
fn insert(it: &mut Interp, p: NodeId, c: NodeId, before: Option<NodeId>) -> Result<(), Ctl> {
    let d = dom(it);
    let kids = match d.doc.nodes[c].data {
        NodeData::Document if c != 0 => d.doc.children(c).collect(),
        _ => vec![c],
    };
    insert_all(it, p, &kids, before)
}

fn insert_all(it: &mut Interp, p: NodeId, nodes: &[NodeId], before: Option<NodeId>) -> Result<(), Ctl> {
    let d = dom(it);
    if !matches!(d.doc.nodes[p].data, NodeData::Element { .. } | NodeData::Document) {
        return Err(dom_error(it, "HierarchyRequestError", "this node cannot have children"));
    }
    let set: BTreeSet<NodeId> = nodes.iter().copied().collect();
    // `p` and its ancestors cannot go into `p`; one walk finds them all. Nodes
    // without children, the usual case, are no ancestors.
    let mut up = Some(p).filter(|p| set.contains(p) || nodes.iter().any(|&c| d.doc.nodes[c].first_child.is_some()));
    let mut depth = 0;
    while let Some(x) = up {
        depth += 1;
        if set.contains(&x) {
            return Err(dom_error(it, "HierarchyRequestError", "the new child contains the parent"));
        }
        up = d.doc.nodes[x].parent;
    }
    if set.contains(&0) {
        return Err(dom_error(it, "HierarchyRequestError", "a document cannot be inserted"));
    }
    let mut before = before;
    if let Some(b) = before {
        if d.doc.nodes[b].parent != Some(p) {
            return Err(dom_error(it, "NotFoundError", "the node before which to insert is not a child of this node"));
        }
        // A node put before itself stays: go by the next one that is not moved.
        while let Some(b) = before.filter(|b| set.contains(b)) {
            before = d.doc.nodes[b].next_sibling;
        }
    }
    for &c in nodes {
        unlink(d, c);
        match before {
            Some(b) => d.doc.insert_before(p, c, b),
            None => d.doc.append(p, c),
        }
    }
    d.dirty = true;
    if let Some(&first) = nodes.first() {
        let prev = d.doc.nodes[first].prev_sibling;
        note(d, || Change::Children { target: p, added: nodes.to_vec(), removed: Vec::new(), prev, next: before });
    }
    it.steps += depth / 8;
    react(it)?;
    for &c in nodes {
        start_scripts(it, c)?;
    }
    Ok(())
}

fn is_script(doc: &Document, n: NodeId) -> bool {
    doc.is_classic_script(n) || doc.is_module_script(n)
}

/// Run or ask for the scripts in a subtree, if a script put it into the page.
fn start_scripts(it: &mut Interp, root: NodeId) -> Result<(), Ctl> {
    let d = dom(it);
    let new: Vec<NodeId> = d.doc.descendants(root).filter(|&n| d.doc.is_element(n, "script") && !d.started.contains(&n) && is_script(&d.doc, n)).collect();
    for s in new {
        let d = dom(it);
        // An earlier one may have run or moved it. An empty one can still be filled.
        if d.started.contains(&s) || !is_connected(d, s) {
            continue;
        }
        if d.doc.is_module_script(s) {
            if d.doc.attr(s, "src").is_some() || !d.doc.text_content(s).is_empty() {
                d.started.insert(s);
                load::add_root(it, s, false);
            }
            continue;
        }
        if let Some(src) = d.doc.attr(s, "src").map(|u| String::from(u.trim())) {
            d.started.insert(s);
            let in_order = d.in_order.contains(&s);
            d.wanted.push(Wanted { node: s, src, in_order });
            continue;
        }
        let code = d.doc.text_content(s);
        if code.is_empty() {
            continue;
        }
        d.started.insert(s);
        let outer = d.current_script.replace(s);
        let r = it.eval(&code);
        dom(it).current_script = outer;
        match r {
            Err(Ctl::Throw(e)) => it.report(&e),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    Ok(())
}

/// The subtree of `root` in document order, each node with the place of its
/// parent in the list.
fn subtree(doc: &Document, root: NodeId, deep: bool) -> Vec<(NodeData, usize)> {
    let mut out = Vec::new();
    let mut todo = vec![(root, 0)];
    while let Some((n, parent)) = todo.pop() {
        let at = out.len();
        out.push((doc.nodes[n].data.clone(), parent));
        if deep && at < MAX_NODES {
            let from = todo.len();
            todo.extend(doc.children(n).map(|c| (c, at)));
            todo[from..].reverse();
        }
    }
    out
}

/// Make detached nodes of the page from a [`subtree`], as many as may be; the root.
fn plant(d: &mut Dom, list: Vec<(NodeData, usize)>) -> NodeId {
    let first = d.doc.nodes.len();
    for (i, (data, parent)) in list.into_iter().enumerate() {
        if i > 0 && d.doc.nodes.len() >= MAX_NODES {
            break;
        }
        let n = d.doc.create(data);
        if i > 0 {
            d.doc.append(first + parent, n);
        }
    }
    first
}

/// Parse HTML as it would be inside element `n`, into detached nodes.
fn parse_fragment(d: &mut Dom, n: NodeId, html: &str) -> Vec<NodeId> {
    let mut tag = d.doc.tag(n).unwrap_or("template");
    if matches!(tag, "textarea" | "title" | "style" | "script" | "xmp" | "iframe" | "noembed" | "noframes") && !html.is_empty() {
        return vec![d.doc.create(NodeData::Text(String::from(html)))];
    }
    if tag == "template" {
        // Anything may stand in a template: the first tag tells what is meant.
        let first = html.trim_start().get(1..).unwrap_or("").split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("").to_ascii_lowercase();
        tag = match first.as_str() {
            "tr" => "tbody",
            "td" | "th" => "tr",
            "tbody" | "thead" | "tfoot" | "caption" | "colgroup" => "table",
            "col" => "colgroup",
            _ => "div",
        };
    }
    // Table parts are dropped by the parser unless they are inside a table.
    let (open, inside) = match tag {
        "table" => ("<table>", "table"),
        "tbody" | "thead" | "tfoot" => ("<table><tbody>", "tbody"),
        "tr" => ("<table><tbody><tr>", "tr"),
        "colgroup" => ("<table><colgroup>", "colgroup"),
        "select" => ("<select>", "select"),
        _ => ("", "body"),
    };
    let limits = Limits { max_nodes: (MAX_NODES - d.doc.nodes.len().min(MAX_NODES)).max(1), ..Limits::default() };
    let frag = crate::parse_html(&format!("<body>{open}{html}"), &limits);
    let Some(body) = frag.find(inside) else { return Vec::new() };
    let from = d.doc.nodes.len();
    let kids: Vec<NodeId> = frag.children(body).map(|k| plant(d, subtree(&frag, k, true))).collect();
    // Scripts that come as text do not run.
    for s in from..d.doc.nodes.len() {
        if d.doc.is_element(s, "script") {
            d.started.insert(s);
        }
    }
    kids
}

/// Put new nodes in the place of the children of `n`.
fn refill(d: &mut Dom, n: NodeId, new: Vec<NodeId>) {
    let old: Vec<NodeId> = d.doc.children(n).collect();
    old.iter().for_each(|&c| d.doc.detach(c));
    new.iter().for_each(|&c| d.doc.append(n, c));
    d.dirty = true;
    if !(old.is_empty() && new.is_empty()) {
        note(d, || Change::Children { target: n, added: new, removed: old, prev: None, next: None });
    }
}

/// Where the children of `n` are: those of a template may have moved.
fn inside(d: &Dom, n: NodeId) -> NodeId {
    d.contents.get(&n).copied().unwrap_or(n)
}

fn set_children_html(it: &mut Interp, n: NodeId, html: &str) -> Result<(), Ctl> {
    check_nodes(it)?;
    room(it, html.len(), 0)?;
    let d = dom(it);
    let kids = parse_fragment(d, n, html);
    let n = inside(d, n);
    refill(d, n, kids);
    react(it)
}

fn set_text(it: &mut Interp, n: NodeId, text: &str) -> Result<(), Ctl> {
    check_nodes(it)?;
    let old = match &dom(it).doc.nodes[n].data {
        NodeData::Text(t) | NodeData::Comment(t) => t.len(),
        _ => 0,
    };
    room(it, text.len(), old)?;
    let d = dom(it);
    match &mut d.doc.nodes[n].data {
        NodeData::Text(t) | NodeData::Comment(t) => {
            if t == text {
                return Ok(());
            }
            let old = core::mem::replace(t, String::from(text));
            d.dirty = true;
            note(d, || Change::Text(n, old));
        }
        _ => {
            let new = if text.is_empty() { Vec::new() } else { vec![d.doc.create(NodeData::Text(String::from(text)))] };
            refill(d, n, new);
        }
    }
    react(it)
}

/// Nodes from the arguments of `append` and the like; others become text.
fn node_args(it: &mut Interp, a: &[Value]) -> Result<Vec<NodeId>, Ctl> {
    let mut out: Vec<NodeId> = Vec::new();
    for x in a {
        match opt_node(it, x) {
            Some(c) if c != 0 && matches!(dom(it).doc.nodes[c].data, NodeData::Document) => out.extend(dom(it).doc.children(c)),
            Some(c) => out.push(c),
            None => {
                let t = it.to_string(x)?;
                out.push(create(it, NodeData::Text(t.to_string()))?);
            }
        }
    }
    it.steps += out.len() as u64;
    Ok(out)
}

impl selector::State for Dom {
    fn is_checked(&self, n: NodeId) -> bool {
        match self.doc.tag(n) {
            Some("option") => {
                let mut up = self.doc.nodes[n].parent;
                while let Some(p) = up.filter(|&p| !self.doc.is_element(p, "select")) {
                    up = self.doc.nodes[p].parent;
                }
                // What was chosen is known by its value.
                match up.and_then(|p| self.controls.get(&p)).and_then(|c| c.value.as_ref()) {
                    Some(v) => get_attr(self, n, "value").unwrap_or_else(|| crate::dom::collapse_ws(&self.doc.text_content(n))) == *v,
                    None => self.doc.attr(n, "selected").is_some(),
                }
            }
            _ => is_checked(self, n),
        }
    }
    fn focus(&self) -> Option<NodeId> {
        self.focus
    }
}

fn parse_selectors(it: &mut Interp, s: &str) -> Result<Vec<Selector>, Ctl> {
    let toks = crate::css::tokenizer::tokenize(s);
    selector::parse_list(&toks, 32).ok_or_else(|| dom_error(it, "SyntaxError", &format!("'{s}' is not a valid selector")))
}

/// Elements under `root` (not `root` itself) matching `sel`, in document order.
fn select(it: &mut Interp, root: NodeId, sel: &str, first: bool) -> Result<Vec<NodeId>, Ctl> {
    let sels = parse_selectors(it, sel)?;
    let d = dom(it);
    let mut ctx = MatchCtx::new(&d.doc);
    ctx.state = Some(&*d);
    ctx.scope = Some(root);
    let mut out = Vec::new();
    for n in d.doc.descendants(root).skip(1) {
        if is_el(d, n) && sels.iter().any(|s| selector::matches(&ctx, s, n)) {
            out.push(n);
            if first {
                break;
            }
        }
    }
    Ok(out)
}

fn el_matches(it: &mut Interp, n: NodeId, sel: &str) -> Result<bool, Ctl> {
    let sels = parse_selectors(it, sel)?;
    let d = dom(it);
    let mut ctx = MatchCtx::new(&d.doc);
    ctx.state = Some(&*d);
    ctx.scope = Some(n);
    Ok(sels.iter().any(|s| selector::matches(&ctx, s, n)))
}

// ---- events --------------------------------------------------------------------------

/// Kinds of event that stay at their target.
fn bubbles(kind: &str) -> bool {
    !matches!(
        kind,
        "focus"
            | "blur"
            | "load"
            | "unload"
            | "error"
            | "abort"
            | "mouseenter"
            | "mouseleave"
            | "pointerenter"
            | "pointerleave"
            | "scroll"
            | "toggle"
            | "invalid"
            | "readystatechange"
            | "resize"
            | "pageshow"
            | "pagehide"
    )
}

/// Kinds whose `on...` attribute on `<body>` belongs to the window.
fn is_window_kind(kind: &str) -> bool {
    matches!(
        kind,
        "load"
            | "unload"
            | "beforeunload"
            | "resize"
            | "scroll"
            | "error"
            | "focus"
            | "blur"
            | "hashchange"
            | "popstate"
            | "storage"
            | "message"
            | "online"
            | "offline"
            | "pageshow"
            | "pagehide"
    )
}

fn target_value(it: &mut Interp, t: NodeId) -> Res {
    if t == WINDOW { Ok(Value::Obj(it.global)) } else { wrap(it, t) }
}

/// Call one listener. From outside a script, garbage may be collected meanwhile.
fn call_listener(it: &mut Interp, f: &Value, this: Value, ev: Value, outside: bool) -> Res {
    let (f, this) = if it.is_callable(f) { (f.clone(), this) } else { (it.get(f, "handleEvent")?, f.clone()) };
    if !outside {
        return it.call(&f, this, vec![ev]);
    }
    it.call_from_host(&f, this, vec![ev]).map_err(Ctl::Throw)
}

/// The `on<kind>` handler of a target: a property, or else an attribute.
fn handler(it: &mut Interp, t: NodeId, kind: &str) -> Res {
    let prop = format!("on{kind}");
    let on = target_value(it, t)?;
    let f = it.get(&on, &prop)?;
    let d = dom(it);
    let body = d.doc.body();
    if !matches!(f, Value::Undefined) || Some(t) == body && is_window_kind(kind) {
        return Ok(f);
    }
    let holder = if t != WINDOW {
        t
    } else if let Some(b) = body.filter(|_| is_window_kind(kind)) {
        b
    } else {
        return Ok(Value::Undefined);
    };
    let Some(code) = get_attr(d, holder, &prop) else { return Ok(Value::Undefined) };
    let key = (holder, prop);
    if let Some((c, f)) = d.handlers.get(&key)
        && *c == code
    {
        return Ok(f.clone());
    }
    let f = it.eval(&format!("(function (event) {{\n{code}\n}})"))?;
    dom(it).handlers.insert(key, (code, f.clone()));
    Ok(f)
}

/// Send event object `ev` through the tree; whether a listener cancelled it.
/// An error in one listener goes to the console and does not stop the others.
fn send(it: &mut Interp, target: NodeId, ev: ObjId, outside: bool) -> Result<bool, Ctl> {
    let event = Value::Obj(ev);
    if dom(it).flows.iter().any(|f| f.event == ev) {
        return Err(dom_error(it, "InvalidStateError", "the event is already being dispatched"));
    }
    let kind = it.get(&event, "type")?;
    let kind = it.to_string(&kind)?.to_string();
    let up = it.get(&event, "bubbles")?.truthy();
    let d = dom(it);
    let mut path = Vec::new();
    if target != WINDOW {
        let mut cur = Some(target);
        while let Some(c) = cur {
            path.push(c);
            cur = above(d, c);
        }
    }
    // As in browsers the window does not hear that images were loaded.
    if target == WINDOW || kind != "load" && path.last() == Some(&0) {
        path.push(WINDOW);
    }
    d.flows.push(Flow { event: ev, stop: false, stop_now: false, passive: false });
    let kept = it.roots.len();
    let r = walk(it, target, &path, &kind, &event, up, outside);
    it.roots.truncate(kept);
    dom(it).flows.retain(|f| f.event != ev);
    r?;
    it.set(&event, "currentTarget", Value::Null)?;
    it.set(&event, "eventPhase", Value::Num(0.0))?;
    Ok(it.get(&event, "defaultPrevented")?.truthy())
}

fn walk(it: &mut Interp, target: NodeId, path: &[NodeId], kind: &str, event: &Value, up: bool, outside: bool) -> Result<(), Ctl> {
    let t = target_value(it, target)?;
    it.set(event, "target", t)?;
    // Down to the target, then up again; the target itself hears both.
    let down = path.iter().rev().map(|&n| (n, true));
    let back = path.iter().filter(|&&n| up || n == target).map(|&n| (n, false));
    for (cur, capture) in down.chain(back) {
        let list: Vec<(u64, Value)> =
            dom(it).listeners.iter().filter(|l| l.target == cur && l.capture == capture && l.kind == kind).map(|l| (l.id, l.f.clone())).collect();
        let h = if capture {
            Value::Undefined
        } else {
            match handler(it, cur, kind) {
                Ok(h) => h,
                Err(Ctl::Throw(e)) => {
                    it.report(&e);
                    Value::Undefined
                }
                Err(e) => return Err(e),
            }
        };
        if list.is_empty() && !it.is_callable(&h) {
            continue;
        }
        let this = target_value(it, cur)?;
        it.set(event, "currentTarget", this.clone())?;
        it.set(
            event,
            "eventPhase",
            Value::Num(if cur == target {
                2.0
            } else if capture {
                1.0
            } else {
                3.0
            }),
        )?;
        let kept = it.roots.len();
        it.roots.extend(list.iter().map(|l| l.1.clone()));
        it.roots.push(h.clone());
        let all = list.into_iter().map(|(id, f)| (Some(id), f)).chain(it.is_callable(&h).then_some((None, h)));
        for (id, f) in all {
            let d = dom(it);
            let mut passive = false;
            if let Some(id) = id {
                // One that ran before may have removed it.
                let Some(i) = d.listeners.iter().position(|l| l.id == id) else { continue };
                passive = d.listeners[i].passive;
                if d.listeners[i].once {
                    d.listeners.remove(i);
                }
            }
            if let Some(f) = d.flows.last_mut() {
                f.passive = passive;
            }
            match call_listener(it, &f, this.clone(), event.clone(), outside) {
                Ok(v) if id.is_none() && matches!(v, Value::Bool(false)) => cancel(it, event)?,
                Ok(_) => {}
                Err(Ctl::Throw(e)) => it.report(&e),
                Err(e) => return Err(e),
            }
            let d = dom(it);
            if let Some(f) = d.flows.last_mut() {
                f.passive = false;
                if f.stop_now {
                    return Ok(());
                }
            }
        }
        it.roots.truncate(kept);
        if dom(it).flows.last().is_some_and(|f| f.stop) {
            break;
        }
    }
    Ok(())
}

fn cancel(it: &mut Interp, event: &Value) -> Result<(), Ctl> {
    let passive = dom(it).flows.iter().any(|f| Some(f.event) == event.as_obj() && f.passive);
    if !passive && it.get(event, "cancelable")?.truthy() {
        it.set(event, "defaultPrevented", Value::Bool(true))?;
    }
    Ok(())
}

fn make_event(it: &mut Interp, kind: &str, extra: &[(&str, Value)], trusted: bool) -> Result<ObjId, Ctl> {
    let p = dom(it).protos;
    let proto = match kind {
        "click" | "dblclick" | "auxclick" | "contextmenu" => p.mouse_event,
        k if k.starts_with("mouse") || k.starts_with("pointer") => p.mouse_event,
        k if k.starts_with("key") => p.key_event,
        "input" | "beforeinput" => p.input_event,
        "focus" | "blur" | "focusin" | "focusout" => p.focus_event,
        k if k.starts_with("animation") => p.animation_event,
        k if k.starts_with("transition") => p.transition_event,
        _ => p.event,
    };
    let e = it.alloc(Kind::Ordinary, Some(proto))?;
    let now = it.now() - dom(it).began_ms;
    for (k, v) in [
        ("type", Value::str(kind)),
        ("target", Value::Null),
        ("currentTarget", Value::Null),
        ("eventPhase", Value::Num(0.0)),
        ("bubbles", Value::Bool(bubbles(kind))),
        ("cancelable", Value::Bool(!matches!(kind, "input" | "change" | "load" | "DOMContentLoaded" | "scroll" | "focus" | "blur" | "resize"))),
        ("defaultPrevented", Value::Bool(false)),
        ("isTrusted", Value::Bool(trusted)),
        ("timeStamp", Value::Num(now)),
    ] {
        it.put(e, k, v);
    }
    extra.iter().for_each(|(k, v)| it.put(e, k, v.clone()));
    Ok(e)
}

/// Make an event and send it from inside a script.
fn emit(it: &mut Interp, target: NodeId, kind: &str) -> Result<bool, Ctl> {
    let ev = make_event(it, kind, &[], false)?;
    send(it, target, ev, false)
}

/// `element.click()`: the event, and what the browser would do after it.
fn click(it: &mut Interp, n: NodeId) -> Result<(), Ctl> {
    let d = dom(it);
    if get_attr(d, n, "disabled").is_some() {
        return Ok(());
    }
    let kind = get_attr(d, n, "type").unwrap_or_default().to_ascii_lowercase();
    let tag = d.doc.tag(n).unwrap_or("").to_string();
    let toggles = tag == "input" && matches!(kind.as_str(), "checkbox" | "radio");
    // The box changes before the listeners see it, and back if one cancels.
    let was = is_checked(d, n);
    if toggles {
        check(d, n, kind == "radio" || !was, true);
    }
    if emit(it, n, "click")? {
        if toggles {
            check(dom(it), n, was, true);
        }
        return Ok(());
    }
    if toggles {
        if is_checked(dom(it), n) != was {
            emit(it, n, "input")?;
            emit(it, n, "change")?;
        }
        return Ok(());
    }
    let d = dom(it);
    let mut up = Some(n);
    while let Some(x) = up {
        if d.doc.is_element(x, "a")
            && let Some(href) = get_attr(d, x, "href")
        {
            (d.navigate, d.going) = (Some(href), Going::Push);
            return Ok(());
        }
        up = d.doc.nodes[x].parent;
    }
    if (tag == "button" && !matches!(kind.as_str(), "button" | "reset") || tag == "input" && matches!(kind.as_str(), "submit" | "image"))
        && let Some(f) = form_of(d, n)
    {
        let by = wrap(it, n)?;
        let ev = make_event(it, "submit", &[("submitter", by)], false)?;
        if !send(it, f, ev, false)? {
            submit(dom(it), f, Some(n));
        }
    }
    Ok(())
}

fn submit(d: &mut Dom, form: NodeId, by: Option<NodeId>) {
    if !d.submits.iter().any(|s| s.0 == form) {
        d.submits.push((form, by));
    }
}

/// The form a control belongs to.
fn form_of(d: &Dom, n: NodeId) -> Option<NodeId> {
    if let Some(id) = get_attr(d, n, "form") {
        return d.doc.descendants(0).find(|&x| d.doc.is_element(x, "form") && d.doc.attr(x, "id") == Some(&id));
    }
    let mut up = d.doc.nodes[n].parent;
    while let Some(x) = up {
        if d.doc.is_element(x, "form") {
            return Some(x);
        }
        up = d.doc.nodes[x].parent;
    }
    None
}

fn is_checked(d: &Dom, n: NodeId) -> bool {
    d.controls.get(&n).and_then(|c| c.checked).unwrap_or_else(|| get_attr(d, n, "checked").is_some())
}

/// Set a check mark; of radio buttons with one name only one stays checked.
fn check(d: &mut Dom, n: NodeId, on: bool, by_script: bool) {
    let mut change = vec![(n, on)];
    if on
        && get_attr(d, n, "type").is_some_and(|t| t.eq_ignore_ascii_case("radio"))
        && let Some(name) = get_attr(d, n, "name").filter(|s| !s.is_empty())
    {
        let form = form_of(d, n);
        let others = d.doc.descendants(0).filter(|&x| x != n && d.doc.is_element(x, "input") && d.doc.attr(x, "name") == Some(&name));
        change.extend(
            others
                .filter(|&x| is_checked(d, x) && get_attr(d, x, "type").is_some_and(|t| t.eq_ignore_ascii_case("radio")) && form_of(d, x) == form)
                .map(|x| (x, false)),
        );
    }
    for (x, on) in change {
        let c = d.controls.entry(x).or_default();
        c.checked = Some(on);
        c.checked_by_script = by_script;
    }
    d.dirty |= by_script;
}

pub struct ScriptHost {
    pub it: Interp,
}

fn def(it: &mut Interp, on: ObjId, name: &str, len: usize, f: NativeFn) {
    it.method(on, name, len, f);
}

fn acc(it: &mut Interp, on: ObjId, name: &str, get: NativeFn, set: Option<NativeFn>) {
    it.accessor(on, name, get, set);
}

impl ScriptHost {
    pub fn new(doc: Document, url: &str, viewport: (i32, i32), now_ms: f64) -> ScriptHost {
        let mut it = Interp::new();
        it.now_ms = now_ms;
        let modules = load::Modules::default();
        it.resolve_url = modules.resolver();
        let op = it.protos.object;
        let mk = |it: &mut Interp, p: ObjId| it.alloc(Kind::Ordinary, Some(p)).expect("startup");
        let target = mk(&mut it, op);
        let node = mk(&mut it, target);
        let element = mk(&mut it, node);
        let text = mk(&mut it, node);
        let comment = mk(&mut it, node);
        let document = mk(&mut it, node);
        let fragment = mk(&mut it, node);
        let ap = it.protos.array;
        let node_list = mk(&mut it, ap);
        it.renew = Some(renew);
        it.host = Some(Box::new(Dom {
            doc,
            url: String::from(url),
            viewport,
            scroll: (0, 0),
            wrappers: BTreeMap::new(),
            listeners: Vec::new(),
            next_listener: 0,
            flows: Vec::new(),
            handlers: BTreeMap::new(),
            text: 0,
            dirty: false,
            alerts: Vec::new(),
            navigate: None,
            going: Going::Push,
            cookies: None,
            random: None,
            local: None,
            storage: Default::default(),
            controls: BTreeMap::new(),
            rects: BTreeMap::new(),
            boxes: BTreeMap::new(),
            box_scrolls: BTreeMap::new(),
            spaces: BTreeMap::new(),
            kinds: BTreeMap::new(),
            phases: [0.0; 6],
            contents: BTreeMap::new(),
            started: BTreeSet::new(),
            wanted: Vec::new(),
            in_order: BTreeSet::new(),
            modules,
            current_script: None,
            written: None,
            ready: "loading",
            focus: None,
            focus_asked: None,
            scroll_asked: None,
            submits: Vec::new(),
            requests: Vec::new(),
            aborted: Vec::new(),
            next_request: 0,
            watching: false,
            changes: Vec::new(),
            lists: Lists::default(),
            looking: false,
            shadows: BTreeMap::new(),
            hosts: BTreeMap::new(),
            adopted: BTreeMap::new(),
            sheets: BTreeSet::new(),
            computed: None,
            canvas: None,
            entries: (vec![String::from(url)], 0),
            entered: None,
            travel: None,
            hooks: Hooks::default(),
            began_ms: now_ms,
            protos: Protos { node, element, text, comment, document, fragment, node_list, ..Protos::default() },
        }));
        install_events(&mut it, target);
        install_node(&mut it, node);
        install_element(&mut it, element);
        for p in [element, document, fragment] {
            install_parent(&mut it, p);
        }
        install_document(&mut it, document);
        install_window(&mut it);
        let g = it.global;
        let docv = wrap(&mut it, 0).expect("startup");
        it.define(g, "document", docv);
        let h = it.new_object().expect("startup");
        install_helpers(&mut it, h);
        for (k, p) in [
            ("EventTarget", target),
            ("Node", node),
            ("Element", element),
            ("Text", text),
            ("Comment", comment),
            ("Document", document),
            ("DocumentFragment", fragment),
            ("NodeList", node_list),
        ] {
            it.put(h, k, Value::Obj(p));
        }
        for (name, src) in [
            ("page", include_str!("page.js")),
            ("time", include_str!("time.js")),
            ("tree", include_str!("tree.js")),
            ("stream", include_str!("stream.js")),
            ("net", include_str!("net.js")),
            ("canvas", include_str!("canvas.js")),
        ] {
            let made = match it.run_library(src, name, Value::Obj(h)) {
                Ok(v) => v,
                Err(Ctl::Throw(e)) => {
                    it.report(&e);
                    continue;
                }
                Err(Ctl::Halt(m)) => {
                    it.console.push(format!("error: {m}"));
                    continue;
                }
            };
            let mut part = |name: &str| it.get(&made, name).unwrap_or(Value::Undefined);
            match name {
                "page" => {
                    let mut proto = |name| part(name).as_obj().unwrap_or(op);
                    let (event, mouse_event, key_event) = (proto("Event"), proto("MouseEvent"), proto("KeyboardEvent"));
                    let (input_event, focus_event, dom_exception) = (proto("InputEvent"), proto("FocusEvent"), proto("DOMException"));
                    let (doctype, html, svg, unknown) = (proto("doctype"), proto("html"), proto("svg"), proto("unknown"));
                    let (animation_event, transition_event) = (proto("AnimationEvent"), proto("TransitionEvent"));
                    let (go, go_hash, import_map) = (part("go"), part("goHash"), part("importMap"));
                    let kinds = part("kinds");
                    let mut all = BTreeMap::new();
                    let count = it.get(&kinds, "length").ok().and_then(|n| n.as_num()).unwrap_or(0.0) as usize;
                    for i in (0..count).step_by(2) {
                        let mut at = |i: usize| it.get(&kinds, &i.to_string()).unwrap_or_default();
                        if let (Value::Str(name), Value::Obj(p)) = (at(i), at(i + 1)) {
                            all.insert(name.to_string(), p);
                        }
                    }
                    let d = dom(&mut it);
                    d.kinds = all;
                    d.protos = Protos {
                        doctype,
                        html,
                        svg,
                        unknown,
                        event,
                        mouse_event,
                        key_event,
                        input_event,
                        focus_event,
                        animation_event,
                        transition_event,
                        dom_exception,
                        ..d.protos
                    };
                    (d.hooks.go, d.hooks.go_hash, d.hooks.import_map) = (go, go_hash, import_map);
                }
                "tree" => {
                    let (changed, looked, plant) = (part("changed"), part("looked"), part("plant"));
                    let d = dom(&mut it);
                    (d.hooks.changed, d.hooks.looked, d.hooks.plant) = (changed, looked, plant);
                }
                "net" => {
                    let answer = part("answer");
                    dom(&mut it).hooks.answer = answer;
                }
                _ => {}
            }
        }
        dom(&mut it).dirty = false;
        ScriptHost { it }
    }

    pub fn dom(&mut self) -> &mut Dom {
        dom(&mut self.it)
    }

    pub fn doc(&self) -> &Document {
        let host: &dyn core::any::Any = &**self.it.host.as_ref().expect("DOM host");
        &host.downcast_ref::<Dom>().expect("DOM host").doc
    }

    /// Run source as one task (a script or code from the embedding program).
    pub fn run_task(&mut self, code: &str) {
        self.it.steps = 0;
        if let Err(e) = self.it.run(code) {
            self.it.report(&e);
        }
    }

    fn fire(&mut self, target: NodeId, kind: &str) {
        self.dispatch(target, kind, None);
    }

    /// Dispatch an event of `kind` at `target`: down from the window, at the
    /// target, and up again if this kind bubbles. Returns true if a listener
    /// called preventDefault().
    pub fn dispatch(&mut self, target: NodeId, kind: &str, extra: Option<&[(&str, Value)]>) -> bool {
        self.it.steps = 0;
        if target != WINDOW && target >= self.doc().nodes.len() {
            return false;
        }
        match kind {
            "focus" => self.dom().focus = Some(target),
            "blur" => self.dom().focus = None,
            _ => {}
        }
        let r = make_event(&mut self.it, kind, extra.unwrap_or(&[]), true).and_then(|e| send(&mut self.it, target, e, true));
        match r {
            Ok(cancelled) => return cancelled,
            Err(Ctl::Throw(e)) => self.it.report(&e),
            Err(Ctl::Halt(m)) => self.it.console.push(format!("error: {m}")),
        }
        false
    }

    /// Tell scripts that the window has a new size.
    pub fn resized(&mut self, viewport: (i32, i32)) {
        self.dom().viewport = viewport;
        self.fire(WINDOW, "resize");
    }

    /// Tell scripts how far the page is scrolled now.
    pub fn scrolled(&mut self, x: i32, y: i32) {
        self.dom().scroll = (x, y);
        self.dispatch(0, "scroll", Some(&[("bubbles", Value::Bool(true))]));
    }

    /// Where a script wants the page scrolled to.
    pub fn take_scroll(&mut self) -> Option<(i32, i32)> {
        self.dom().scroll_asked.take()
    }

    /// The element that scripts take for the one with the focus.
    pub fn focused(&mut self) -> Option<NodeId> {
        self.dom().focus
    }

    /// The element a script gave the focus, or `Some(None)` if it took it away.
    pub fn take_focus(&mut self) -> Option<Option<NodeId>> {
        self.dom().focus_asked.take()
    }

    /// The boxes that scripts scrolled, and how far.
    pub fn take_box_scrolls(&mut self) -> BTreeMap<NodeId, (f64, f64)> {
        core::mem::take(&mut self.dom().box_scrolls)
    }

    /// Forms that scripts want sent, each with the button that did it, if any.
    pub fn take_submits(&mut self) -> Vec<(NodeId, Option<NodeId>)> {
        core::mem::take(&mut self.dom().submits)
    }

    /// Where a script wants to go.
    pub fn take_navigate(&mut self) -> Option<(String, Going)> {
        let d = self.dom();
        let going = core::mem::take(&mut d.going);
        d.navigate.take().map(|u| (u, going))
    }

    /// Tell scripts what the user typed into a control (the document stays clean).
    pub fn set_value(&mut self, node: NodeId, value: &str) {
        let c = self.dom().controls.entry(node).or_default();
        c.value = Some(String::from(value));
        c.value_by_script = false;
    }

    /// Tell scripts that the user checked or unchecked a box (the document stays clean).
    pub fn set_checked(&mut self, node: NodeId, checked: bool) {
        check(self.dom(), node, checked, false);
    }

    /// The value a script gave a control since the user last changed it.
    pub fn value(&mut self, node: NodeId) -> Option<String> {
        self.dom().controls.get(&node).filter(|c| c.value_by_script).and_then(|c| c.value.clone())
    }

    /// The check mark a script gave a control since the user last changed it.
    pub fn checked(&mut self, node: NodeId) -> Option<bool> {
        self.dom().controls.get(&node).filter(|c| c.checked_by_script).and_then(|c| c.checked)
    }

    /// Whether any script listens for events of `kind` (so others need no dispatch).
    pub fn listens(&mut self, kind: &str) -> bool {
        let prop = format!("on{kind}");
        let window = self.it.global;
        let d = self.dom();
        if d.listeners.iter().any(|l| l.kind == kind)
            || d.doc.nodes.iter().any(|n| matches!(&n.data, NodeData::Element { attrs, .. } if attrs.iter().any(|a| a.name == prop)))
        {
            return true;
        }
        let objs: Vec<ObjId> = d.wrappers.values().copied().chain([window]).collect();
        let key = self.it.key_of(&prop);
        objs.into_iter().any(|o| self.it.obj(o).props.get(key).is_some_and(|p| !p.v.is_nullish()))
    }

    /// Run the timers that are due.
    pub fn tick(&mut self, now_ms: f64) {
        self.it.run_timers(now_ms, 64);
    }

    pub fn next_timer(&self) -> Option<f64> {
        self.it.next_timer_due()
    }

    /// Whether the document changed since the last call.
    pub fn take_dirty(&mut self) -> bool {
        core::mem::take(&mut self.dom().dirty)
    }

    pub fn take_console(&mut self) -> Vec<String> {
        core::mem::take(&mut self.it.console)
    }

    /// Free unreachable script objects (wrappers, listeners and timers stay).
    pub fn collect(&mut self) {
        self.it.collect();
    }
}

fn install_events(it: &mut Interp, p: ObjId) {
    let listen: NativeFn = |it, this, a, call| {
        let target = match &this {
            Value::Obj(g) if *g == it.global => WINDOW,
            v if v.is_nullish() => WINDOW,
            v => node_of(it, v)?,
        };
        let kind = it.to_string(&arg(&a, 0))?.to_string();
        let f = arg(&a, 1);
        let how = arg(&a, 2);
        let mut opt = |k: &str| if matches!(how, Value::Obj(_)) { it.get(&how, k).map(|v| v.truthy()) } else { Ok(false) };
        let (once, passive, capture) = (opt("once")?, opt("passive")?, opt("capture")? || matches!(how, Value::Bool(true)));
        if !matches!(f, Value::Obj(_)) {
            return if f.is_nullish() { Ok(Value::Undefined) } else { Err(it.type_error("the listener is not a function or an object")) };
        }
        let d = dom(it);
        let same = |l: &Listener| l.target == target && l.capture == capture && l.kind == kind && l.f.strict_eq(&f);
        if !matches!(call.data, Value::Bool(true)) {
            d.listeners.retain(|l| !same(l));
        } else if !d.listeners.iter().any(same) {
            if d.listeners.len() >= MAX_LISTENERS {
                return Err(it.range_error("too many event listeners"));
            }
            d.next_listener += 1;
            let id = d.next_listener;
            d.listeners.push(Listener { id, target, kind, f, capture, once, passive });
        }
        Ok(Value::Undefined)
    };
    for (name, add) in [("addEventListener", true), ("removeEventListener", false)] {
        let f = it.native(name, 2, listen, Value::Bool(add)).expect("startup");
        it.define(p, name, Value::Obj(f));
    }
    def(it, p, "dispatchEvent", 1, |it, this, a, _| {
        let target = match &this {
            Value::Obj(g) if *g == it.global => WINDOW,
            v if v.is_nullish() => WINDOW,
            v => node_of(it, v)?,
        };
        let e = arg(&a, 0);
        let is_event = match &e {
            Value::Obj(o) => {
                let p = dom(it).protos.event;
                let mut up = it.get_proto(*o)?;
                while let Some(x) = up.filter(|&x| x != p) {
                    up = it.get_proto(x)?;
                }
                up.map(|_| *o)
            }
            _ => None,
        };
        let Some(ev) = is_event else { return Err(it.type_error("parameter 1 is not of type 'Event'")) };
        Ok(Value::Bool(!send(it, target, ev, false)?))
    });
}

/// The name of an element as scripts see it: in capitals, unless it is of SVG or XML.
fn tag_name(d: &Dom, n: NodeId) -> String {
    let name = d.doc.tag(n).unwrap_or("");
    if space(d, n) == HTML { name.to_ascii_uppercase() } else { String::from(name) }
}

// ---- Node and Element ----------------------------------------------------------------

fn install_node(it: &mut Interp, p: ObjId) {
    acc(
        it,
        p,
        "nodeType",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(Value::Num(match dom(it).doc.nodes[n].data {
                NodeData::Element { .. } => 1.0,
                NodeData::Text(_) => 3.0,
                NodeData::Comment(_) => 8.0,
                NodeData::Document if n == 0 => 9.0,
                NodeData::Document => 11.0,
                NodeData::Doctype(_) => 10.0,
            }))
        },
        None,
    );
    acc(
        it,
        p,
        "nodeName",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(Value::str(&match &dom(it).doc.nodes[n].data {
                NodeData::Element { .. } => tag_name(dom(it), n),
                NodeData::Text(_) => String::from("#text"),
                NodeData::Comment(_) => String::from("#comment"),
                NodeData::Document => String::from(if n == 0 { "#document" } else { "#document-fragment" }),
                NodeData::Doctype(n) => n.clone(),
            }))
        },
        None,
    );
    acc(
        it,
        p,
        "textContent",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            let d = dom(it);
            Ok(match &d.doc.nodes[n].data {
                NodeData::Text(t) | NodeData::Comment(t) => Value::str(t),
                NodeData::Document if n == 0 => Value::Null,
                _ => Value::str(&d.doc.text_content(n)),
            })
        },
        Some(|it, this, a, _| {
            let n = node_of(it, &this)?;
            let v = arg(&a, 0);
            let t = if v.is_nullish() { String::new() } else { it.to_display_string(&v) };
            set_text(it, n, &t)?;
            Ok(Value::Undefined)
        }),
    );
    acc(
        it,
        p,
        "nodeValue",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(match &dom(it).doc.nodes[n].data {
                NodeData::Text(t) | NodeData::Comment(t) => Value::str(t),
                _ => Value::Null,
            })
        },
        Some(|it, this, a, _| {
            let n = node_of(it, &this)?;
            if matches!(dom(it).doc.nodes[n].data, NodeData::Text(_) | NodeData::Comment(_)) {
                let t = it.to_display_string(&arg(&a, 0));
                set_text(it, n, &t)?;
            }
            Ok(Value::Undefined)
        }),
    );
    macro_rules! rel {
        ($name:expr, $f:expr) => {
            acc(
                it,
                p,
                $name,
                |it, this, _, _| {
                    let n = node_of(it, &this)?;
                    let f: fn(&Dom, NodeId) -> Option<NodeId> = $f;
                    let r = f(dom(it), n);
                    wrap_opt(it, r)
                },
                None,
            );
        };
    }
    rel!("parentNode", |d, n| d.doc.nodes[n].parent);
    rel!("parentElement", |d, n| d.doc.nodes[n].parent.filter(|&p| is_el(d, p)));
    rel!("firstChild", |d, n| d.doc.nodes[n].first_child);
    rel!("lastChild", |d, n| d.doc.nodes[n].last_child);
    rel!("nextSibling", |d, n| d.doc.nodes[n].next_sibling);
    rel!("previousSibling", |d, n| d.doc.nodes[n].prev_sibling);
    rel!("nextElementSibling", |d, n| {
        let mut c = d.doc.nodes[n].next_sibling;
        while let Some(x) = c {
            if is_el(d, x) {
                return Some(x);
            }
            c = d.doc.nodes[x].next_sibling;
        }
        None
    });
    rel!("previousElementSibling", |d, n| {
        let mut c = d.doc.nodes[n].prev_sibling;
        while let Some(x) = c {
            if is_el(d, x) {
                return Some(x);
            }
            c = d.doc.nodes[x].prev_sibling;
        }
        None
    });
    acc(
        it,
        p,
        "childNodes",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            live_list(it, n, Find::Nodes)
        },
        None,
    );
    acc(
        it,
        p,
        "isConnected",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(Value::Bool(is_connected(dom(it), n)))
        },
        None,
    );
    def(it, p, "getRootNode", 0, |it, this, _, _| {
        let mut n = node_of(it, &this)?;
        while let Some(p) = dom(it).doc.nodes[n].parent {
            n = p;
        }
        wrap(it, n)
    });
    def(it, p, "hasChildNodes", 0, |it, this, _, _| {
        let n = node_of(it, &this)?;
        Ok(Value::Bool(dom(it).doc.nodes[n].first_child.is_some()))
    });
    def(it, p, "contains", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        Ok(Value::Bool(opt_node(it, &arg(&a, 0)).is_some_and(|m| dom(it).doc.contains(n, m))))
    });
    def(it, p, "compareDocumentPosition", 1, |it, this, a, _| {
        let (n, m) = (node_of(it, &this)?, node_of(it, &arg(&a, 0))?);
        let d = dom(it);
        let up = |mut x: NodeId| {
            let mut path = vec![x];
            while let Some(p) = d.doc.nodes[x].parent {
                path.push(p);
                x = p;
            }
            path.reverse();
            path
        };
        let (a, b) = (up(n), up(m));
        let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        Ok(Value::Num(match (same, a.get(same), b.get(same)) {
            (0, ..) => 37.0,
            (_, None, None) => 0.0,
            (_, None, _) => 20.0,
            (_, _, None) => 10.0,
            (_, Some(&x), Some(&y)) => {
                let mut next = Some(x);
                while let Some(s) = next.filter(|&s| s != y) {
                    next = d.doc.nodes[s].next_sibling;
                }
                if next.is_some() { 4.0 } else { 2.0 }
            }
        }))
    });
    def(it, p, "appendChild", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let c = node_of(it, &arg(&a, 0))?;
        insert(it, n, c, None)?;
        Ok(arg(&a, 0))
    });
    def(it, p, "insertBefore", 2, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let c = node_of(it, &arg(&a, 0))?;
        let before = match arg(&a, 1) {
            v if v.is_nullish() => None,
            v => Some(node_of(it, &v)?),
        };
        insert(it, n, c, before)?;
        Ok(arg(&a, 0))
    });
    def(it, p, "removeChild", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let c = node_of(it, &arg(&a, 0))?;
        let d = dom(it);
        if d.doc.nodes[c].parent != Some(n) {
            return Err(dom_error(it, "NotFoundError", "the node to be removed is not a child of this node"));
        }
        unlink(d, c);
        react(it)?;
        Ok(arg(&a, 0))
    });
    def(it, p, "replaceChild", 2, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let new = node_of(it, &arg(&a, 0))?;
        let old = node_of(it, &arg(&a, 1))?;
        if dom(it).doc.nodes[old].parent != Some(n) {
            return Err(dom_error(it, "NotFoundError", "the node to be replaced is not a child of this node"));
        }
        if new != old {
            insert(it, n, new, Some(old))?;
            unlink(dom(it), old);
            react(it)?;
        }
        Ok(arg(&a, 1))
    });
    def(it, p, "remove", 0, |it, this, _, _| {
        let n = node_of(it, &this)?;
        unlink(dom(it), n);
        react(it)?;
        Ok(Value::Undefined)
    });
    // before, after and replaceWith: next to this node, wherever the arguments were.
    let beside: NativeFn = |it, this, a, call| {
        let n = node_of(it, &this)?;
        let nodes = node_args(it, &a)?;
        let set: BTreeSet<NodeId> = nodes.iter().copied().collect();
        let d = dom(it);
        let Some(p) = d.doc.nodes[n].parent else { return Ok(Value::Undefined) };
        let how = if let Value::Num(x) = call.data { x as u8 } else { 0 };
        let mut at = if how == 0 { Some(n) } else { d.doc.nodes[n].next_sibling };
        while let Some(x) = at.filter(|x| set.contains(x)) {
            at = d.doc.nodes[x].next_sibling;
        }
        insert_all(it, p, &nodes, at)?;
        let d = dom(it);
        if how == 2 && !set.contains(&n) && d.doc.nodes[n].parent == Some(p) {
            unlink(d, n);
            react(it)?;
        }
        Ok(Value::Undefined)
    };
    for (i, name) in ["before", "after", "replaceWith"].into_iter().enumerate() {
        let f = it.native(name, 0, beside, Value::Num(i as f64)).expect("startup");
        it.define(p, name, Value::Obj(f));
    }
    def(it, p, "cloneNode", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        if n == 0 {
            return Err(dom_error(it, "NotSupportedError", "the document cannot be copied"));
        }
        check_nodes(it)?;
        let deep = arg(&a, 0).truthy();
        let d = dom(it);
        let ran = d.started.contains(&n);
        let list = subtree(&d.doc, n, deep);
        let content = d.contents.get(&n).filter(|_| deep).map(|&c| subtree(&d.doc, c, true));
        let size = |l: &[(NodeData, usize)]| l.iter().map(|x| text_size(&x.0)).sum::<usize>();
        let bytes = size(&list) + size(content.as_deref().unwrap_or(&[]));
        room(it, bytes, 0)?;
        let d = dom(it);
        let c = plant(d, list);
        if ran {
            d.started.insert(c);
        }
        if let Some(list) = content {
            let t = plant(d, list);
            d.contents.insert(c, t);
        }
        wrap(it, c)
    });
}

/// What elements, documents and fragments share.
fn install_parent(it: &mut Interp, p: ObjId) {
    acc(
        it,
        p,
        "children",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            live_list(it, n, Find::Children)
        },
        None,
    );
    acc(
        it,
        p,
        "childElementCount",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            let d = dom(it);
            Ok(Value::Num(d.doc.children(n).filter(|&c| is_el(d, c)).count() as f64))
        },
        None,
    );
    acc(
        it,
        p,
        "firstElementChild",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            let d = dom(it);
            let r = d.doc.children(n).find(|&c| is_el(d, c));
            wrap_opt(it, r)
        },
        None,
    );
    acc(
        it,
        p,
        "lastElementChild",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            let d = dom(it);
            let mut c = d.doc.nodes[n].last_child;
            while let Some(x) = c.filter(|&x| !is_el(d, x)) {
                c = d.doc.nodes[x].prev_sibling;
            }
            wrap_opt(it, c)
        },
        None,
    );
    let add: NativeFn = |it, this, a, call| {
        let n = node_of(it, &this)?;
        let nodes = node_args(it, &a)?;
        let d = dom(it);
        let mut before = None;
        match &call.data {
            Value::Num(x) if *x == 1.0 => before = d.doc.nodes[n].first_child,
            // Put them last first: if that fails nothing is lost.
            Value::Num(x) if *x == 2.0 => {
                insert_all(it, n, &nodes, None)?;
                let set: BTreeSet<NodeId> = nodes.into_iter().collect();
                let d = dom(it);
                let old: Vec<NodeId> = d.doc.children(n).filter(|c| !set.contains(c)).collect();
                old.into_iter().for_each(|c| unlink(d, c));
                react(it)?;
                return Ok(Value::Undefined);
            }
            _ => {}
        }
        insert_all(it, n, &nodes, before)?;
        Ok(Value::Undefined)
    };
    for (i, name) in ["append", "prepend", "replaceChildren"].into_iter().enumerate() {
        let f = it.native(name, 0, add, Value::Num(i as f64)).expect("startup");
        it.define(p, name, Value::Obj(f));
    }
    def(it, p, "querySelector", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let s = it.to_string(&arg(&a, 0))?;
        let r = select(it, n, &s, true)?;
        wrap_opt(it, r.first().copied())
    });
    def(it, p, "querySelectorAll", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let s = it.to_string(&arg(&a, 0))?;
        let r = select(it, n, &s, false)?;
        wrap_list(it, r)
    });
    def(it, p, "getElementsByTagName", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let t = it.to_display_string(&arg(&a, 0));
        live_list(it, n, Find::Tag(t))
    });
    def(it, p, "getElementsByClassName", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let c = it.to_display_string(&arg(&a, 0));
        live_list(it, n, Find::Class(c))
    });
}

fn install_element(it: &mut Interp, p: ObjId) {
    acc(
        it,
        p,
        "tagName",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(Value::str(&tag_name(dom(it), n)))
        },
        None,
    );
    acc(
        it,
        p,
        "localName",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            let name = dom(it).doc.tag(n).unwrap_or("");
            Ok(Value::str(name.rsplit(':').next().unwrap_or(name)))
        },
        None,
    );
    acc(
        it,
        p,
        "value",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            let d = dom(it);
            if let Some(v) = d.controls.get(&n).and_then(|c| c.value.as_ref()) {
                return Ok(Value::str(v));
            }
            let own = get_attr(d, n, "value");
            Ok(Value::str(&match d.doc.tag(n) {
                Some("textarea") => d.doc.text_content(n),
                Some("option") => own.unwrap_or_else(|| crate::dom::collapse_ws(&d.doc.text_content(n))),
                Some("select") => {
                    let options = || d.doc.descendants(n).filter(|&x| d.doc.is_element(x, "option"));
                    let o = options().filter(|&x| d.doc.attr(x, "selected").is_some()).last().or_else(|| options().next());
                    o.map(|o| get_attr(d, o, "value").unwrap_or_else(|| crate::dom::collapse_ws(&d.doc.text_content(o)))).unwrap_or_default()
                }
                Some("input") if own.is_none() && get_attr(d, n, "type").is_some_and(|t| matches!(t.as_str(), "checkbox" | "radio")) => String::from("on"),
                _ => own.unwrap_or_default(),
            }))
        },
        Some(|it, this, a, _| {
            let n = node_of(it, &this)?;
            let v = it.to_string(&arg(&a, 0))?.to_string();
            let old = dom(it).controls.get(&n).and_then(|c| c.value.as_ref()).map_or(0, |v| v.len());
            room(it, v.len(), old)?;
            let d = dom(it);
            if matches!(d.doc.tag(n), Some("input" | "textarea" | "select")) {
                let c = d.controls.entry(n).or_default();
                c.value = Some(v);
                c.value_by_script = true;
                d.dirty = true;
            } else {
                set_attr(d, n, "value", &v);
                react(it)?;
            }
            Ok(Value::Undefined)
        }),
    );
    acc(
        it,
        p,
        "checked",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(Value::Bool(is_checked(dom(it), n)))
        },
        Some(|it, this, a, _| {
            let n = node_of(it, &this)?;
            check(dom(it), n, arg(&a, 0).truthy(), true);
            Ok(Value::Undefined)
        }),
    );
    acc(
        it,
        p,
        "form",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            let f = form_of(dom(it), n);
            wrap_opt(it, f)
        },
        None,
    );
    acc(
        it,
        p,
        "innerHTML",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            let d = dom(it);
            Ok(Value::str(&d.doc.serialize(inside(d, n))))
        },
        Some(|it, this, a, _| {
            let n = node_of(it, &this)?;
            let v = arg(&a, 0);
            let html = if matches!(v, Value::Null) { js::JsStr::from("") } else { it.to_string(&v)? };
            set_children_html(it, n, &html)?;
            Ok(Value::Undefined)
        }),
    );
    acc(
        it,
        p,
        "outerHTML",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(Value::str(&dom(it).doc.serialize_node(n)))
        },
        Some(|it, this, a, _| {
            let n = node_of(it, &this)?;
            let html = it.to_string(&arg(&a, 0))?;
            let Some(p) = dom(it).doc.nodes[n].parent else { return Ok(Value::Undefined) };
            check_nodes(it)?;
            room(it, html.len(), 0)?;
            let kids = parse_fragment(dom(it), p, &html);
            insert_all(it, p, &kids, Some(n))?;
            unlink(dom(it), n);
            react(it)?;
            Ok(Value::Undefined)
        }),
    );
    // insertAdjacentHTML, -Element and -Text differ in what they insert.
    let adjacent: NativeFn = |it, this, a, call| {
        let n = node_of(it, &this)?;
        let at = it.to_string(&arg(&a, 0))?.to_ascii_lowercase();
        let parent = dom(it).doc.nodes[n].parent;
        let (p, before) = match (at.as_str(), parent) {
            ("beforebegin", Some(p)) => (p, Some(n)),
            ("afterend", Some(p)) => (p, dom(it).doc.nodes[n].next_sibling),
            ("afterbegin", _) => (n, dom(it).doc.nodes[n].first_child),
            ("beforeend", _) => (n, None),
            ("beforebegin" | "afterend", None) if matches!(call.data, Value::Num(0.0)) => {
                return Err(dom_error(it, "NoModificationAllowedError", "the element has no parent"));
            }
            ("beforebegin" | "afterend", None) => return Ok(Value::Null),
            _ => return Err(dom_error(it, "SyntaxError", &format!("'{at}' is not one of 'beforebegin', 'afterbegin', 'beforeend', or 'afterend'"))),
        };
        if matches!(call.data, Value::Num(1.0)) {
            let c = node_of(it, &arg(&a, 1))?;
            insert(it, p, c, before)?;
            return Ok(arg(&a, 1));
        }
        let text = it.to_string(&arg(&a, 1))?;
        check_nodes(it)?;
        room(it, text.len(), 0)?;
        let d = dom(it);
        let kids = if matches!(call.data, Value::Num(0.0)) { parse_fragment(d, p, &text) } else { vec![d.doc.create(NodeData::Text(text.to_string()))] };
        insert_all(it, p, &kids, before)?;
        Ok(Value::Undefined)
    };
    for (i, name) in ["insertAdjacentHTML", "insertAdjacentElement", "insertAdjacentText"].into_iter().enumerate() {
        let f = it.native(name, 2, adjacent, Value::Num(i as f64)).expect("startup");
        it.define(p, name, Value::Obj(f));
    }
    acc(
        it,
        p,
        "innerText",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(Value::str(&dom(it).doc.text_content(n)))
        },
        Some(|it, this, a, _| {
            let n = node_of(it, &this)?;
            let t = it.to_display_string(&arg(&a, 0));
            set_text(it, n, &t)?;
            Ok(Value::Undefined)
        }),
    );
    def(it, p, "getAttribute", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let k = it.to_display_string(&arg(&a, 0));
        Ok(get_attr(dom(it), n, &k).map(|v| Value::str(&v)).unwrap_or(Value::Null))
    });
    def(it, p, "setAttribute", 2, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let k = it.to_display_string(&arg(&a, 0));
        if k.is_empty() || k.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '>' | '/' | '=' | '<')) {
            return Err(it.type_error(&format!("'{k}' is not a valid attribute name")));
        }
        let v = it.to_display_string(&arg(&a, 1));
        write_attr(it, n, &k, &v)?;
        react(it)?;
        Ok(Value::Undefined)
    });
    def(it, p, "removeAttribute", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let k = it.to_display_string(&arg(&a, 0));
        remove_attr(dom(it), n, &k);
        react(it)?;
        Ok(Value::Undefined)
    });
    def(it, p, "hasAttribute", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let k = it.to_display_string(&arg(&a, 0));
        Ok(Value::Bool(get_attr(dom(it), n, &k).is_some()))
    });
    def(it, p, "matches", 1, |it, this, a, _| {
        let n = node_of(it, &this)?;
        let s = it.to_display_string(&arg(&a, 0));
        Ok(Value::Bool(el_matches(it, n, &s)?))
    });
    def(it, p, "closest", 1, |it, this, a, _| {
        let mut n = Some(node_of(it, &this)?);
        let s = it.to_display_string(&arg(&a, 0));
        while let Some(x) = n {
            if is_el(dom(it), x) && el_matches(it, x, &s)? {
                return wrap(it, x);
            }
            n = dom(it).doc.nodes[x].parent;
        }
        Ok(Value::Null)
    });
    def(it, p, "click", 0, |it, this, _, _| {
        let n = node_of(it, &this)?;
        click(it, n)?;
        Ok(Value::Undefined)
    });
    def(it, p, "focus", 0, |it, this, _, _| {
        let n = node_of(it, &this)?;
        let d = dom(it);
        if let Some(old) = d.focus.replace(n).filter(|&o| o != n) {
            emit(it, old, "blur")?;
        } else if dom(it).focus_asked == Some(Some(n)) {
            return Ok(Value::Undefined);
        }
        dom(it).focus_asked = Some(Some(n));
        emit(it, n, "focus")?;
        Ok(Value::Undefined)
    });
    def(it, p, "blur", 0, |it, this, _, _| {
        let n = node_of(it, &this)?;
        let d = dom(it);
        if d.focus == Some(n) {
            d.focus = None;
            d.focus_asked = Some(None);
            emit(it, n, "blur")?;
        }
        Ok(Value::Undefined)
    });
    def(it, p, "scrollIntoView", 0, |it, this, _, _| {
        let n = node_of(it, &this)?;
        let d = dom(it);
        if let Some(r) = d.rects.get(&n) {
            d.scroll_asked = Some((d.scroll.0, d.scroll.1 + r.1));
        }
        Ok(Value::Undefined)
    });
    def(it, p, "getBoundingClientRect", 0, |it, this, _, _| {
        let n = node_of(it, &this)?;
        let (x, y, w, h) = dom(it).rects.get(&n).copied().unwrap_or((0, 0, 0, 0));
        let o = it.new_object()?;
        for (k, v) in [("x", x), ("y", y), ("left", x), ("top", y), ("width", w), ("height", h), ("right", x + w), ("bottom", y + h)] {
            it.put(o, k, Value::Num(v as f64));
        }
        Ok(Value::Obj(o))
    });
    acc(
        it,
        p,
        "offsetWidth",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(Value::Num(dom(it).rects.get(&n).map(|r| r.2).unwrap_or(0) as f64))
        },
        None,
    );
    acc(
        it,
        p,
        "offsetHeight",
        |it, this, _, _| {
            let n = node_of(it, &this)?;
            Ok(Value::Num(dom(it).rects.get(&n).map(|r| r.3).unwrap_or(0) as f64))
        },
        None,
    );
}

fn check_name(it: &mut Interp, name: &str) -> Result<(), Ctl> {
    let first = |c: char| c.is_alphabetic() || matches!(c, '_' | ':');
    if name.starts_with(first) && !name.chars().any(|c| c.is_whitespace() || matches!(c, '\0' | '/' | '>' | '<' | '=' | '"' | '\'')) {
        return Ok(());
    }
    Err(dom_error(it, "InvalidCharacterError", &format!("'{name}' is not a valid element name")))
}

fn install_document(it: &mut Interp, p: ObjId) {
    def(it, p, "getElementById", 1, |it, _, a, _| {
        let id = it.to_display_string(&arg(&a, 0));
        let d = dom(it);
        let r = d.doc.descendants(0).find(|&n| d.doc.attr(n, "id") == Some(&id));
        wrap_opt(it, r)
    });
    def(it, p, "createElement", 1, |it, _, a, _| {
        let name = it.to_display_string(&arg(&a, 0)).to_ascii_lowercase();
        check_name(it, &name)?;
        let n = create(it, NodeData::Element { name, attrs: Vec::new() })?;
        wrap(it, n)
    });
    def(it, p, "createTextNode", 1, |it, _, a, _| {
        let t = it.to_display_string(&arg(&a, 0));
        let n = create(it, NodeData::Text(t))?;
        wrap(it, n)
    });
    def(it, p, "createDocumentFragment", 0, |it, _, _, _| {
        let n = create(it, NodeData::Document)?;
        wrap(it, n)
    });
    def(it, p, "createComment", 1, |it, _, a, _| {
        let t = it.to_string(&arg(&a, 0))?;
        let n = create(it, NodeData::Comment(t.to_string()))?;
        wrap(it, n)
    });
    def(it, p, "write", 1, |it, _, a, _| {
        // After the script that writes, as if it had stood there; else at the end.
        let mut html = String::new();
        for x in &a {
            html.push_str(&it.to_string(x)?);
        }
        check_nodes(it)?;
        room(it, html.len(), 0)?;
        let d = dom(it);
        let Some(body) = d.doc.body() else { return Ok(Value::Undefined) };
        let at = d.current_script.filter(|&s| d.ready == "loading" && s != body && d.doc.contains(body, s));
        let (p, before) = match at.and_then(|s| Some((d.doc.nodes[s].parent?, s))) {
            // Later lines go after what was written before them.
            Some((p, s)) => (p, d.written.filter(|w| w.0 == s && d.doc.nodes[w.1].parent == Some(p)).map_or(s, |w| w.1)),
            None => (body, 0),
        };
        let next = if before == 0 { None } else { d.doc.nodes[before].next_sibling };
        let kids = parse_fragment(d, p, &html);
        if let (Some(s), Some(&last)) = (at, kids.last()) {
            d.written = Some((s, last));
        }
        insert_all(it, p, &kids, next)?;
        Ok(Value::Undefined)
    });
    macro_rules! part {
        ($name:expr, $f:expr) => {
            acc(
                it,
                p,
                $name,
                |it, _, _, _| {
                    let f: fn(&Document) -> Option<NodeId> = $f;
                    let r = f(&dom(it).doc);
                    wrap_opt(it, r)
                },
                None,
            );
        };
    }
    part!("body", |d| d.body());
    part!("head", |d| d.head());
    part!("documentElement", |d| d.html());
    acc(
        it,
        p,
        "title",
        |it, _, _, _| Ok(Value::str(&dom(it).doc.title().unwrap_or_default())),
        Some(|it, _, a, _| {
            let t = it.to_display_string(&arg(&a, 0));
            check_nodes(it)?;
            let d = dom(it);
            let el = match d.doc.find("title") {
                Some(e) => e,
                None => {
                    let e = d.doc.create(NodeData::Element { name: String::from("title"), attrs: Vec::new() });
                    if let Some(h) = d.doc.head() {
                        d.doc.append(h, e);
                    }
                    e
                }
            };
            set_text(it, el, &t)?;
            Ok(Value::Undefined)
        }),
    );
    acc(it, p, "readyState", |it, _, _, _| Ok(Value::str(dom(it).ready)), None);
    acc(
        it,
        p,
        "currentScript",
        |it, _, _, _| {
            let s = dom(it).current_script;
            wrap_opt(it, s)
        },
        None,
    );
    acc(
        it,
        p,
        "activeElement",
        |it, _, _, _| {
            let d = dom(it);
            let n = d.focus.filter(|&n| d.doc.contains(0, n)).or_else(|| d.doc.body());
            wrap_opt(it, n)
        },
        None,
    );
    acc(
        it,
        p,
        "cookie",
        |it, _, _, _| {
            let d = dom(it);
            Ok(Value::str(&d.cookies.map(|c| (c.read)(&d.url)).unwrap_or_default()))
        },
        Some(|it, _, a, _| {
            let line = it.to_display_string(&arg(&a, 0));
            let d = dom(it);
            if let Some(c) = d.cookies {
                (c.write)(&d.url, &line);
            }
            Ok(Value::Undefined)
        }),
    );
    acc(
        it,
        p,
        "URL",
        |it, _, _, _| {
            let u = dom(it).url.clone();
            Ok(Value::str(&u))
        },
        None,
    );
}

fn install_window(it: &mut Interp) {
    let g = it.global;
    def(it, g, "alert", 1, |it, _, a, _| {
        let m = if a.is_empty() { String::new() } else { it.to_display_string(&a[0]) };
        let d = dom(it);
        if d.alerts.len() < 100 {
            d.alerts.push(m);
        }
        Ok(Value::Undefined)
    });
    def(it, g, "confirm", 1, |_, _, _, _| Ok(Value::Bool(false)));
    def(it, g, "prompt", 1, |_, _, _, _| Ok(Value::Null));
    acc(it, g, "innerWidth", |it, _, _, _| Ok(Value::Num(dom(it).viewport.0 as f64)), None);
    acc(it, g, "innerHeight", |it, _, _, _| Ok(Value::Num(dom(it).viewport.1 as f64)), None);
    for name in ["scrollX", "pageXOffset"] {
        acc(it, g, name, |it, _, _, _| Ok(Value::Num(dom(it).scroll.0 as f64)), None);
    }
    for name in ["scrollY", "pageYOffset"] {
        acc(it, g, name, |it, _, _, _| Ok(Value::Num(dom(it).scroll.1 as f64)), None);
    }
}

/// `;`-separated declarations of a `style` attribute: name, value, `!important`.
fn declarations(css: &str) -> Vec<(String, String, bool)> {
    let mut out: Vec<(String, String, bool)> = Vec::new();
    let mut one = |s: &str| {
        let Some((k, v)) = s.split_once(':') else { return };
        let (k, v) = (k.trim(), v.trim());
        let k = if k.starts_with("--") { String::from(k) } else { k.to_ascii_lowercase() };
        let low = v.to_ascii_lowercase();
        let important = low.ends_with("important") && low[..low.len() - 9].trim_end().ends_with('!');
        let v = if important { v[..v.len() - 9].trim_end().trim_end_matches('!').trim_end() } else { v };
        if k.is_empty() || v.is_empty() {
            return;
        }
        out.retain(|d| d.0 != k);
        out.push((k, String::from(v), important));
    };
    let (mut depth, mut quote, mut from, mut skip) = (0u32, None, 0, false);
    for (i, c) in css.char_indices() {
        match (quote, c) {
            _ if core::mem::take(&mut skip) => {}
            (_, '\\') => skip = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ';') if depth == 0 => {
                one(&css[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    one(&css[from..]);
    out
}

fn text_arg(it: &mut Interp, a: &[Value], i: usize) -> Result<String, Ctl> {
    Ok(it.to_string(&arg(a, i))?.to_string())
}

/// Where a storage is, if it outlives the page: only sites have such a place.
fn kept(d: &Dom, i: usize) -> Option<(Storage, String)> {
    let origin = Url::parse(&d.url, None)?.origin();
    d.local.filter(|_| i == 0 && origin != "null").map(|s| (s, origin))
}

/// Functions for `page.js`, `tree.js` and `net.js`.
fn install_helpers(it: &mut Interp, h: ObjId) {
    // The names of the declarations, or the value and priority of one.
    def(it, h, "style", 2, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let all = declarations(&get_attr(dom(it), n, "style").unwrap_or_default());
        let v = match arg(&a, 1) {
            Value::Undefined => all.iter().map(|d| Value::str(&d.0)).collect(),
            k => {
                let k = it.to_string(&k)?;
                all.iter().find(|d| d.0 == *k).map(|d| vec![Value::str(&d.1), Value::str(if d.2 { "important" } else { "" })]).unwrap_or_default()
            }
        };
        it.new_array(v)
    });
    // Set a declaration; an empty value removes it.
    def(it, h, "setStyle", 4, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let (k, v) = (text_arg(it, &a, 1)?, text_arg(it, &a, 2)?);
        let important = arg(&a, 3).truthy();
        // More than one value would be a way around the name.
        let Some(new) = declarations(&format!("{k}:{v}"))
            .pop()
            .filter(|d| v.trim().is_empty() || d.0 == k)
            .or_else(|| v.trim().is_empty().then(|| (k.clone(), String::new(), false)))
        else {
            return Ok(Value::Undefined);
        };
        let d = dom(it);
        let mut all = declarations(&get_attr(d, n, "style").unwrap_or_default());
        let at = all.iter().position(|d| d.0 == k);
        match at {
            _ if new.1.is_empty() => all.retain(|d| d.0 != k),
            Some(i) => all[i] = (k, new.1, important),
            None => all.push((k, new.1, important)),
        }
        let css: Vec<String> = all.iter().map(|(k, v, i)| format!("{k}: {v}{};", if *i { " !important" } else { "" })).collect();
        if !css.is_empty() || get_attr(d, n, "style").is_some() {
            write_attr(it, n, "style", &css.join(" "))?;
            react(it)?;
        }
        Ok(Value::Undefined)
    });
    def(it, h, "attributes", 1, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let names: Vec<Value> = dom(it).doc.attrs(n).iter().map(|a| Value::str(&a.name)).collect();
        it.new_array(names)
    });
    // The parts of an address, or null: href, protocol, username, password,
    // host, hostname, port, pathname, search, hash, origin.
    def(it, h, "url", 2, |it, _, a, _| {
        let input = text_arg(it, &a, 0)?;
        let base = match arg(&a, 1) {
            Value::Undefined => None,
            v => match Url::parse(&it.to_string(&v)?, None) {
                Some(b) => Some(b),
                None => return Ok(Value::Null),
            },
        };
        let Some(u) = Url::parse(&input, base.as_ref()) else { return Ok(Value::Null) };
        let parts = [
            u.to_string(),
            u.protocol(),
            u.user.clone(),
            u.password.clone(),
            u.host_port(),
            u.host.clone().unwrap_or_default(),
            u.port.clone(),
            u.path.clone(),
            u.query.clone(),
            u.fragment.clone(),
            u.origin(),
        ];
        it.new_array(parts.iter().map(|p| Value::str(p)).collect())
    });
    // All elements of the page, in the object that says it is not there.
    def(it, h, "all", 0, |it, _, _, _| {
        outdate(it);
        if it.obj(NOT_THERE).proto.is_none() {
            let d = dom(it);
            let (i, p) = (d.lists.all.len(), d.protos.node_list);
            d.lists.all.push((d.doc.root(), Find::Tag("*".into()), NOT_THERE));
            let o = it.obj_mut(NOT_THERE);
            (o.kind, o.proto) = (Kind::Stale(i as u64), Some(p));
        }
        Ok(Value::Obj(NOT_THERE))
    });
    def(it, h, "address", 0, |it, _, _, _| Ok(Value::str(&dom(it).url.clone())));
    def(it, h, "setAddress", 1, |it, _, a, _| {
        dom(it).url = text_arg(it, &a, 0)?;
        Ok(Value::Undefined)
    });
    // What relative addresses in the page go by.
    def(it, h, "base", 0, |it, _, _, _| {
        let d = dom(it);
        let b = d.doc.base_href().and_then(|b| crate::url::resolve(&d.url, b));
        Ok(Value::str(b.as_ref().unwrap_or(&d.url)))
    });
    def(it, h, "navigate", 1, |it, _, a, _| {
        let how = it.to_number(&arg(&a, 1))?;
        let url = text_arg(it, &a, 0)?;
        let d = dom(it);
        d.navigate = Some(url);
        d.going = match how {
            1.0 => Going::Replace,
            2.0 => Going::Reload,
            3.0 => Going::Part,
            _ => Going::Push,
        };
        Ok(Value::Undefined)
    });
    def(it, h, "submit", 2, |it, _, a, _| {
        let (n, by) = (node_of(it, &arg(&a, 0))?, opt_node(it, &arg(&a, 1)));
        submit(dom(it), n, by);
        Ok(Value::Undefined)
    });
    def(it, h, "scroll", 2, |it, _, a, _| {
        let (x, y) = (it.to_number(&arg(&a, 0))?, it.to_number(&arg(&a, 1))?);
        dom(it).scroll_asked = Some((x.max(0.0) as i32, y.max(0.0) as i32));
        Ok(Value::Undefined)
    });
    def(it, h, "stop", 2, |it, _, a, _| {
        let now = arg(&a, 1).truthy();
        if let Some(f) = dom(it).flows.iter_mut().find(|f| Some(f.event) == arg(&a, 0).as_obj()) {
            f.stop = true;
            f.stop_now |= now;
        }
        Ok(Value::Undefined)
    });
    def(it, h, "cancel", 1, |it, _, a, _| {
        cancel(it, &arg(&a, 0))?;
        Ok(Value::Undefined)
    });
    def(it, h, "content", 1, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let d = dom(it);
        if let Some(&c) = d.contents.get(&n) {
            return wrap(it, c);
        }
        check_nodes(it)?;
        // The children move to a fragment, as if the parser had put them there.
        let d = dom(it);
        let c = d.doc.create(NodeData::Document);
        while let Some(k) = d.doc.nodes[n].first_child {
            d.doc.detach(k);
            d.doc.append(c, k);
        }
        d.contents.insert(n, c);
        wrap(it, c)
    });
    // localStorage (0) and sessionStorage (1), which is kept for the page's lifetime only.
    def(it, h, "stored", 2, |it, _, a, _| {
        let i = arg(&a, 0).truthy() as usize;
        let k = text_arg(it, &a, 1)?;
        if let Some((s, origin)) = kept(dom(it), i) {
            return Ok((s.get)(&origin, &k).map_or(Value::Null, |v| Value::str(&v)));
        }
        Ok(dom(it).storage[i].iter().find(|(x, _)| *x == k).map(|(_, v)| Value::str(v)).unwrap_or(Value::Null))
    });
    def(it, h, "storedKeys", 1, |it, _, a, _| {
        let i = arg(&a, 0).truthy() as usize;
        let keys = match kept(dom(it), i) {
            Some((s, origin)) => (s.keys)(&origin).iter().map(|k| Value::str(k)).collect(),
            None => dom(it).storage[i].iter().map(|(k, _)| Value::str(k)).collect(),
        };
        it.new_array(keys)
    });
    def(it, h, "store", 3, |it, _, a, _| {
        let i = arg(&a, 0).truthy() as usize;
        let k = text_arg(it, &a, 1)?;
        let v = match arg(&a, 2) {
            Value::Undefined => None,
            v => Some(it.to_string(&v)?.to_string()),
        };
        if let Some((s, origin)) = kept(dom(it), i) {
            let fits = (s.set)(&origin, &k, v.as_deref());
            return if fits { Ok(Value::Undefined) } else { Err(dom_error(it, "QuotaExceededError", "storage is full")) };
        }
        let s = &mut dom(it).storage[i];
        let Some(v) = v else {
            s.retain(|(x, _)| *x != k);
            return Ok(Value::Undefined);
        };
        let used: usize = s.iter().filter(|(x, _)| *x != k).map(|(x, y)| x.len() + y.len()).sum();
        if used + k.len() + v.len() > MAX_STORAGE {
            return Err(dom_error(it, "QuotaExceededError", "storage is full"));
        }
        match s.iter_mut().find(|(x, _)| *x == k) {
            Some(e) => e.1 = v,
            None => s.push((k, v)),
        }
        Ok(Value::Undefined)
    });
    def(it, h, "elapsed", 0, |it, _, _, _| Ok(Value::Num(it.now() - dom(it).began_ms)));
    def(it, h, "began", 0, |it, _, _, _| Ok(Value::Num(dom(it).began_ms)));
    def(it, h, "random", 1, |it, _, a, _| {
        let n = it.to_number(&arg(&a, 0))?.clamp(0.0, 65536.0) as usize;
        let Some(f) = dom(it).random else { return Ok(Value::Null) };
        let mut b = vec![0; n];
        f(&mut b);
        it.new_bytes(b)
    });
    def(it, h, "utf8", 1, |it, _, a, _| {
        let s = it.to_string(&arg(&a, 0))?;
        it.new_bytes(s.as_bytes().to_vec())
    });
    def(it, h, "fromUtf8", 2, |it, _, a, _| {
        let Some(b) = it.byte_view(&arg(&a, 0)) else { return Err(it.type_error("the input is not a buffer")) };
        match core::str::from_utf8(&b) {
            Ok(s) => Ok(Value::str(s)),
            Err(_) if arg(&a, 1).truthy() => Err(it.type_error("the encoded data was not valid")),
            Err(_) => Ok(Value::str(&String::from_utf8_lossy(&b))),
        }
    });
    def(it, h, "inOrder", 2, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let on = arg(&a, 1).truthy();
        let all = &mut dom(it).in_order;
        if on {
            all.insert(n)
        } else {
            all.remove(&n)
        };
        Ok(Value::Undefined)
    });
    def(it, h, "entered", 3, |it, _, a, _| {
        let list = arg(&a, 0);
        let count = it.get(&list, "length")?.as_num().unwrap_or(0.0) as usize;
        let mut urls = Vec::new();
        for i in 0..count.min(100) {
            let u = it.get(&list, &i.to_string())?;
            urls.push(it.to_string(&u)?.to_string());
        }
        let at = (it.to_number(&arg(&a, 1))? as usize).min(urls.len().saturating_sub(1));
        let added = arg(&a, 2).truthy();
        let d = dom(it);
        d.entries = (urls, at);
        d.entered = Some(added || d.entered == Some(true));
        Ok(Value::Undefined)
    });
    def(it, h, "travel", 1, |it, _, a, _| {
        dom(it).travel = Some(it.to_number(&arg(&a, 0))? as i32);
        Ok(Value::Undefined)
    });
    // What the layout engine says, unless the element changed since.
    def(it, h, "computed", 2, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let k = text_arg(it, &a, 1)?;
        let d = dom(it);
        let own = || declarations(&get_attr(d, n, "style").unwrap_or_default()).into_iter().find(|x| x.0 == k).map(|x| x.1);
        let mut v = own().filter(|_| d.dirty || d.computed.is_none());
        if v.is_none() {
            v = d.computed.as_ref().and_then(|f| f(n, &k)).or_else(own);
        }
        if let ("width" | "height", Some(r)) = (k.as_str(), d.rects.get(&n))
            && v.as_deref().is_none_or(|v| !v.ends_with("px"))
        {
            v = Some(format!("{}px", if k == "width" { r.2 } else { r.3 }));
        }
        Ok(Value::str(&v.unwrap_or_default()))
    });
    def(it, h, "report", 1, |it, _, a, _| {
        it.report(&arg(&a, 0));
        Ok(Value::Undefined)
    });
    def(it, h, "space", 1, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let s = String::from(space(dom(it), n));
        Ok(if s.is_empty() { Value::Null } else { Value::str(&s) })
    });
    def(it, h, "elementNS", 2, |it, _, a, _| {
        let (space, name) = (text_arg(it, &a, 0)?, text_arg(it, &a, 1)?);
        check_name(it, &name)?;
        // The names of SVG are known without the part before the colon.
        let name = if space == SVG { String::from(name.rsplit(':').next().unwrap_or(&name)) } else { name };
        room(it, space.len(), 0)?;
        let n = create(it, NodeData::Element { name, attrs: Vec::new() })?;
        dom(it).spaces.insert(n, Cow::Owned(space));
        wrap(it, n)
    });
    def(it, h, "phases", 0, |it, _, _, _| {
        let all = dom(it).phases;
        it.new_array(all.iter().map(|t| Value::Num(*t)).collect())
    });
    // See `Inside`; undefined if the element is not shown.
    def(it, h, "box", 1, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let Some(b) = dom(it).boxes.get(&n).copied() else { return Ok(Value::Undefined) };
        it.new_array(b.iter().map(|v| Value::Num(*v)).collect())
    });
    def(it, h, "scrollBox", 3, |it, _, a, _| {
        let n = node_of(it, &arg(&a, 0))?;
        let (x, y) = (it.to_number(&arg(&a, 1))?, it.to_number(&arg(&a, 2))?);
        let d = dom(it);
        if let Some(b) = d.boxes.get_mut(&n) {
            let to = (x.min(b[2] - b[6]).max(0.0), y.min(b[3] - b[7]).max(0.0));
            if to != (b[0], b[1]) {
                (b[0], b[1]) = to;
                d.box_scrolls.insert(n, to);
            }
        }
        Ok(Value::Undefined)
    });
    // The elements at a place in the window. The last in the page is taken for the topmost.
    def(it, h, "at", 2, |it, _, a, _| {
        let (x, y) = (it.to_number(&arg(&a, 0))?, it.to_number(&arg(&a, 1))?);
        let d = dom(it);
        let is_here = |r: &(i32, i32, i32, i32)| x >= f64::from(r.0) && y >= f64::from(r.1) && x < f64::from(r.0 + r.2) && y < f64::from(r.1 + r.3);
        let mut all: Vec<NodeId> = d.doc.descendants(0).filter(|n| d.rects.get(n).is_some_and(is_here)).collect();
        all.reverse();
        wrap_list(it, all)
    });
    // The rules of a style sheet, each as it is written.
    def(it, h, "rules", 1, |it, _, a, _| {
        let css = it.to_string(&arg(&a, 0))?;
        it.steps += css.len() as u64 / 8;
        let all = crate::css::rules(&css).into_iter().map(Value::str).collect();
        it.new_array(all)
    });
    watch::install(it, h);
    load::install(it, h);
    canvas::install(it, h);
    let agent = Value::str(USER_AGENT);
    it.put(h, "agent", agent);
}
