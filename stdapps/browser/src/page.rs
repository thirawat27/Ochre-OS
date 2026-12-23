//! A page: Blitz lays it out and draws it, and `libs/web` runs its scripts.
//!
//! The HTML is parsed once, by Blitz. The scripts work on a copy of that tree ([`web::Document`]);
//! after they ran, [`Page::sync`] brings what they changed back into the tree that is shown.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyrender::{AntiAliasing, ImageRenderer, PaintScene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{
    Attribute, BaseDocument, Document, DocumentConfig, EventDriver, EventHandler, LocalName, NodeData, NodeId, QualName, UserAgentStylesheet, local_name, ns,
};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::events::{DomEvent, DomEventData, EventState, UiEvent, UiEventData};
use blitz_traits::navigation::{NavigationOptions, NavigationProvider, NavigationTarget};
use blitz_traits::net::{Body, EntryValue, Method, NetProvider};
use blitz_traits::shell::{ClipboardError, ColorScheme, ShellProvider, Viewport};
use blitz_traits::time::Timestamp;
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use parley::{Affinity, Cursor, FontContext, GenericFamily, Selection};
use web::ScriptHost;

use crate::net::{self, Ask};
use crate::search;

/// What the pages of all sites look like where they do not say, besides the sheet of Blitz.
const LOOK: &str = include_str!("page.css");
/// Attributes of this module begin with this, and scripts do not see them.
const OWN: &str = "data-ochre-";
/// Time a page may take for its scripts' changes to settle, in rounds of layout.
const ROUNDS: usize = 3;
/// How deep elements are nested.
const DEPTH: usize = 512;
/// What stands for a picture among the letters.
const OBJECT: char = '\u{fffc}';

/// The place of some text: the box that has it, and the bytes from and to.
pub type Place = (NodeId, usize, usize);

/// A box in the window, in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Where a page wants to go.
pub struct Go {
    pub url: String,
    pub ask: Ask,
    pub new_tab: bool,
}

/// What Blitz asks for while it handles an event.
#[derive(Default)]
struct Asked {
    go: Vec<Go>,
    copied: Option<String>,
}

struct Shell {
    asked: Mutex<Asked>,
    redraw: AtomicBool,
    base: String,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Shell {
    fn asked(&self) -> std::sync::MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ShellProvider for Shell {
    // The threads that load call this too, when something came.
    fn request_redraw(&self) {
        self.redraw.store(true, Ordering::Release);
        (self.wake)();
    }

    fn set_clipboard_text(&self, text: String) -> Result<(), ClipboardError> {
        self.asked().copied = Some(text);
        Ok(())
    }
}

impl NavigationProvider for Shell {
    fn navigate_to(&self, o: NavigationOptions) {
        let url = o.url.to_string();
        let post = (o.method == Method::POST).then(|| form_body(o.content_type.as_deref(), &o.document_resource));
        let ask = Ask { post, from: Some(self.base.clone()), reload: false };
        self.asked().go.push(Go { url, ask, new_tab: o.target == NavigationTarget::Blank });
    }
}

/// The content type and the body of a form that is sent.
fn form_body(kind: Option<&str>, body: &Body) -> (String, Vec<u8>) {
    let form = match body {
        Body::Form(f) => f,
        Body::Bytes(b) => return (kind.unwrap_or("application/octet-stream").into(), b.to_vec()),
        Body::Empty => return (kind.unwrap_or("application/x-www-form-urlencoded").into(), Vec::new()),
    };
    if kind.is_some_and(|k| k.starts_with("multipart/")) {
        let mut m = rt::http::form::Multipart::new();
        for e in form.iter() {
            match &e.value {
                EntryValue::String(s) => m.text(&e.name, s),
                EntryValue::File(_) | EntryValue::EmptyFile => m.file(&e.name, "", "application/octet-stream", &[]),
            }
        }
        return m.finish();
    }
    let fields: Vec<_> = form.iter().map(|e| (e.name.as_str(), e.value.as_ref())).collect();
    ("application/x-www-form-urlencoded".into(), rt::http::form::urlencoded(&fields).into_bytes())
}

/// The fonts of the system, read once. A page has a copy of the list, not of the fonts.
fn fonts() -> FontContext {
    static FONTS: OnceLock<Collection> = OnceLock::new();
    let all = FONTS.get_or_init(|| {
        let mut c = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        let mut add = |name: &str| {
            let data = std::fs::read(format!("{}/{name}", font_dir())).unwrap_or_default();
            c.register_fonts(Blob::new(Arc::new(data)), None).into_iter().map(|f| f.0).collect::<Vec<_>>()
        };
        let sans = add("NotoSans-Regular.ttf");
        let mono = add("NotoSansMono-Regular.ttf");
        let mut others = add("NotoSansThai-Regular.ttf");
        others.extend(add("NotoSansCJK-Regular.otf"));
        add("NotoSans-Bold.ttf");
        add("NotoSansThai-Bold.ttf");
        c.register_fonts(Blob::new(Arc::new(blitz_dom::BULLET_FONT) as _), None);
        use GenericFamily::{Cursive, Fantasy, Monospace, SansSerif, Serif, SystemUi, UiMonospace, UiRounded, UiSansSerif, UiSerif};
        for g in [Serif, SansSerif, SystemUi, Cursive, Fantasy, UiSansSerif, UiSerif, UiRounded] {
            c.set_generic_families(g, sans.iter().chain(&others).copied());
        }
        for g in [Monospace, UiMonospace] {
            c.set_generic_families(g, mono.iter().chain(&others).copied());
        }
        c
    });
    FontContext { collection: all.clone(), source_cache: SourceCache::new_shared() }
}

fn font_dir() -> &'static str {
    // Tests run without a system.
    if cfg!(test) { concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts") } else { "/sys/fonts" }
}

/// The size of the window, in its own pixels, and how large to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub zoom: f32,
    pub dark: bool,
}

impl View {
    fn viewport(self) -> Viewport {
        let scheme = if self.dark { ColorScheme::Dark } else { ColorScheme::Light };
        let mut v = Viewport::new(self.width.max(1), self.height.max(1), self.scale, scheme);
        v.set_zoom(self.zoom);
        v
    }

    /// The size of the window in CSS pixels.
    fn css(self) -> (f32, f32) {
        let s = self.scale * self.zoom;
        (self.width as f32 / s, self.height as f32 / s)
    }
}

/// The scripts of a page, and which node of theirs is which one that is shown.
struct Scripts {
    host: ScriptHost,
    shown: Vec<Option<NodeId>>,
    known: HashMap<NodeId, usize>,
    /// Whether anything listens for an event, by its name: asking is slow.
    heard: HashMap<&'static str, bool>,
    /// A script wanted nothing else to happen.
    prevented: bool,
}

pub struct Page {
    pub url: String,
    /// Links count from here: the address of the page or what `<base>` says.
    pub base: String,
    dom: HtmlDocument,
    scripts: Scripts,
    shell: Arc<Shell>,
    began: Instant,
    view: View,
    /// Something changed since the last layout.
    stale: bool,
    /// Counts what changes the picture.
    pub version: u64,
    /// Parts stay in place while the page scrolls, so tiles cannot be kept.
    pub fixed: bool,
    /// Boxes that stay in sight (`position: sticky`), and how far they are from their place.
    stuck: Vec<(NodeId, f32)>,
    has_scripts: bool,
    /// The list that is open.
    pub list: Option<NodeId>,
    /// Where the window shows it from.
    placed: (f32, f32),
    /// The part of the page that the address names, until the page is there.
    part: Option<String>,
}

impl EventHandler for Scripts {
    fn handle_event(&mut self, chain: &[NodeId], event: &mut DomEvent, doc: &mut dyn Document, state: &mut EventState) {
        let name = event.name();
        // What one typed is known to the scripts before they hear of it.
        if matches!(event.data, DomEventData::Input(_) | DomEventData::Change(_))
            && let Some(&n) = self.known.get(&event.target)
        {
            let doc = doc.inner();
            let element = doc.get_node(event.target).and_then(|n| n.element_data());
            if let Some(on) = element.and_then(|e| e.checkbox_input_checked()) {
                self.host.set_checked(n, on);
            } else if let Some(input) = element.and_then(|e| e.text_input_data()) {
                self.host.set_value(n, &input.editor.raw_text().to_string());
            }
        }
        let host = &mut self.host;
        if !*self.heard.entry(name).or_insert_with(|| host.listens(name)) {
            return;
        }
        // The nearest node that the scripts know: boxes without a name are not in their tree.
        let Some(&n) = chain.iter().find_map(|n| self.known.get(n)) else { return };
        let num = |v: f32| js::Value::Num(f64::from(v).floor());
        let extra = match &event.data {
            DomEventData::Click(p)
            | DomEventData::DoubleClick(p)
            | DomEventData::ContextMenu(p)
            | DomEventData::MouseMove(p)
            | DomEventData::MouseDown(p)
            | DomEventData::MouseUp(p)
            | DomEventData::MouseOver(p)
            | DomEventData::MouseOut(p)
            | DomEventData::PointerMove(p)
            | DomEventData::PointerDown(p)
            | DomEventData::PointerUp(p) => vec![
                ("clientX", num(p.client_x())),
                ("clientY", num(p.client_y())),
                ("pageX", num(p.page_x())),
                ("pageY", num(p.page_y())),
                ("button", js::Value::Num(p.button as u8 as f64)),
                ("ctrlKey", js::Value::Bool(p.mods.ctrl())),
                ("shiftKey", js::Value::Bool(p.mods.shift())),
                ("altKey", js::Value::Bool(p.mods.alt())),
            ],
            DomEventData::KeyDown(k) | DomEventData::KeyUp(k) | DomEventData::KeyPress(k) => vec![
                ("key", js::Value::str(&k.key.to_string())),
                ("code", js::Value::str(&k.code.to_string())),
                ("keyCode", js::Value::Num(key_code(&k.key))),
                ("which", js::Value::Num(key_code(&k.key))),
                ("ctrlKey", js::Value::Bool(k.modifiers.ctrl())),
                ("shiftKey", js::Value::Bool(k.modifiers.shift())),
                ("altKey", js::Value::Bool(k.modifiers.alt())),
            ],
            _ => Vec::new(),
        };
        if self.host.dispatch(n, name, Some(&extra)) {
            state.prevent_default();
            self.prevented = true;
        }
        // It may have begun to listen for something else.
        self.heard.clear();
    }
}

/// The old number of a key, which many scripts still ask for.
fn key_code(key: &keyboard_types::Key) -> f64 {
    use keyboard_types::{Key, NamedKey as N};
    let n = match key {
        Key::Character(c) => c.chars().next().map_or(0, |c| c.to_ascii_uppercase() as u32),
        Key::Named(n) => match n {
            N::Backspace => 8,
            N::Tab => 9,
            N::Enter => 13,
            N::Escape => 27,
            N::PageUp => 33,
            N::PageDown => 34,
            N::End => 35,
            N::Home => 36,
            N::ArrowLeft => 37,
            N::ArrowUp => 38,
            N::ArrowRight => 39,
            N::ArrowDown => 40,
            N::Delete => 46,
            _ => 0,
        },
    };
    f64::from(n)
}

/// The name of an attribute as it is written.
fn attr_name(q: &QualName) -> String {
    match &q.prefix {
        Some(p) if !p.is_empty() => format!("{p}:{}", q.local),
        _ => q.local.to_string(),
    }
}

fn html_name(name: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(name))
}

/// Puts what is nested deeper than `DEPTH` beside its parent, as other browsers do. Style and
/// layout call themselves for every level.
fn flatten(dom: &mut BaseDocument) {
    let mut left = vec![(dom.root_node().id, 0)];
    while let Some((id, depth)) = left.pop() {
        let Some(node) = dom.get_node(id) else { continue };
        let children = node.children.to_vec();
        if depth < DEPTH {
            left.extend(children.into_iter().map(|c| (c, depth + 1)));
        } else if let Some(parent) = node.parent.filter(|_| !children.is_empty()) {
            let mut m = dom.mutate();
            match m.next_sibling_id(id) {
                Some(next) => m.insert_nodes_before(next, &children),
                None => m.append_children(parent, &children),
            }
            left.extend(children.into_iter().map(|c| (c, depth)));
        }
    }
}

/// A copy of the tree for the scripts.
fn copy(dom: &BaseDocument) -> (web::Document, Vec<Option<NodeId>>, HashMap<NodeId, usize>) {
    let mut doc = web::Document::new(web::Limits::default());
    let root = dom.root_node().id;
    let (mut shown, mut known) = (vec![Some(root)], HashMap::from([(root, 0)]));
    // Parents come before their children, and children in their order.
    let mut left: Vec<(NodeId, usize)> = dom.root_node().children.iter().rev().map(|c| (*c, 0)).collect();
    while let Some((id, parent)) = left.pop() {
        let Some(node) = dom.get_node(id) else { continue };
        let data = match &node.data {
            NodeData::Element(e) => web::dom::NodeData::Element {
                name: e.name.local.to_string(),
                attrs: e.attrs().iter().map(|a| web::dom::Attr { name: attr_name(&a.name), value: a.value.to_string() }).collect(),
            },
            NodeData::Text(t) => web::dom::NodeData::Text(t.content.clone()),
            NodeData::Comment { .. } => web::dom::NodeData::Comment(String::new()),
            _ => continue,
        };
        let n = doc.create(data);
        doc.append(parent, n);
        shown.push(Some(id));
        known.insert(id, n);
        left.extend(node.children.iter().rev().map(|c| (*c, n)));
    }
    (doc, shown, known)
}

impl Scripts {
    fn show(&mut self, n: usize, id: NodeId) {
        if self.shown.len() <= n {
            self.shown.resize(n + 1, None);
        }
        self.shown[n] = Some(id);
        self.known.insert(id, n);
    }

    fn shown(&self, n: usize) -> Option<NodeId> {
        self.shown.get(n).copied().flatten()
    }

    /// Makes the nodes that are new in the tree of the scripts, with all in them.
    fn make(&mut self, dom: &mut BaseDocument, n: usize, svg: bool) -> NodeId {
        let mut top = None;
        let mut left = vec![(n, None, svg, self.host.doc().depth(n))];
        while let Some((n, parent, svg, depth)) = left.pop() {
            let mut svg = svg;
            let id = match &self.host.doc().node(n).data {
                web::dom::NodeData::Element { name, attrs } => {
                    svg |= name == "svg";
                    let space = if svg { ns!(svg) } else { ns!(html) };
                    let attrs = attrs.iter().map(|a| Attribute { name: html_name(&a.name), value: a.value.as_str().into() }).collect();
                    let name = QualName::new(None, space, LocalName::from(name.as_str()));
                    dom.mutate().create_element(name, attrs)
                }
                web::dom::NodeData::Text(t) => dom.create_text_node(t),
                _ => dom.mutate().create_comment_node(""),
            };
            self.show(n, id);
            match parent {
                Some(p) => dom.mutate().append_children(p, &[id]),
                None => top = Some(id),
            }
            let doc = self.host.doc();
            if depth < DEPTH {
                let children: Vec<_> = doc.children(n).map(|c| (c, Some(id), svg && !doc.is_element(n, "foreignObject"), depth + 1)).collect();
                left.extend(children.into_iter().rev());
            }
        }
        top.expect("the first node has no parent")
    }

    /// Brings what the scripts changed into the tree that is shown.
    fn sync(&mut self, dom: &mut BaseDocument) {
        let mut left = vec![(0, 0)];
        while let Some((n, depth)) = left.pop() {
            let Some(id) = self.shown(n).filter(|_| depth <= DEPTH) else { continue };
            self.sync_node(dom, n, id);
            let want: Vec<usize> = self.host.doc().children(n).collect();
            // Nodes of this module are not known to the scripts and stay.
            let have: Vec<NodeId> = dom.get_node(id).map(|x| x.children.iter().copied().filter(|c| self.known.contains_key(c)).collect()).unwrap_or_default();
            if want.len() != have.len() || want.iter().zip(&have).any(|(w, h)| self.shown(*w) != Some(*h)) {
                self.sync_children(dom, id, &want, &have);
            }
            left.extend(want.into_iter().map(|w| (w, depth + 1)));
        }
    }

    fn sync_node(&self, dom: &mut BaseDocument, n: usize, id: NodeId) {
        match &self.host.doc().node(n).data {
            web::dom::NodeData::Element { attrs, .. } => {
                let Some(e) = dom.get_node(id).and_then(|x| x.element_data()) else { return };
                let have = e.attrs();
                let set: Vec<_> = attrs
                    .iter()
                    .filter_map(|a| {
                        let old = have.iter().find(|h| attr_name(&h.name) == a.name);
                        old.is_none_or(|h| *h.value != *a.value).then(|| (old.map_or_else(|| html_name(&a.name), |h| h.name.clone()), a.value.clone()))
                    })
                    .collect();
                let gone: Vec<_> = have
                    .iter()
                    .filter(|h| !h.name.local.starts_with(OWN) && !attrs.iter().any(|a| a.name == attr_name(&h.name)))
                    .map(|h| h.name.clone())
                    .collect();
                if set.is_empty() && gone.is_empty() {
                    return;
                }
                let mut m = dom.mutate();
                for (name, value) in set {
                    m.set_attribute(id, name, &value);
                }
                for name in gone {
                    m.clear_attribute(id, name);
                }
            }
            web::dom::NodeData::Text(t) => {
                if dom.get_node(id).and_then(|x| x.text_data()).is_some_and(|x| x.content != *t) {
                    dom.mutate().set_node_text(id, t);
                }
            }
            _ => {}
        }
    }

    fn sync_children(&mut self, dom: &mut BaseDocument, id: NodeId, want: &[usize], have: &[NodeId]) {
        let unwanted: Vec<NodeId> = have.iter().copied().filter(|h| !want.iter().any(|w| self.shown(*w) == Some(*h))).collect();
        for old in unwanted {
            let mut gone = vec![old];
            dom.mutate().remove_and_drop_node_with(old, &mut |n| gone.push(n));
            for g in gone {
                if let Some(n) = self.known.remove(&g) {
                    self.shown[n] = None;
                }
            }
        }
        let svg = dom.get_node(id).and_then(|x| x.element_data()).is_some_and(|e| e.name.ns == ns!(svg));
        let mut after = None;
        for &w in want.iter().rev() {
            let child = match self.shown(w).filter(|c| dom.get_node(*c).is_some()) {
                Some(c) => c,
                None => self.make(dom, w, svg),
            };
            let m = dom.mutate();
            let in_place = m.parent_id(child) == Some(id) && after.is_none_or(|a| m.next_sibling_id(child) == Some(a));
            drop(m);
            if !in_place {
                match after {
                    Some(a) => dom.mutate().insert_nodes_before(a, &[child]),
                    None => dom.mutate().append_children(id, &[child]),
                }
            }
            after = Some(child);
        }
    }
}

impl Page {
    /// Reads a page. What it needs is asked for through `net`. `wake` is called when something of
    /// it came.
    pub fn new(html: &str, url: &str, view: View, net: Arc<dyn NetProvider>, wake: impl Fn() + Send + Sync + 'static) -> Page {
        let address = if url.contains("://") { url.to_string() } else { format!("file://{}", if url.starts_with('/') { url } else { "/" }) };
        let shell = Arc::new(Shell { asked: Mutex::default(), redraw: AtomicBool::new(false), base: address.clone(), wake: Box::new(wake) });
        let config = DocumentConfig {
            viewport: Some(view.viewport()),
            base_url: Some(address),
            ua_stylesheets: vec![UserAgentStylesheet::default_sheet(), UserAgentStylesheet::parse(LOOK)],
            net_provider: Some(net),
            navigation_provider: Some(shell.clone()),
            shell_provider: Some(shell.clone()),
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            font_ctx: Some(fonts()),
            ..Default::default()
        };
        let mut dom = HtmlDocument::from_html(html, config);
        flatten(&mut dom);
        let (doc, shown, known) = copy(&dom);
        let base = doc.base_href().map_or_else(|| url.to_string(), |b| net::resolve(url, b));
        let has_scripts = doc.find("script").is_some()
            || doc.nodes.iter().any(|n| matches!(&n.data, web::dom::NodeData::Element { attrs, .. } if attrs.iter().any(|a| a.name.starts_with("on"))));
        let (w, h) = view.css();
        let mut host = ScriptHost::new(doc, url, (w as i32, h as i32), now_ms());
        host.dom().viewport = (w as i32, h as i32);
        host.dom().cookies = Some(web::script::Cookies { read: net::script_cookies, write: net::set_script_cookie });
        let scripts = Scripts { host, shown, known, heard: HashMap::new(), prevented: false };
        let mut page = Page {
            url: url.to_string(),
            base,
            dom,
            scripts,
            shell,
            began: Instant::now(),
            view,
            stale: true,
            version: 0,
            fixed: false,
            stuck: Vec::new(),
            has_scripts,
            list: None,
            placed: (0.0, 0.0),
            part: url.split_once('#').map(|(_, p)| percent(p)).filter(|p| !p.is_empty()),
        };
        page.mark_lists();
        page
    }

    fn now(&self) -> Timestamp {
        Timestamp::from_duration(self.began.elapsed())
    }

    pub fn title(&self) -> Option<String> {
        self.scripts.host.doc().title().filter(|t| !t.trim().is_empty())
    }

    /// The scripts from other files, with the address of each.
    pub fn script_sources(&self) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for s in self.scripts.host.doc().script_sources() {
            let url = net::resolve(&self.base, &s);
            if !all.contains(&url) {
                all.push(url);
            }
        }
        all
    }

    pub fn run_scripts(&mut self, texts: &HashMap<String, String>) {
        let base = self.base.clone();
        self.scripts.host.run_scripts(&mut |src| {
            let url = net::resolve(&base, src);
            let text = texts.get(&url).cloned();
            rt::println!("browser: script {}{}", if text.is_some() { "" } else { "not loaded " }, net::for_log(&url));
            text
        });
        self.after_scripts();
    }

    /// The tree and the fields follow what the scripts did.
    fn after_scripts(&mut self) {
        for line in self.scripts.host.take_console() {
            rt::println!("browser: js: {}", line);
        }
        if !self.scripts.host.take_dirty() {
            return;
        }
        self.scripts.heard.clear();
        self.scripts.sync(&mut self.dom);
        for (&id, &n) in &self.scripts.known {
            let Some(e) = self.dom.get_node(id).and_then(|x| x.element_data()) else { continue };
            if !matches!(&*e.name.local, "input" | "textarea") {
                continue;
            }
            if let Some(on) = self.scripts.host.checked(n) {
                if let Some(e) = self.dom.get_node_mut(id).and_then(|x| x.element_data_mut()) {
                    e.set_checkbox_input_checked(on);
                }
            } else if let Some(text) = self.scripts.host.value(n)
                && e.text_input_data().is_some_and(|t| t.editor.raw_text() != text)
            {
                self.dom.with_text_input(id, |mut d| {
                    d.select_all();
                    d.insert_or_replace_selection(&text);
                });
            }
        }
        self.mark_lists();
        self.stale = true;
    }

    /// The last thing the page told in a window of its own.
    pub fn take_alert(&mut self) -> Option<String> {
        self.scripts.host.dom().alerts.drain(..).next_back()
    }

    /// Where the page wants to go.
    pub fn take_go(&mut self) -> Option<Go> {
        if let Some(u) = self.scripts.host.dom().navigate.take() {
            let ask = Ask { from: Some(self.url.clone()), ..Ask::default() };
            return Some(Go { url: net::resolve(&self.base, &u), ask, new_tab: false });
        }
        loop {
            let go = {
                let mut asked = self.shell.asked();
                (!asked.go.is_empty()).then(|| asked.go.remove(0))
            }?;
            if let Some(code) = go.url.strip_prefix("javascript:") {
                let code = percent(code);
                self.scripts.host.run_task(&code);
                self.after_scripts();
                continue;
            }
            if let Some((_, part)) = go.url.split_once('#').filter(|(page, _)| go.ask.post.is_none() && !go.new_tab && same_page(page, &self.url)) {
                self.part = Some(percent(part));
                self.stale = true;
                continue;
            }
            return Some(Go { url: search::unwrap_redirect(&go.url).unwrap_or(go.url), ..go });
        }
    }

    pub fn take_copied(&self) -> Option<String> {
        self.shell.asked().copied.take()
    }

    /// Milliseconds until the scripts want to go on.
    pub fn next_timer(&self) -> Option<f64> {
        self.scripts.host.next_timer().map(|at| (at - now_ms()).max(0.0))
    }

    /// Runs what the scripts had put off until now.
    pub fn tick(&mut self) {
        if self.next_timer().is_some_and(|wait| wait <= 0.0) {
            self.scripts.host.tick(now_ms());
            self.after_scripts();
        }
    }

    /// Lays the page out for a window, if anything changed. False while what it cannot be shown
    /// without is on its way.
    pub fn resolve(&mut self, view: View) -> bool {
        if view != self.view {
            self.view = view;
            self.dom.set_viewport(view.viewport());
            let (w, h) = view.css();
            self.scripts.host.dom().viewport = (w as i32, h as i32);
            self.stale = true;
        }
        self.stale |= self.shell.redraw.swap(false, Ordering::AcqRel) | self.dom.is_animating();
        if !self.stale {
            return true;
        }
        for (id, moved) in std::mem::take(&mut self.stuck) {
            self.shift(id, -moved);
        }
        for _ in 0..ROUNDS {
            let now = self.now();
            self.dom.resolve_frame(now);
            if self.dom.has_pending_critical_resources() {
                return false;
            }
            if !self.dom.has_pending_events() {
                break;
            }
            EventDriver::new(&mut self.dom, &mut Hook(&mut self.scripts)).flush_pending_events();
            self.after_scripts();
        }
        self.stale = false;
        self.version += 1;
        self.find_fixed();
        self.stick();
        if self.has_scripts {
            self.tell_places();
        }
        true
    }

    pub fn is_animating(&self) -> bool {
        self.dom.is_animating()
    }

    fn find_fixed(&mut self) {
        use style::values::computed::PositionProperty as P;
        self.fixed = false;
        for (id, n) in self.dom.tree().iter().filter(|(_, n)| n.is_element()) {
            match n.primary_styles().map(|s| s.get_box().position) {
                Some(P::Sticky) => self.stuck.push((id, 0.0)),
                Some(P::Fixed) => self.fixed = true,
                _ => {}
            }
        }
        self.fixed |= !self.stuck.is_empty();
    }

    fn shift(&mut self, id: NodeId, by: f32) {
        if by != 0.0
            && let Some(n) = self.dom.get_node_mut(id).filter(|n| n.try_layout_data().is_some())
        {
            n.final_layout_mut().location.y += by;
            n.unrounded_layout_mut().location.y += by;
        }
    }

    /// Blitz lays sticky boxes out as if they were not. They are moved to where they are seen, but
    /// not out of the box that they are in.
    fn stick(&mut self) {
        for i in 0..self.stuck.len() {
            let (id, moved) = self.stuck[i];
            let to = self.stuck_at(id, moved).unwrap_or(0.0);
            self.shift(id, to - moved);
            self.stuck[i].1 = to;
        }
    }

    fn stuck_at(&self, id: NodeId, moved: f32) -> Option<f32> {
        let has_box = |id| self.dom.get_node(id).filter(|n| n.try_layout_data().is_some());
        let node = has_box(id)?;
        let l = node.final_layout();
        let (own, high) = (l.location.y - moved, l.size.height);
        let mut at = has_box(node.layout_parent.get()?)?;
        let p = at.final_layout();
        let up = p.border.top + p.padding.top - own;
        let down = p.size.height - p.border.bottom - p.padding.bottom - own - high;
        // Where it would be in the window, or in the box around it that scrolls.
        let (mut top, mut window) = (own, self.view.css().1);
        loop {
            let l = at.final_layout();
            let is_page = at.is_root_element() || at.data.is_element_with_tag_name(&local_name!("body"));
            top -= at.scroll_offset().y as f32;
            if !is_page && at.primary_styles().is_some_and(|s| s.get_box().overflow_y.is_scrollable()) {
                top -= l.border.top;
                window = l.size.height - l.border.top - l.border.bottom;
                break;
            }
            top += l.location.y;
            let Some(next) = at.layout_parent.get().and_then(has_box) else {
                top -= self.scroll().1;
                break;
            };
            at = next;
        }
        let style = node.primary_styles()?;
        let edge = |i: &style::values::computed::Inset| match i {
            style::values::generics::position::GenericInset::LengthPercentage(l) => Some(l.resolve(style::values::computed::CSSPixelLength::new(window)).px()),
            _ => None,
        };
        let place = style.get_position();
        if let Some(edge) = edge(&place.top) {
            return Some((edge - top).max(0.0).min(down.max(0.0)));
        }
        edge(&place.bottom).map(|edge| (window - edge - high - top).min(0.0).max(up.min(0.0)))
    }

    /// Scripts can ask where an element is.
    fn tell_places(&mut self) {
        let dom = &self.dom;
        let places = self.scripts.known.iter().filter(|(id, _)| dom.get_node(**id).is_some_and(|n| n.is_element())).filter_map(|(id, n)| {
            let r = dom.get_client_bounding_rect(*id)?;
            Some((*n, (r.x.round() as i32, r.y.round() as i32, r.width.round() as i32, r.height.round() as i32)))
        });
        let places = places.collect();
        self.scripts.host.dom().rects = places;
    }

    /// The size of all of it, in CSS pixels.
    pub fn size(&self) -> (f32, f32) {
        let (w, h) = self.view.css();
        let Some(root) = self.dom.try_root_element().filter(|r| r.try_layout_data().is_some()) else { return (w, h) };
        let size = root.final_layout().size;
        let over = root.scrollable_overflow();
        ((size.width).max(over.x1 as f32).max(w), (size.height).max(over.y1 as f32).max(h))
    }

    pub fn scroll(&self) -> (f32, f32) {
        let s = self.dom.viewport_scroll();
        (s.x as f32, s.y as f32)
    }

    /// Where the page moved to by itself, such as to a part of it that a link names.
    pub fn take_moved(&mut self) -> Option<(f32, f32)> {
        if let Some(part) = self.part.take() {
            self.dom.scroll_to_fragment(&part);
        }
        let now = self.scroll();
        let moved = (now.0 - self.placed.0).abs() > 0.5 || (now.1 - self.placed.1).abs() > 0.5;
        self.placed = now;
        moved.then_some(now)
    }

    /// The window shows the page from here.
    pub fn set_scroll(&mut self, x: f32, y: f32) {
        self.placed = (x, y);
        self.dom.set_viewport_scroll(blitz_dom::Point { x: f64::from(x), y: f64::from(y) });
        self.stick();
    }

    /// Draws `width` × `height` pixels of the window's own, from the place `top` CSS pixels down
    /// the page.
    pub fn draw(&mut self, out: &mut VelloCpuImageRenderer, width: u32, height: u32, top: f32) -> Vec<u8> {
        let at = self.scroll();
        self.set_scroll(at.0, top);
        out.resize(width, height);
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let dom = &mut self.dom;
        out.render(
            |scene| {
                let all = kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
                scene.fill(peniko::Fill::NonZero, kurbo::Affine::IDENTITY, peniko::Color::WHITE, None, &all, AntiAliasing::Enabled);
                blitz_paint::paint_scene(scene, dom, 1.0, width, height, 0, 0);
            },
            &mut pixels,
        );
        self.set_scroll(at.0, at.1);
        pixels
    }

    // ---- what one does

    /// Hands an event to the page: its scripts first, then what the element does by itself.
    /// Returns whether a script wants nothing else to happen.
    pub fn event(&mut self, data: UiEventData) -> bool {
        self.scripts.prevented = false;
        let when = self.now();
        let clicked = matches!(data, UiEventData::PointerUp(_));
        let moves = matches!(data, UiEventData::PointerMove(_) | UiEventData::PointerLeave(_));
        EventDriver::new(&mut self.dom, &mut Hook(&mut self.scripts)).handle_ui_event(UiEvent::new(data, when));
        if clicked {
            self.list = self.dom.get_hover_node_id().and_then(|n| self.up(n, "select")).filter(|_| !self.dom.has_text_selection());
        }
        self.after_scripts();
        // Something in the page may have scrolled.
        self.stick();
        // Where the pointer moves, Blitz says when that changes the page.
        self.stale |= !moves;
        self.scripts.prevented
    }

    /// Whether a script listens for keys.
    pub fn hears_keys(&mut self) -> bool {
        ["keydown", "keypress"].iter().any(|k| self.scripts.host.listens(k))
    }

    /// Whether the wheel moves something in the page under the pointer rather than the page.
    pub fn wheel_is_inside(&self, down: f32) -> bool {
        let mut at = self.dom.get_hover_node_id();
        while let Some(n) = at.and_then(|n| self.dom.get_node(n)) {
            if n.try_layout_data().is_some() && n.is_scroll_container() && !n.is_root_element() {
                let (room, now) = (f64::from(n.scroll_height() - n.client_height()), n.scroll_offset().y);
                if (down > 0.0 && now + 1.0 < room) || (down < 0.0 && now > 0.0) {
                    return true;
                }
            }
            at = n.parent;
        }
        false
    }

    /// The element itself or the nearest around it that has a name.
    fn up(&self, node: NodeId, name: &str) -> Option<NodeId> {
        self.dom.node_chain(node).into_iter().find(|n| self.dom.get_node(*n).and_then(|n| n.element_data()).is_some_and(|e| &*e.name.local == name))
    }

    /// The address of the link under the pointer.
    pub fn link(&self) -> Option<String> {
        let a = self.up(self.dom.get_hover_node_id()?, "a")?;
        let href = self.dom.get_node(a)?.attr(local_name!("href"))?.trim();
        if href.to_ascii_lowercase().starts_with("javascript:") {
            return None;
        }
        Some(search::unwrap_redirect(href).unwrap_or_else(|| net::resolve(&self.base, href)))
    }

    pub fn cursor(&self) -> Option<cursor_icon::CursorIcon> {
        self.dom.get_cursor()
    }

    /// Whether the keys write into a field, and where that is.
    pub fn field(&self) -> Option<Area> {
        let id = self.dom.get_focussed_node_id()?;
        self.dom.get_node(id)?.element_data()?.text_input_data()?;
        self.area(id)
    }

    pub fn has_focus(&self) -> bool {
        self.dom.get_focussed_node_id().is_some_and(|n| self.dom.get_node(n).is_some_and(|n| n.is_focussable()))
    }

    /// Where an element is in the window, in CSS pixels.
    fn area(&self, id: NodeId) -> Option<Area> {
        let r = self.dom.get_client_bounding_rect(id)?;
        Some(Area { x: r.x as f32, y: r.y as f32, w: r.width as f32, h: r.height as f32 })
    }

    // ---- text

    pub fn selected_text(&self) -> Option<String> {
        // Pictures stand as one letter between the others.
        self.dom.get_selected_text().map(|t| t.replace(OBJECT, ""))
    }

    fn select(&mut self, from: (NodeId, usize), to: (NodeId, usize)) {
        self.dom.set_text_selection(from.0, from.1, to.0, to.1);
        self.stale = true;
    }

    /// Every box with text, in the order of the page.
    fn texts(&self) -> Vec<(NodeId, &str)> {
        let mut all = Vec::new();
        let mut left = vec![self.dom.root_node().id];
        while let Some((id, node)) = left.pop().and_then(|id| Some((id, self.dom.get_node(id)?))) {
            if let Some(t) = node.element_data().and_then(|e| e.inline_layout_data.as_ref()).filter(|t| !t.text.is_empty()) {
                all.push((id, t.text.as_str()));
            }
            // Text beside blocks has a box of its own, which is only in the layout.
            match &*node.layout_children.borrow() {
                Some(children) => left.extend(children.iter().rev()),
                None => left.extend(node.children.iter().rev()),
            }
        }
        all
    }

    pub fn select_all(&mut self) {
        let texts = self.texts();
        if let (Some(a), Some(b)) = (texts.first(), texts.last()) {
            let (from, to) = ((a.0, 0), (b.0, b.1.len()));
            self.select(from, to);
        }
    }

    /// Selects the word at a place in the window, or the whole paragraph.
    pub fn select_at(&mut self, x: f32, y: f32, all: bool, word: impl Fn(&str, usize) -> (usize, usize)) {
        let Some((id, at)) = self.dom.find_text_position(x, y) else { return };
        let Some(text) = self.text_of(id) else { return };
        let (from, to) = if all { (0, text.len()) } else { word(text, at) };
        self.select((id, from), (id, to));
    }

    fn text_of(&self, id: NodeId) -> Option<&str> {
        Some(self.dom.get_node(id)?.element_data()?.inline_layout_data.as_ref()?.text.as_str())
    }

    /// Every place with these words, however the letters are written.
    pub fn find(&self, words: &str) -> Vec<Place> {
        let words = words.to_lowercase();
        let mut found = Vec::new();
        if words.is_empty() {
            return found;
        }
        for (id, text) in self.texts() {
            // Some letters have another length in lower case: keep where each came from.
            let (mut low, mut from) = (String::new(), Vec::new());
            for (i, c) in text.char_indices() {
                for l in c.to_lowercase() {
                    low.push(l);
                    from.resize(low.len(), i);
                }
            }
            from.push(text.len());
            found.extend(low.match_indices(&words).map(|(i, m)| (id, from[i], from[i + m.len()])));
        }
        found
    }

    /// Where some text is in the window, in CSS pixels: a box for each line.
    pub fn areas(&self, (id, from, to): Place) -> Vec<Area> {
        let Some(node) = self.dom.get_node(id) else { return Vec::new() };
        let (Some(text), Some(r)) = (node.element_data().and_then(|e| e.inline_layout_data.as_ref()), self.dom.get_client_bounding_rect(id)) else {
            return Vec::new();
        };
        let l = node.final_layout();
        let (x, y) = (r.x as f32 + l.border.left + l.padding.left, r.y as f32 + l.border.top + l.padding.top + text.block_offset);
        let scale = self.view.scale * self.view.zoom;
        let at = |i| Cursor::from_byte_index(&text.layout, i, Affinity::Downstream);
        let boxes = Selection::new(at(from), at(to)).geometry(&text.layout);
        boxes
            .into_iter()
            .map(|(b, _)| Area { x: x + b.x0 as f32 / scale, y: y + b.y0 as f32 / scale, w: (b.x1 - b.x0) as f32 / scale, h: (b.y1 - b.y0) as f32 / scale })
            .collect()
    }

    // ---- lists to choose from

    fn options(&self, list: NodeId) -> Vec<NodeId> {
        let mut all = Vec::new();
        let mut left = vec![list];
        while let Some(n) = left.pop().and_then(|n| self.dom.get_node(n)) {
            if n.data.is_element_with_tag_name(&local_name!("option")) {
                all.push(n.id);
            }
            left.extend(n.children.iter().rev());
        }
        all
    }

    /// Shows the chosen option of every list, and puts it where Blitz takes the values of a form.
    fn mark_lists(&mut self) {
        let lists: Vec<NodeId> = self.dom.tree().iter().filter(|(_, n)| n.data.is_element_with_tag_name(&local_name!("select"))).map(|(id, _)| id).collect();
        for list in lists {
            let options = self.options(list);
            let has = |id: &NodeId, name: &str| self.dom.get_node(*id).and_then(|n| n.element_data()).is_some_and(|e| e.has_attr(LocalName::from(name)));
            let on = options.iter().rfind(|o| has(o, "selected")).or(options.first()).copied();
            if options.iter().any(|o| has(o, "data-ochre-on") != (Some(*o) == on)) {
                self.mark(list, &options, on);
            }
        }
    }

    fn mark(&mut self, list: NodeId, options: &[NodeId], on: Option<NodeId>) {
        let value = on.map(|o| self.value_of(o)).unwrap_or_default();
        let name = self.dom.get_node(list).and_then(|n| n.attr(local_name!("name"))).map(str::to_string);
        let old = self
            .dom
            .get_node(list)
            .into_iter()
            .flat_map(|n| n.children.iter().copied())
            .find(|c| self.dom.get_node(*c).and_then(|n| n.element_data()).is_some_and(|e| e.has_attr(LocalName::from("data-ochre-value"))));
        let mark = html_name("data-ochre-on");
        let mut m = self.dom.mutate();
        for &o in options {
            if Some(o) == on { m.set_attribute(o, mark.clone(), "") } else { m.clear_attribute(o, mark.clone()) }
        }
        let Some(name) = name else { return };
        match old {
            Some(old) => m.set_attribute(old, html_name("value"), &value),
            None => {
                let attrs = [("type", "hidden"), ("name", &name), ("value", &value), ("data-ochre-value", "")];
                let attrs = attrs.map(|(n, v)| Attribute { name: html_name(n), value: v.into() }).to_vec();
                let field = m.create_element(QualName::new(None, ns!(html), local_name!("input")), attrs);
                m.append_children(list, &[field]);
            }
        }
    }

    fn value_of(&self, option: NodeId) -> String {
        let Some(n) = self.dom.get_node(option) else { return String::new() };
        n.attr(local_name!("value")).map_or_else(|| web::dom::collapse_ws(&n.text_content()).trim().to_string(), str::to_string)
    }

    /// The list that is open: where it is, its options, and which one is chosen.
    pub fn open_list(&self) -> Option<(Area, Vec<String>, Option<usize>)> {
        let options = self.options(self.list?);
        let on = |n: &NodeId| self.dom.get_node(*n).and_then(|n| n.element_data()).is_some_and(|e| e.has_attr(LocalName::from("data-ochre-on")));
        let names = options.iter().map(|o| self.dom.get_node(*o).map(|n| web::dom::collapse_ws(&n.text_content()).trim().to_string()).unwrap_or_default());
        Some((self.area(self.list?)?, names.collect(), options.iter().position(on)))
    }

    /// What a key does to the list that is open or has the focus. Returns whether it was for one.
    pub fn list_key(&mut self, key: ListKey) -> bool {
        let open = self.list;
        let Some(list) = open.or_else(|| self.up(self.dom.get_focussed_node_id()?, "select")) else { return false };
        match key {
            ListKey::Open => self.list = if open.is_some() { None } else { Some(list) },
            ListKey::Close => {
                self.list = None;
                return open.is_some();
            }
            ListKey::Move(by) => {
                self.list = Some(list);
                let (count, on) = self.open_list().map_or((0, None), |l| (l.1.len(), l.2));
                let to = on.map_or(0, |on| on.saturating_add_signed(by)).min(count.saturating_sub(1));
                if on != Some(to) {
                    self.choose(to);
                }
                self.list = open;
            }
        }
        true
    }

    /// Chooses from the open list.
    pub fn choose(&mut self, i: usize) {
        let Some(list) = self.list else { return };
        let options = self.options(list);
        let Some(&on) = options.get(i) else { return };
        self.mark(list, &options, Some(on));
        self.stale = true;
        let value = self.value_of(on);
        if let Some(&n) = self.scripts.known.get(&list) {
            self.scripts.host.set_value(n, &value);
            for kind in ["input", "change"] {
                self.scripts.host.dispatch(n, kind, None);
            }
            self.after_scripts();
        }
    }

    /// Fields that are empty, with what they say then: the place, the words and the letters' size.
    pub fn hints(&self) -> Vec<(Area, String, f32)> {
        let mut all = Vec::new();
        for (&id, _) in &self.scripts.known {
            let Some(n) = self.dom.get_node(id).filter(|n| n.try_layout_data().is_some()) else { continue };
            let Some(text) = n
                .element_data()
                .filter(|e| e.text_input_data().is_some_and(|t| t.editor.raw_text().is_empty()))
                .and_then(|e| e.attr(local_name!("placeholder")))
            else {
                continue;
            };
            let (Some(a), Some(style)) = (self.area(id), n.primary_styles()) else { continue };
            let l = n.final_layout();
            let (left, top) = (l.border.left + l.padding.left, l.border.top + l.padding.top);
            let area = Area { x: a.x + left, y: a.y + top, w: l.content_box_width(), h: l.content_box_height() };
            all.push((area, text.to_string(), style.get_font().font_size.computed_size().px()));
        }
        all
    }
}

#[derive(Clone, Copy)]
pub enum ListKey {
    Open,
    Close,
    Move(isize),
}

/// Lends the scripts to one event.
struct Hook<'a>(&'a mut Scripts);

impl EventHandler for &mut Hook<'_> {
    fn handle_event(&mut self, chain: &[NodeId], event: &mut DomEvent, doc: &mut dyn Document, state: &mut EventState) {
        self.0.handle_event(chain, event, doc, state);
    }
}

fn same_page(a: &str, b: &str) -> bool {
    a.trim_start_matches("file://") == b.split('#').next().unwrap_or(b).trim_start_matches("file://")
}

/// Text with `%20` and the like as the letters they stand for.
fn percent(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        match (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The time for scripts.
pub fn now_ms() -> f64 {
    rt::time::now_ms() as f64
}

/// How often a page with things that move is drawn.
pub const FRAME: Duration = Duration::from_millis(33);

#[cfg(test)]
mod tests {
    use blitz_traits::net::{DummyNetProvider, NetHandler, Request};

    use super::*;

    const VIEW: View = View { width: 600, height: 400, scale: 1.0, zoom: 1.0, dark: false };

    fn page(html: &str) -> Page {
        let mut p = Page::new(html, "http://a.b/c", VIEW, Arc::new(DummyNetProvider), || {});
        p.run_scripts(&HashMap::new());
        assert!(p.resolve(VIEW));
        p
    }

    fn text(p: &Page) -> String {
        p.texts().iter().map(|t| t.1.replace(OBJECT, "")).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn a_page_is_laid_out_and_found_in() {
        let mut p = page("<title>T</title><p>one TWO</p><div>beside<p>two <a href=/x>link</a></p></div>");
        assert_eq!(p.title().as_deref(), Some("T"));
        assert_eq!(text(&p), "one TWO|beside|two link");
        let found = p.find("two");
        assert_eq!(found.len(), 2);
        let a = p.areas(found[1])[0];
        assert!(a.w > 5.0 && a.h > 5.0 && a.y > p.areas(found[0])[0].y, "{a:?}");
        assert!(p.find("").is_empty() && p.find("three").is_empty());
        p.select_all();
        let s = p.selected_text().unwrap();
        assert!(s.contains("one") && s.contains("link"), "{s}");
    }

    #[test]
    fn letters_that_grow_in_lower_case_are_found_where_they_are() {
        let p = page("<p>İİ needle</p>");
        let f = p.find("needle");
        assert_eq!(f.iter().map(|f| (f.1, f.2)).collect::<Vec<_>>(), [(5, 11)]);
    }

    #[test]
    fn scripts_change_what_is_shown() {
        let p = page(
            "<ul id=l><li>a<li>b<li>c</ul><p id=p class=x>old</p><script>
             var l = document.getElementById('l');
             l.insertBefore(l.lastElementChild, l.firstElementChild);
             l.removeChild(l.lastElementChild);
             var n = document.createElement('li'); n.textContent = 'new'; l.appendChild(n);
             var p = document.getElementById('p'); p.textContent = 'text'; p.removeAttribute('class'); p.setAttribute('title', 't');
             var d = document.createElement('div'); d.innerHTML = 'tail <b>bold</b>'; document.body.appendChild(d);</script>",
        );
        assert_eq!(text(&p), "c|a|new|text|tail bold");
    }

    fn click(p: &mut Page, x: f32, y: f32) {
        use blitz_traits::events::*;
        for i in 0..3 {
            let down = i == 1;
            let e = BlitzPointerEvent {
                id: BlitzPointerId::MOUSE,
                is_primary: true,
                coords: PointerCoords { page_x: x, page_y: y, screen_x: x, screen_y: y, client_x: x, client_y: y },
                button: MouseEventButton::Main,
                buttons: if down { MouseEventButtons::Primary } else { MouseEventButtons::None },
                mods: Default::default(),
                details: Default::default(),
                element: Default::default(),
                active_pointers: Default::default(),
            };
            p.event(match i {
                0 => UiEventData::PointerMove(e),
                1 => UiEventData::PointerDown(e),
                _ => UiEventData::PointerUp(e),
            });
        }
        p.resolve(VIEW);
    }

    fn click_text(p: &mut Page, text: &str) {
        let a = p.areas(p.find(text)[0])[0];
        click(p, a.x + 0.5 * a.w, a.y + 0.5 * a.h);
    }

    #[test]
    fn links_go_where_they_say_unless_a_script_prevents_it() {
        let mut p = page(
            "<p><a href='../d?x=1'>first</a></p><p><a id=s href=/no>second</a></p><p><a href=/t target=_blank>third</a></p><script>document.getElementById('s').addEventListener('click', function(e) { e.preventDefault(); document.title = 'clicked' })</script>",
        );
        click_text(&mut p, "first");
        let go = p.take_go().expect("a link");
        assert_eq!((go.url.as_str(), go.new_tab), ("http://a.b/d?x=1", false));
        assert_eq!(p.link().as_deref(), Some("http://a.b/d?x=1"));
        click_text(&mut p, "second");
        assert!(p.take_go().is_none());
        assert_eq!(p.title().as_deref(), Some("clicked"));
        click_text(&mut p, "third");
        assert!(p.take_go().is_some_and(|g| g.new_tab));
    }

    #[test]
    fn a_form_sends_what_is_in_it() {
        let mut p = page(
            "<form action=/s><input name=q value='a b'><input type=checkbox name=c value=1 checked>
             <select name=z><option value=1>One<option value=2 selected>Two<option>Three</select><button>Send</button></form>",
        );
        p.list = p.dom.tree().iter().find(|(_, n)| n.data.is_element_with_tag_name(&local_name!("select"))).map(|n| n.0);
        assert_eq!(p.open_list().map(|l| (l.1, l.2)), Some((vec!["One".into(), "Two".into(), "Three".into()], Some(1))));
        p.choose(1);
        assert!(p.list_key(ListKey::Move(9)));
        assert_eq!(p.open_list().unwrap().2, Some(2));
        assert!(p.list_key(ListKey::Move(-9)) && p.list_key(ListKey::Move(2)));
        assert!(p.list_key(ListKey::Close) && p.list.is_none() && !p.list_key(ListKey::Close));
        p.resolve(VIEW);
        click_text(&mut p, "Send");
        assert_eq!(p.take_go().expect("the form").url, "http://a.b/s?q=a+b&c=1&z=Three");
    }

    #[test]
    fn a_long_page_is_drawn_in_parts() {
        let mut p = page("<body style='margin:0'><div style='height:2000px;background:#f00'></div><div style='height:50px;background:#00f'></div>");
        assert_eq!(p.size(), (600.0, 2050.0));
        assert!(!p.fixed);
        let mut out = VelloCpuImageRenderer::new(8, 8);
        let mut at = |p: &mut Page, top: f32| p.draw(&mut out, 100, 40, top)[..4].to_vec();
        assert_eq!(at(&mut p, 0.0), [255, 0, 0, 255]);
        assert_eq!(at(&mut p, 2005.0), [0, 0, 255, 255]);
        assert_eq!(p.scroll(), (0.0, 0.0));
        assert!(page("<div style='position:sticky;top:0'>x</div>").fixed);
    }

    #[test]
    fn sticky_boxes_stay_in_sight_as_long_as_their_parent() {
        let mut p = page(
            "<style>body{margin:0} b{display:block;height:20px;position:sticky}</style><div style='height:50px'></div>
             <div style='height:500px'><b id=t style='top:5px'>top</b></div><div style='height:2000px'></div><div><div style='height:300px'></div><b style='bottom:0'>end</b></div>",
        );
        let at = |p: &mut Page, scroll: f32, text: &str| {
            p.set_scroll(0.0, scroll);
            p.areas(p.find(text)[0])[0].y.round()
        };
        // Where they are in the window: 50 pixels down the page, 5 from the edge, and with the end of
        // the parent at 550.
        for (scroll, y) in [(0.0, 50.0), (40.0, 10.0), (100.0, 5.0), (540.0, -10.0), (0.0, 50.0)] {
            assert_eq!(at(&mut p, scroll, "top"), y, "{scroll}");
        }
        // The way from its place does not add up over layouts.
        p.set_scroll(0.0, 100.0);
        p.stale = true;
        p.resolve(VIEW);
        assert_eq!(at(&mut p, 100.0, "top"), 5.0);
        for (scroll, y) in [(2160.0, 390.0), (2300.0, 380.0), (2470.0, 380.0)] {
            assert_eq!(at(&mut p, scroll, "end"), y, "{scroll}");
        }
    }

    #[test]
    fn nothing_waits_for_what_never_comes() {
        struct Refuses;
        impl NetProvider for Refuses {
            fn fetch(&self, _: usize, r: Request, to: Box<dyn NetHandler>) {
                to.error(r.url.to_string(), "no".into());
            }
        }
        let mut p = Page::new("<link rel=stylesheet href=/a.css><img src=/a.png><p>x", "http://a.b/", VIEW, Arc::new(Refuses), || {});
        assert!(p.resolve(VIEW));
        assert_eq!(text(&p), "x");
    }

    #[test]
    fn damaged_pages_do_no_harm() {
        for html in [
            "",
            "<",
            "<!--",
            "<table><tr><td><table>",
            "<select><option",
            "<svg><path d='M0",
            "<p>a<script>x(",
            "<style>p{color:",
            "\u{0}\u{1}",
            "<a href='http://['>x</a>",
        ] {
            let mut p = page(html);
            click(&mut p, 5.0, 5.0);
            p.find("x");
            p.hints();
        }
        let deep = "<div>".repeat(3000);
        page(&deep);
    }
}
