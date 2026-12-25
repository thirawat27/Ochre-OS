//! A page: Blitz lays it out and draws it, and `libs/web/web` runs its scripts.
//!
//! The HTML is parsed once, by Blitz. The scripts work on a copy of that tree ([`web::Document`]);
//! after they ran, [`Page::sync`] brings what they changed back into the tree that is shown.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyrender::{AntiAliasing, ImageRenderer, PaintScene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::node::{ImageData, SpecialElementData};
use blitz_dom::{
    Attribute, BaseDocument, Document, DocumentConfig, EventDriver, EventHandler, LocalName, NodeData, NodeId, QualName, RestyleHint, ScrollBehavior,
    UserAgentStylesheet, local_name, ns,
};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::events::{DomEvent, DomEventData, EventState, MouseEventButton, UiEvent, UiEventData};
use blitz_traits::navigation::{NavigationOptions, NavigationProvider, NavigationTarget};
use blitz_traits::net::{Body, EntryValue, Method, NetProvider};
use blitz_traits::shell::{ClipboardError, ColorScheme, ShellProvider, Viewport};
use blitz_traits::time::Timestamp;
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use parley::{Affinity, Cursor, FontContext, GenericFamily, Selection};
use style::properties::{ComputedValues, PropertyDeclarationId, PropertyId};
use web::ScriptHost;
use web::script::Going;

use crate::canvas::{Picture, Shared};
use crate::loader::{Answer, Wish, Wishes};
use crate::net::{self, Ask};
use crate::search;
use crate::tab::Nav;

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
        let ask = Ask { post, from: Some(self.base.clone()), ..Ask::default() };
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
pub fn fonts() -> FontContext {
    static FONTS: OnceLock<Collection> = OnceLock::new();
    let all = FONTS.get_or_init(|| {
        let mut c = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        let mut add = |name: &str| {
            let data = font(name);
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

fn font(name: &str) -> &'static [u8] {
    if cfg!(test) {
        // Tests run without a system.
        return std::fs::read(format!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../assets/fonts/{}"), name)).unwrap_or_default().leak();
    }
    rt::shm::file(&format!("/sys/fonts/{name}")).unwrap_or_default()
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

/// The styles that the last layout gave the nodes of the scripts.
type Styles = Rc<RefCell<HashMap<usize, style::servo_arc::Arc<ComputedValues>>>>;

/// A property of a style as `getComputedStyle` gives it.
fn style_value(style: &ComputedValues, name: &str) -> Option<String> {
    let id = PropertyId::parse_enabled_for_all_content(name).ok()?;
    let value = |id: PropertyDeclarationId| style.computed_value_to_string(id);
    match id.as_shorthand() {
        // The four sides are one word if they are all the same.
        Ok(short) => {
            let mut all: Vec<String> = short.longhands().map(|l| value(PropertyDeclarationId::Longhand(l))).collect();
            if all.iter().all(|v| *v == all[0]) {
                all.truncate(1);
            }
            Some(all.join(" "))
        }
        Err(id) => Some(value(id)),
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
    /// The part of the page that a link goes to which was clicked.
    jump: Option<String>,
    /// Scripts that must run in this order, each with its address, and with its text once it came.
    in_order: VecDeque<(usize, Option<(String, Option<String>)>)>,
    styles: Styles,
    /// See [`ScriptHost::scopes`].
    scopes: BTreeMap<usize, String>,
    /// The texts of style sheets of shadow trees, and as they are shown.
    sheets: HashMap<usize, (String, Rc<str>)>,
    /// The places of the elements are not told since the page was scrolled.
    moved: Cell<bool>,
}

pub struct Page {
    pub url: String,
    /// Links count from here: the address of the page or what `<base>` says.
    pub base: String,
    dom: HtmlDocument,
    scripts: Scripts,
    canvases: Shared,
    shell: Arc<Shell>,
    began: Instant,
    /// When the last layout ended, and how long it took.
    drawn: (Instant, Duration),
    /// See [`paint_drawings`].
    painted: HashMap<NodeId, style::servo_arc::Arc<ComputedValues>>,
    view: View,
    /// Something changed since the last layout.
    stale: bool,
    /// Whether something in the page is another since styles were last found, and what is pointed at.
    changed: bool,
    pointed: Option<NodeId>,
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
    /// Where the button went down on text, or beside it.
    drag: Option<Drag>,
    /// How its scripts ask for what they need. Without it they get nothing.
    pub wishes: Option<Box<dyn Wishes>>,
}

/// A press that may become a selection.
struct Drag {
    place: (f32, f32),
    from: (NodeId, usize),
    /// It was on text that is not of a button or a field.
    on_text: bool,
    /// Blitz only begins a selection on an element inside the page.
    outside: bool,
}

impl EventHandler for Scripts {
    fn handle_event(&mut self, chain: &[NodeId], event: &mut DomEvent, doc: &mut dyn Document, state: &mut EventState) {
        self.tell(chain, event, doc, state);
        if matches!(event.data, DomEventData::Click(_)) && !self.prevented {
            self.jump = part_link(&doc.inner(), chain);
            if self.jump.is_some() {
                state.prevent_default();
            }
        }
    }
}

/// The address of the link in these nodes, if it leads to another part of the same page. Blitz
/// would only scroll there.
fn part_link(dom: &BaseDocument, chain: &[NodeId]) -> Option<String> {
    let link = chain.iter().filter_map(|n| dom.get_node(*n)).find(|n| n.data.is_element_with_tag_name(&local_name!("a")))?;
    if link.attr(local_name!("target")).is_some_and(|t| t.eq_ignore_ascii_case("_blank")) {
        return None;
    }
    let mut page = dom.base_url().clone();
    let to = page.join(link.attr(local_name!("href"))?).ok()?;
    page.set_fragment(to.fragment());
    (to.fragment().is_some() && page == to).then(|| to.into())
}

impl Scripts {
    fn tell(&mut self, chain: &[NodeId], event: &mut DomEvent, doc: &mut dyn Document, state: &mut EventState) {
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
        // A script that moved the focus has told of it already.
        match name {
            "focus" | "focusin" if self.known.get(&event.target).is_some_and(|n| host.focused() == Some(*n)) => return,
            "blur" | "focusout" if self.known.get(&event.target).is_some_and(|n| host.focused() != Some(*n)) => return,
            _ => {}
        }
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
            DomEventData::AnimationStart(a) | DomEventData::AnimationIteration(a) | DomEventData::AnimationEnd(a) | DomEventData::AnimationCancel(a) => vec![
                ("animationName", js::Value::str(&a.animation_name)),
                ("elapsedTime", js::Value::Num(f64::from(a.elapsed_time))),
                ("pseudoElement", js::Value::str(&a.pseudo_element)),
            ],
            DomEventData::TransitionRun(t) | DomEventData::TransitionStart(t) | DomEventData::TransitionEnd(t) | DomEventData::TransitionCancel(t) => vec![
                ("propertyName", js::Value::str(&t.property_name)),
                ("elapsedTime", js::Value::Num(f64::from(t.elapsed_time))),
                ("pseudoElement", js::Value::str(&t.pseudo_element)),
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

/// Puts what is in `noscript` elements into an attribute of theirs: scripts run here, so it is
/// text for them and nothing that is shown or loaded. Also returns the comments, which Blitz does
/// not keep.
fn hush(html: &str) -> (Cow<'_, str>, Vec<&str>) {
    let b = html.as_bytes();
    let find = |from: usize, what: &str| (from..(b.len() + 1).saturating_sub(what.len())).find(|&i| b[i..i + what.len()].eq_ignore_ascii_case(what.as_bytes()));
    let (mut out, mut done, mut i, mut comments) = (String::new(), 0, 0, Vec::new());
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"<!--") {
            // `<!-->` and `<!--->` are whole ones.
            let Some(end) = [2, 3].into_iter().map(|n| i + n).find(|&at| b[at..].starts_with(b"-->")).or_else(|| find(i + 4, "-->")) else {
                comments.push(&html[i + 4..]);
                break;
            };
            comments.push(html.get(i + 4..end).unwrap_or(""));
            i = end + 3;
            continue;
        }
        i += 1;
        // Other marks that are read as comments up to the next `>`.
        let from = match b.get(i) {
            Some(b'?') => Some(i),
            Some(b'!') if !b[i + 1..].get(..7).is_some_and(|w| w.eq_ignore_ascii_case(b"doctype") || w == b"[CDATA[") => Some(i + 1),
            Some(b'/') if b.get(i + 1).is_some_and(|c| !c.is_ascii_alphabetic() && *c != b'>') => Some(i + 1),
            _ => None,
        };
        if let Some(from) = from {
            i = find(from, ">").unwrap_or(b.len());
            comments.push(&html[from..i]);
            continue;
        }
        let name = &html[i..i + b[i..].iter().take_while(|c| c.is_ascii_alphanumeric()).count()];
        if name.is_empty() {
            continue;
        }
        // The end of the tag is not in a quoted value.
        let mut quote = None;
        while i < b.len() && (b[i] != b'>' || quote.is_some()) {
            match quote {
                Some(q) if b[i] == q => quote = None,
                None if matches!(b[i], b'"' | b'\'') && b[..i].trim_ascii_end().ends_with(b"=") => quote = Some(b[i]),
                _ => {}
            }
            i += 1;
        }
        let quiet = name.eq_ignore_ascii_case("noscript");
        if !quiet && !["script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes"].iter().any(|t| name.eq_ignore_ascii_case(t)) {
            continue;
        }
        let end = find(i, &format!("</{name}")).unwrap_or(b.len());
        if quiet && i < end {
            out.push_str(&html[done..i]);
            out.push_str(" data-ochre-noscript=\"");
            out.push_str(&html[i + 1..end].replace('&', "&amp;").replace('"', "&quot;"));
            out.push_str("\">");
            done = end;
        }
        i = end;
    }
    if done == 0 {
        return (Cow::Borrowed(html), comments);
    }
    out.push_str(&html[done..]);
    (Cow::Owned(out), comments)
}

/// Properties that style sheets may give the parts of a drawing.
const PAINT: [&str; 8] = ["fill", "stroke", "stroke-width", "fill-opacity", "stroke-opacity", "fill-rule", "stroke-linecap", "stroke-linejoin"];

/// Blitz draws a `svg` from its attributes alone. What style sheets say of its colors and lines is
/// put into attributes in the name space of SVG, which scripts do not see. Returns whether
/// something changed. `seen` has the styles that were looked at, of those that say something.
fn paint_drawings(dom: &mut BaseDocument, seen: &mut HashMap<NodeId, style::servo_arc::Arc<ComputedValues>>) -> bool {
    type Change = (NodeId, Vec<(&'static str, String)>);
    let svg = |name: &str| QualName::new(Some("svg".into()), ns!(svg), LocalName::from(name));
    let mut changes: Vec<Change> = Vec::new();
    let mut now = HashMap::new();
    for (id, node) in dom.tree().iter() {
        let Some(e) = node.element_data().filter(|e| e.name.ns == ns!(svg)) else { continue };
        let Some(style) = node.primary_styles() else { continue };
        let Some(above) = node.parent.and_then(|p| dom.get_node(p)).and_then(|p| p.primary_styles()) else { continue };
        let paint = |s: &ComputedValues| std::ptr::from_ref(s.get_inherited_svg());
        // Most say nothing of their own.
        let says = paint(&style) != paint(&above);
        let old = seen.get(&id).map(|s| paint(s));
        if says {
            now.insert(id, style.clone());
        }
        if old == says.then(|| paint(&style)) {
            continue;
        }
        let mut want = Vec::new();
        if says {
            for name in PAINT {
                let value = style_value(&style, name);
                if value != style_value(&above, name)
                    && let Some(value) = value
                {
                    // The address of a part of the page is a whole one here.
                    let value = match value.split_once('#').filter(|v| v.0.starts_with("url(")) {
                        Some((_, id)) => format!("url(#{}", id.replace('"', "")),
                        None => value.replace("currentcolor", "currentColor"),
                    };
                    want.push((name, value));
                }
            }
        }
        let have = e.attrs().iter().filter(|a| a.name.ns == ns!(svg));
        if !have.map(|a| (&*a.name.local, &*a.value)).eq(want.iter().map(|w| (w.0, w.1.as_str()))) {
            changes.push((id, want));
        }
    }
    *seen = now;
    let changed = !changes.is_empty();
    for (id, want) in changes {
        let Some(e) = dom.get_node(id).and_then(|n| n.element_data()) else { continue };
        let old: Vec<QualName> = e.attrs().iter().filter(|a| a.name.ns == ns!(svg)).map(|a| a.name.clone()).collect();
        // The first of two with the same name counts, so that of the page goes behind ours.
        let own: Vec<_> = e.attrs().iter().filter(|a| a.name.ns == ns!() && want.iter().any(|w| *w.0 == *a.name.local)).cloned().collect();
        let mut m = dom.mutate();
        old.into_iter().for_each(|name| m.clear_attribute(id, name));
        want.iter().for_each(|(name, value)| m.set_attribute(id, svg(name), value));
        for a in own {
            m.clear_attribute(id, a.name.clone());
            m.set_attribute(id, a.name, &a.value);
        }
    }
    changed
}

/// The attribute of what [`lend_parts`] adds.
const LENT: &str = "data-ochre-lent";
/// At most so many nodes are lent to all drawings of a page.
const MAX_LENT: usize = 20_000;

/// The ids that the attributes of an element of a drawing refer to.
fn refers_to(e: &blitz_dom::ElementData) -> Vec<String> {
    let link = |a: &Attribute| (*a.name.local == *"href").then(|| a.value.trim().strip_prefix('#').map(String::from)).flatten();
    let url = |a: &Attribute| {
        let (_, rest) = a.value.split_once("url(")?;
        Some(rest.split_once(')')?.0.trim_matches(['"', '\'', ' ']).strip_prefix('#')?.to_string())
    };
    e.attrs().iter().filter_map(|a| link(a).or_else(|| url(a))).filter(|id| !id.is_empty()).collect()
}

/// Blitz draws each `svg` alone. One that uses parts of another (such as a sheet of icons at the
/// top of the page) gets copies of them, which the scripts do not see.
fn lend_parts(dom: &mut BaseDocument) {
    let is_svg = |e: &blitz_dom::ElementData| e.name.ns == ns!(svg);
    let inside = |dom: &BaseDocument, top: NodeId| {
        let (mut left, mut all) = (vec![top], Vec::new());
        while let Some(id) = left.pop() {
            let Some(n) = dom.get_node(id) else { continue };
            if n.attr(LocalName::from(LENT)).is_none() {
                all.push(id);
                left.extend(n.children.iter().rev());
            }
        }
        all
    };
    // The drawings, and the parts with a name: the first with a name counts.
    let (mut drawings, mut parts) = (Vec::new(), HashMap::new());
    let mut left = vec![(dom.root_node().id, false)];
    while let Some((id, within)) = left.pop() {
        let Some(n) = dom.get_node(id) else { continue };
        let e = n.element_data().filter(|e| is_svg(e));
        if n.attr(LocalName::from(LENT)).is_some() {
            continue;
        }
        if let Some(name) = e.and_then(|_| n.attr(local_name!("id"))) {
            parts.entry(name.to_string()).or_insert(id);
        }
        let drawing = e.is_some_and(|e| *e.name.local == *"svg");
        if drawing && !within {
            drawings.push(id);
        }
        left.extend(n.children.iter().rev().map(|c| (*c, within || drawing)));
    }
    let mut lent = 0;
    for top in drawings {
        let own = inside(dom, top);
        let names = |dom: &BaseDocument, ids: &[NodeId]| -> HashSet<String> {
            ids.iter().filter_map(|id| dom.get_node(*id)?.attr(local_name!("id")).map(String::from)).collect()
        };
        let needs =
            |dom: &BaseDocument, ids: &[NodeId]| -> Vec<String> { ids.iter().filter_map(|id| dom.get_node(*id)?.element_data()).flat_map(refers_to).collect() };
        let mut left = needs(dom, &own);
        let mut there = if left.is_empty() { HashSet::new() } else { names(dom, &own) };
        let mut take = Vec::new();
        while let Some(name) = left.pop() {
            if there.contains(&name) {
                continue;
            }
            let Some(&part) = parts.get(&name) else { continue };
            // A part that this drawing is in cannot be in the drawing.
            let all = inside(dom, part);
            if all.contains(&top) || lent + all.len() > MAX_LENT {
                continue;
            }
            lent += all.len();
            there.insert(name);
            there.extend(names(dom, &all));
            left.extend(needs(dom, &all));
            take.push(part);
        }
        let mark = take.iter().map(|id| format!("{id:?}")).collect::<Vec<_>>().join(" ");
        let old =
            dom.get_node(top).and_then(|n| n.children.iter().copied().find(|c| dom.get_node(*c).is_some_and(|c| c.attr(LocalName::from(LENT)).is_some())));
        if old.and_then(|o| dom.get_node(o)?.attr(LocalName::from(LENT))).unwrap_or("") == mark {
            continue;
        }
        let mut m = dom.mutate();
        if let Some(old) = old {
            m.remove_and_drop_node(old);
        }
        if !take.is_empty() {
            let copies: Vec<NodeId> = take.into_iter().map(|part| m.deep_clone_node(part)).collect();
            let name = QualName::new(None, ns!(svg), LocalName::from("defs"));
            let defs = m.create_element(name, vec![Attribute { name: html_name(LENT), value: mark.as_str().into() }]);
            m.append_children(defs, &copies);
            m.append_children(top, &[defs]);
        }
    }
}

/// A copy of the tree for the scripts. What is in templates is for them alone and leaves the tree
/// that is shown.
fn copy(dom: &mut BaseDocument, comments: &[&str]) -> (web::Document, Vec<Option<NodeId>>, HashMap<NodeId, usize>) {
    let mut doc = web::Document::new(web::Limits::default());
    let root = dom.root_node().id;
    let (mut shown, mut known) = (vec![Some(root)], HashMap::from([(root, 0)]));
    let (mut templates, mut noted) = (Vec::new(), Vec::new());
    // Parents come before their children, and children in their order.
    let mut left: Vec<(NodeId, usize)> = dom.root_node().children.iter().rev().map(|c| (*c, 0)).collect();
    while let Some((id, parent)) = left.pop() {
        let Some(node) = dom.get_node(id) else { continue };
        let data = match &node.data {
            NodeData::Element(e) => web::dom::NodeData::Element {
                name: e.name.local.to_string(),
                attrs: e
                    .attrs()
                    .iter()
                    .filter(|a| &*a.name.local != "data-ochre-noscript")
                    .map(|a| web::dom::Attr { name: attr_name(&a.name), value: a.value.to_string() })
                    .collect(),
            },
            NodeData::Text(t) => web::dom::NodeData::Text(t.content.clone()),
            NodeData::Comment { .. } => {
                noted.push(shown.len());
                web::dom::NodeData::Comment(String::new())
            }
            _ => continue,
        };
        let n = doc.create(data);
        doc.append(parent, n);
        shown.push(Some(id));
        known.insert(id, n);
        if let Some(text) = node.element_data().and_then(|e| e.attrs().iter().find(|a| &*a.name.local == "data-ochre-noscript")) {
            let t = doc.create(web::dom::NodeData::Text(text.value.to_string()));
            doc.append(n, t);
            shown.push(None);
        }
        left.extend(node.children.iter().rev().map(|c| (*c, n)));
        if let Some(inside) = node.element_data().and_then(|e| e.template_contents) {
            templates.push(inside);
            left.extend(dom.get_node(inside).into_iter().flat_map(|t| t.children.iter().rev()).map(|c| (*c, n)));
        }
    }
    // They are in the order of the text, unless the page is written in a strange way.
    if noted.len() == comments.len() {
        for (n, text) in noted.into_iter().zip(comments) {
            doc.nodes[n].data = web::dom::NodeData::Comment(text.to_string());
        }
    }
    for t in templates.into_iter().rev() {
        let mut left = dom.get_node(t).map(|t| t.children.to_vec()).unwrap_or_default();
        while let Some(id) = left.pop() {
            left.extend(dom.get_node(id).into_iter().flat_map(|n| n.children.iter()));
            if let Some(n) = known.remove(&id) {
                shown[n] = None;
            }
        }
        dom.mutate().remove_and_drop_all_children(t);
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

    /// The attributes that tell which style sheets of shadow trees are for an element.
    fn marks(&self, n: usize) -> impl Iterator<Item = (&str, &str)> {
        let marks = if self.scopes.is_empty() { [None; 2] } else { self.host.marks(&self.scopes, n) };
        [web::css::scope::TREE, web::css::scope::HOST].into_iter().zip(marks).filter_map(|(k, v)| Some((k, v?)))
    }

    /// The text of a style sheet that is for one part of the page only, as it is shown.
    fn scoped(&mut self, n: usize) -> Option<Rc<str>> {
        let doc = self.host.doc();
        let web::dom::NodeData::Text(t) = &doc.node(n).data else { return None };
        let style = doc.node(n).parent.filter(|p| doc.is_element(*p, "style") && self.host.is_scoped(*p))?;
        if self.sheets.get(&n).is_none_or(|s| s.0 != *t) {
            self.sheets.insert(n, (t.clone(), web::css::scope::scope(t, &style.to_string()).into()));
        }
        Some(self.sheets[&n].1.clone())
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
            let scoped = self.scoped(n);
            let id = match &self.host.doc().node(n).data {
                web::dom::NodeData::Element { name, attrs } => {
                    svg |= name == "svg";
                    let space = if svg { ns!(svg) } else { ns!(html) };
                    let attrs = attrs.iter().map(|a| (a.name.as_str(), a.value.as_str())).chain(self.marks(n));
                    let attrs = attrs.map(|(k, v)| Attribute { name: html_name(k), value: v.into() }).collect();
                    let name = QualName::new(None, space, LocalName::from(name.as_str()));
                    dom.mutate().create_element(name, attrs)
                }
                web::dom::NodeData::Text(t) => dom.create_text_node(scoped.as_deref().unwrap_or(t)),
                _ => dom.mutate().create_comment_node(""),
            };
            self.show(n, id);
            match parent {
                Some(p) => dom.mutate().append_children(p, &[id]),
                None => top = Some(id),
            }
            if depth < DEPTH {
                let svg = svg && !self.host.doc().is_element(n, "foreignObject");
                left.extend(self.host.shown_children(n).into_iter().rev().map(|c| (c, Some(id), svg, depth + 1)));
            }
        }
        top.expect("the first node has no parent")
    }

    /// Brings what the scripts changed into the tree that is shown.
    fn sync(&mut self, dom: &mut BaseDocument) {
        self.scopes = self.host.scopes();
        let mut left = vec![(0, 0)];
        while let Some((n, depth)) = left.pop() {
            let Some(id) = self.shown(n).filter(|_| depth <= DEPTH) else { continue };
            self.sync_node(dom, n, id);
            let want = self.host.shown_children(n);
            // Nodes of this module are not known to the scripts and stay.
            let have: Vec<NodeId> = dom.get_node(id).map(|x| x.children.iter().copied().filter(|c| self.known.contains_key(c)).collect()).unwrap_or_default();
            if want.len() != have.len() || want.iter().zip(&have).any(|(w, h)| self.shown(*w) != Some(*h)) {
                self.sync_children(dom, id, &want, &have);
            }
            left.extend(want.into_iter().map(|w| (w, depth + 1)));
        }
    }

    fn sync_node(&mut self, dom: &mut BaseDocument, n: usize, id: NodeId) {
        let scoped = self.scoped(n);
        match &self.host.doc().node(n).data {
            web::dom::NodeData::Element { attrs, .. } => {
                let marks: Vec<(&str, &str)> = self.marks(n).collect();
                let Some(e) = dom.get_node(id).and_then(|x| x.element_data()) else { return };
                let have = e.attrs();
                let set: Vec<_> = attrs
                    .iter()
                    .map(|a| (a.name.as_str(), a.value.as_str()))
                    .chain(marks.iter().copied())
                    .filter_map(|(name, value)| {
                        let old = have.iter().find(|h| attr_name(&h.name) == name);
                        old.is_none_or(|h| *h.value != *value).then(|| (old.map_or_else(|| html_name(name), |h| h.name.clone()), value.to_string()))
                    })
                    .collect();
                let gone: Vec<_> = have
                    .iter()
                    .filter(|h| h.name.ns != ns!(svg) && !attrs.iter().any(|a| a.name == attr_name(&h.name)))
                    .filter(|h| match &*h.name.local {
                        own @ (web::css::scope::TREE | web::css::scope::HOST) => !marks.iter().any(|m| m.0 == own),
                        name => !name.starts_with(OWN),
                    })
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
                let t = scoped.as_deref().unwrap_or(t);
                if dom.get_node(id).and_then(|x| x.text_data()).is_some_and(|x| *x.content != *t) {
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
        // Blitz leaves it out; `ask_again` does what it lacks.
        style_config::set_pref!("layout.css.has-selector.enabled", true);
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
        let (text, comments) = hush(html);
        let mut dom = HtmlDocument::from_html(&text, config);
        flatten(&mut dom);
        let (doc, shown, known) = copy(&mut dom, &comments);
        lend_parts(&mut dom);
        let base = doc.base_href().map_or_else(|| url.to_string(), |b| net::resolve(url, b));
        let has_scripts = doc.find("script").is_some()
            || doc.nodes.iter().any(|n| matches!(&n.data, web::dom::NodeData::Element { attrs, .. } if attrs.iter().any(|a| a.name.starts_with("on"))));
        let (w, h) = view.css();
        let mut host = ScriptHost::new(doc, &shell.base, (w as i32, h as i32), now_ms());
        host.it.clock = Some(now_ms);
        host.it.tz_minutes = rt::config_get(abi::config::TZ_OFFSET) as i32;
        let styles = Styles::default();
        let seen = styles.clone();
        let d = host.dom();
        d.cookies = Some(web::script::Cookies { read: net::script_cookies, write: net::set_script_cookie });
        d.local = Some(net::LOCAL);
        d.random = Some(rt::random_fill);
        let canvases = Shared::default();
        d.canvas = Some(Box::new(canvases.clone()));
        d.computed = Some(Box::new(move |n, name| style_value(seen.borrow().get(&n)?, name)));
        let scripts = Scripts {
            host,
            shown,
            known,
            heard: HashMap::new(),
            prevented: false,
            jump: None,
            in_order: VecDeque::new(),
            styles,
            scopes: BTreeMap::new(),
            sheets: HashMap::new(),
            moved: Cell::new(false),
        };
        let mut page = Page {
            url: url.to_string(),
            base,
            dom,
            scripts,
            canvases,
            shell,
            began: Instant::now(),
            drawn: (Instant::now(), Duration::ZERO),
            painted: HashMap::new(),
            view,
            stale: true,
            changed: false,
            pointed: None,
            version: 0,
            fixed: false,
            stuck: Vec::new(),
            has_scripts,
            list: None,
            placed: (0.0, 0.0),
            part: url.split_once('#').map(|(_, p)| percent(p)).filter(|p| !p.is_empty()),
            drag: None,
            wishes: None,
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

    /// Errors of scripts are told with the calls that led to them.
    #[cfg(test)]
    pub fn show_stacks(&mut self) {
        self.scripts.host.it.show_stacks = true;
    }

    /// What the scripts asked for has come, or not.
    pub fn answer(&mut self, a: Answer) {
        let told = |loaded: bool, url: &str| rt::println!("browser: script {}{}", if loaded { "" } else { "not loaded " }, net::for_log(url));
        self.tell_moved();
        match a {
            Answer::Script(node, url, text) => {
                told(text.is_some(), &url);
                let all = &mut self.scripts.in_order;
                match all.iter_mut().find(|s| s.0 == node) {
                    Some(s) => s.1 = Some((url, text)),
                    None => self.scripts.host.finish_script(node, &url, text.as_deref()),
                }
                while let Some((node, Some((url, text)))) = self.scripts.in_order.pop_front_if(|s| s.1.is_some()) {
                    self.scripts.host.finish_script(node, &url, text.as_deref());
                }
            }
            Answer::Module(url, got) => {
                told(got.is_ok(), &url);
                if let Err(e) = &got {
                    rt::println!("browser: {}: {}", net::for_log(&url), e);
                }
                self.scripts.host.finish_module(&url, got.as_ref().ok().map(|(from, text)| (from.as_str(), text.as_str())));
            }
            Answer::Request(id, url, got) => {
                if let Err(e) = &got {
                    rt::println!("browser: request for {} failed: {}", net::for_log(&url), e);
                }
                self.scripts.host.finish_request(id, got);
            }
        }
        self.scripts.heard.clear();
        self.after_scripts();
    }

    /// Asks for what the scripts want by now.
    fn ask_for_more(&mut self) {
        let host = &mut self.scripts.host;
        let mut all = Vec::new();
        for w in host.take_scripts() {
            if w.in_order {
                self.scripts.in_order.push_back((w.node, None));
            }
            all.push(Wish::Script(w.node, net::resolve(&self.base, &w.src)));
        }
        all.extend(host.take_modules().into_iter().map(Wish::Module));
        all.extend(host.take_requests().into_iter().map(Wish::Request));
        let gone = host.take_aborted();
        if let Some(to) = &self.wishes {
            all.into_iter().for_each(|w| to.wish(w));
            gone.into_iter().for_each(|id| to.abort(id));
        }
    }

    /// The tree and the fields follow what the scripts did, and what they ask for is done.
    fn after_scripts(&mut self) {
        for line in self.scripts.host.take_console() {
            rt::println!("browser: js: {}", line);
        }
        self.ask_for_more();
        if self.scripts.host.take_dirty() {
            self.follow_tree();
        }
        self.show_canvases();
        // These need the tree as it is now.
        if let Some(to) = self.scripts.host.take_focus() {
            match to.and_then(|n| self.scripts.shown(n)) {
                Some(id) => {
                    self.dom.set_focus_to(id);
                }
                None => self.dom.clear_focus(),
            }
            self.stale = true;
        }
        for (form, by) in self.scripts.host.take_submits() {
            if let Some(form) = self.scripts.shown(form) {
                self.dom.submit_form(form, by.and_then(|b| self.scripts.shown(b)).unwrap_or(form));
                (self.shell.wake)();
            }
        }
        for (n, (x, y)) in self.scripts.host.take_box_scrolls() {
            if let Some(id) = self.scripts.shown(n) {
                self.dom.scroll_to(id, x, y, ScrollBehavior::Instant);
                self.stale = true;
            }
        }
        if let Some((x, y)) = self.scripts.host.take_scroll() {
            // The window hears of it from `take_moved`.
            self.dom.set_viewport_scroll(blitz_dom::Point { x: f64::from(x.max(0)), y: f64::from(y.max(0)) });
            self.stale = true;
        }
        if self.stale {
            (self.shell.wake)();
        }
    }

    /// The window shows what scripts drew since the last time.
    fn show_canvases(&mut self) {
        let shown = |n| self.scripts.shown(n).filter(|id| self.dom.get_node(*id).is_some());
        let changed = self.canvases.0.borrow_mut().take_changed(|n| shown(n).is_some());
        for (n, picture) in changed {
            let Some(id) = self.scripts.shown(n) else { continue };
            if let Some(e) = self.dom.get_node_mut(id).and_then(|x| x.element_data_mut()) {
                e.special_data = SpecialElementData::Image(Box::new(ImageData::Raster(picture)));
                self.stale = true;
            }
        }
    }

    /// Scripts draw the pictures of the page too.
    fn tell_pictures(&mut self) {
        let origin = |url: &str| web::url::Url::parse(url, None).map(|u| u.origin());
        let own = origin(&self.shell.base);
        let pictures = self.scripts.known.iter().filter_map(|(id, n)| {
            let e = self.dom.get_node(*id)?.element_data().filter(|e| e.is_html_img())?;
            let from = net::resolve(&self.base, e.attr(local_name!("src")).unwrap_or(""));
            Some((*n, Picture { image: e.raster_image_data()?.clone(), foreign: !from.starts_with("data:") && origin(&from) != own }))
        });
        self.canvases.0.borrow_mut().pictures = pictures.collect();
    }

    fn follow_tree(&mut self) {
        self.scripts.heard.clear();
        self.scripts.sync(&mut self.dom);
        lend_parts(&mut self.dom);
        let blank = |n| self.scripts.shown(n).and_then(|id| self.dom.get_node(id)?.element_data()).is_some_and(|e| e.raster_image_data().is_none());
        self.canvases.0.borrow_mut().show_again(blank);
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
        self.changed = true;
        self.stale = true;
    }

    /// Runs some code as a script of the page.
    pub fn run(&mut self, code: &str) {
        self.tell_moved();
        self.scripts.host.run_task(code);
        self.scripts.heard.clear();
        self.after_scripts();
    }

    /// The last thing the page told in a window of its own.
    pub fn take_alert(&mut self) -> Option<String> {
        self.scripts.host.dom().alerts.drain(..).next_back()
    }

    /// Where the page wants to go.
    pub fn take_go(&mut self) -> Option<Go> {
        while let Some((u, going)) = self.scripts.host.take_navigate() {
            if going == Going::Part {
                self.part = u.strip_prefix('#').map(percent);
                self.stale = true;
                continue;
            }
            let url = net::resolve(&self.base, &u);
            if going != Going::Reload && url.split_once('#').is_some_and(|(page, _)| same_page(page, &self.url)) {
                self.go_to_part(&url, going == Going::Replace);
                continue;
            }
            // To load the same page again adds nothing to the history.
            let nav = (going != Going::Push || url == self.url).then_some(Nav::Replace);
            let ask = Ask { from: Some(self.url.clone()), reload: going == Going::Reload, nav, ..Ask::default() };
            return Some(Go { url, ask, new_tab: false });
        }
        loop {
            let go = {
                let mut asked = self.shell.asked();
                (!asked.go.is_empty()).then(|| asked.go.remove(0))
            }?;
            if let Some(code) = go.url.strip_prefix("javascript:") {
                let code = percent(code);
                self.run(&code);
                continue;
            }
            if go.url.split_once('#').is_some_and(|(page, _)| go.ask.post.is_none() && !go.new_tab && same_page(page, &self.url)) {
                self.go_to_part(&go.url, false);
                continue;
            }
            return Some(Go { url: search::unwrap_redirect(&go.url).unwrap_or(go.url), ..go });
        }
    }

    /// Shows a part of this page, which has an address of its own.
    fn go_to_part(&mut self, url: &str, replace: bool) {
        self.scripts.host.go_to_part(url, replace);
        // Also if the address was this one before.
        self.part = url.split_once('#').map(|(_, p)| percent(p));
        self.stale = true;
        self.after_scripts();
    }

    /// Goes to another address of this page.
    pub fn go(&mut self, by: i32) {
        self.tell_moved();
        self.scripts.host.go(by);
        self.after_scripts();
    }

    /// See [`ScriptHost::take_travel`].
    pub fn take_travel(&mut self) -> Option<i32> {
        self.scripts.host.take_travel()
    }

    /// The addresses of this page, which one it has now, and whether a script added one. `None` if
    /// they are as they were.
    pub fn take_entries(&mut self) -> Option<(Vec<String>, usize, bool)> {
        let (all, at, added) = self.scripts.host.take_entries()?;
        self.url.clone_from(all.get(at)?);
        if self.scripts.host.doc().base_href().is_none() {
            self.base.clone_from(&self.url);
            if self.url.contains("://") {
                self.dom.set_base_url(&self.url);
            }
        }
        // Back to where a part was shown.
        if !added && let Some((_, part)) = self.url.split_once('#') {
            self.part = Some(percent(part));
            self.stale = true;
        }
        Some((all, at, added))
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
            self.tell_moved();
            self.scripts.host.tick(now_ms());
            self.scripts.heard.clear();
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
            let size = (w as i32, h as i32);
            if self.scripts.host.dom().viewport != size {
                self.scripts.host.resized(size);
                self.after_scripts();
            }
            self.stale = true;
        }
        self.stale |= self.shell.redraw.swap(false, Ordering::AcqRel);
        // What moves by itself takes a third of the time at most, so that a large page still answers.
        self.stale |= self.dom.is_animating() && self.drawn.0.elapsed() >= self.drawn.1 * 2;
        if !self.stale {
            return true;
        }
        let start = Instant::now();
        self.ask_again();
        for (id, moved) in std::mem::take(&mut self.stuck) {
            self.shift(id, -moved);
        }
        for _ in 0..ROUNDS {
            let now = self.now();
            self.dom.resolve_frame(now);
            if paint_drawings(&mut self.dom, &mut self.painted) {
                self.dom.resolve_frame(now);
            }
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
        self.drawn = (Instant::now(), start.elapsed());
        if self.has_scripts {
            self.tell_places();
        }
        true
    }

    pub fn is_animating(&self) -> bool {
        self.dom.is_animating()
    }

    /// Elements that a style sheet chooses by what is in them or after them (`:has`) are asked
    /// again when something changed. Where the pointer is counts only for the element itself:
    /// the rest of the page would be asked at each move.
    fn ask_again(&mut self) {
        use selectors::matching::ElementSelectorFlags as F;
        let pointed = self.dom.get_hover_node_id();
        let moved = std::mem::replace(&mut self.pointed, pointed) != pointed;
        let changed = std::mem::take(&mut self.changed);
        if !changed && !moved {
            return;
        }
        let mut again = Vec::new();
        for (id, n) in self.dom.tree().iter().filter(|(_, n)| n.is_element()) {
            let flags = n.selector_flags().get();
            if changed && flags.contains(F::ANCHORS_RELATIVE_SELECTOR_NON_SUBJECT) {
                // It may be before what is chosen, or around it.
                again.push((id, RestyleHint::restyle_subtree()));
                let after = n.parent.and_then(|p| self.dom.get_node(p)).into_iter().flat_map(|p| p.children.iter().skip_while(|c| **c != id).skip(1));
                again.extend(after.map(|c| (*c, RestyleHint::restyle_subtree())));
            } else if flags.contains(F::ANCHORS_RELATIVE_SELECTOR) {
                again.push((id, RestyleHint::RESTYLE_SELF));
            }
        }
        for (id, hint) in again {
            if let Some(n) = self.dom.get_node_mut(id).filter(|n| n.is_element()) {
                n.set_restyle_hint(hint);
            }
        }
    }

    /// The elements with animations that go on (for the tool that visits pages).
    #[cfg(test)]
    pub fn moving(&self) -> Vec<String> {
        let ids = self.dom.tree().iter().map(|(id, _)| id).filter(|id| self.dom.has_active_animations(*id));
        ids.filter_map(|id| Some(format!("{:?} {:?}", self.dom.get_node(id)?.element_data()?.name.local, self.dom.get_node(id)?.attr(local_name!("class")))))
            .collect()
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

    /// Scripts can ask where an element is, and how it looks.
    fn tell_places(&mut self) {
        let dom = &self.dom;
        {
            let mut styles = self.scripts.styles.borrow_mut();
            styles.clear();
            let style = |id: NodeId| Some(dom.get_node(id)?.primary_styles()?.clone());
            styles.extend(self.scripts.known.iter().filter_map(|(id, n)| Some((*n, style(*id)?))));
        }
        self.scripts.moved.set(true);
        self.tell_pictures();
        self.tell_moved();
        self.after_scripts();
    }

    /// Tells the scripts where everything is, if the page was scrolled since the last time.
    fn tell_moved(&mut self) {
        if !self.scripts.moved.replace(false) {
            return;
        }
        let dom = &self.dom;
        let places = self.scripts.known.iter().filter(|(id, _)| dom.get_node(**id).is_some_and(|n| n.is_element())).filter_map(|(id, n)| {
            let r = dom.get_client_bounding_rect(*id)?;
            Some((*n, (r.x.round() as i32, r.y.round() as i32, r.width.round() as i32, r.height.round() as i32)))
        });
        let places = places.collect();
        let boxes = self.scripts.known.iter().filter_map(|(id, n)| {
            let e = dom.get_node(*id).filter(|n| n.is_element() && n.try_layout_data().is_some())?;
            let (at, l) = (e.scroll_offset(), e.final_layout());
            let all = if e.is_root_element() { self.size() } else { (e.scroll_width(), e.scroll_height()) };
            let sizes = [all.0, all.1, l.border.left, l.border.top, e.client_width(), e.client_height()].map(|v| f64::from(v.round()));
            Some((*n, [at.x, at.y, sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], sizes[5]]))
        });
        let boxes = boxes.collect();
        self.scripts.host.dom().boxes = boxes;
        self.scripts.host.placed(places);
    }

    /// The size of all of it, in CSS pixels.
    pub fn size(&self) -> (f32, f32) {
        let (w, h) = self.view.css();
        let Some(root) = self.dom.try_root_element().filter(|r| r.try_layout_data().is_some()) else { return (w, h) };
        let layout = root.final_layout();
        let over = layout.scrollable_overflow_rect;
        // What a box cuts off does not make the page larger, but how `body` cuts is meant for the
        // window, which can be scrolled down.
        let body = root.children.iter().filter_map(|c| self.dom.get_node(*c)).find(|c| c.element_data().is_some_and(|e| e.name.local == local_name!("body")));
        let down = if body.is_some_and(|b| b.is_scroll_container()) { root.scrollable_overflow().y1 as f32 } else { over.bottom() };
        let mut size = (layout.size.width.max(over.right()).max(w), layout.size.height.max(down).max(h));
        // Boxes that are placed in the page as a whole.
        for n in root.hoisted_children.borrow().iter().filter_map(|c| self.dom.get_node(*c)) {
            if n.primary_styles().is_some_and(|s| s.get_box().position == style::values::computed::PositionProperty::Absolute) {
                let (l, cut) = (n.final_layout(), n.is_scroll_container());
                let over = if cut { (0.0, 0.0) } else { (l.scrollable_overflow_rect.right(), l.scrollable_overflow_rect.bottom()) };
                size.0 = size.0.max(l.location.x + l.size.width.max(over.0));
                size.1 = size.1.max(l.location.y + l.size.height.max(over.1));
            }
        }
        size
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
        self.show_from(x, y);
        let (x, y) = (x.round() as i32, y.round() as i32);
        if self.has_scripts && self.scripts.host.dom().scroll != (x, y) {
            self.scripts.moved.set(true);
            self.scripts.host.dom().scroll = (x, y);
            let host = &mut self.scripts.host;
            if host.is_looking() || *self.scripts.heard.entry("scroll").or_insert_with(|| host.listens("scroll")) {
                self.tell_moved();
                self.scripts.host.scrolled(x, y);
                self.after_scripts();
            }
        }
    }

    fn show_from(&mut self, x: f32, y: f32) {
        self.placed = (x, y);
        self.dom.set_viewport_scroll(blitz_dom::Point { x: f64::from(x), y: f64::from(y) });
        self.stick();
    }

    /// Draws `width` × `height` pixels of the window's own, from the place `top` CSS pixels down
    /// the page.
    pub fn draw(&mut self, out: &mut VelloCpuImageRenderer, width: u32, height: u32, top: f32) -> Vec<u8> {
        let at = self.scroll();
        self.show_from(at.0, top);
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
        self.show_from(at.0, at.1);
        pixels
    }

    // ---- what one does

    /// Hands an event to the page: its scripts first, then what the element does by itself.
    /// Returns whether a script wants nothing else to happen.
    pub fn event(&mut self, data: UiEventData) -> bool {
        self.scripts.prevented = false;
        self.tell_moved();
        let when = self.now();
        let clicked = matches!(data, UiEventData::PointerUp(_));
        let moves = matches!(data, UiEventData::PointerMove(_) | UiEventData::PointerLeave(_));
        let press = match &data {
            UiEventData::PointerDown(e) if e.button == MouseEventButton::Main => Some((e.client_x(), e.client_y())),
            _ => None,
        };
        let drag = match &data {
            UiEventData::PointerMove(e) if !e.buttons.is_empty() => Some((e.client_x(), e.client_y())),
            _ => None,
        };
        EventDriver::new(&mut self.dom, &mut Hook(&mut self.scripts)).handle_ui_event(UiEvent::new(data, when));
        self.changed |= !moves;
        if clicked {
            self.list = self.dom.get_hover_node_id().and_then(|n| self.up(n, "select")).filter(|_| !self.dom.has_text_selection());
        }
        if let Some((x, y)) = press {
            self.drag = (!self.scripts.prevented).then(|| self.press_at(x, y)).flatten();
        } else if let Some((x, y)) = drag {
            self.drag_to(x, y);
        } else if clicked {
            self.drag = None;
        }
        self.after_scripts();
        if let Some(url) = self.scripts.jump.take() {
            self.go_to_part(&url, false);
        }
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

    /// Whether a point of the window is on selected text.
    pub fn is_selected_at(&self, x: f32, y: f32) -> bool {
        let is_in = |a: Area| (a.x..a.x + a.w).contains(&x) && (a.y..a.y + a.h).contains(&y);
        self.dom.get_text_selection_ranges().into_iter().any(|r| self.areas(r).into_iter().any(is_in))
    }

    /// Whether one can write at a point of the window.
    pub fn is_field_at(&self, x: f32, y: f32) -> bool {
        let has_text = |n: NodeId| self.dom.get_node(n).and_then(|n| n.element_data()?.text_input_data()).is_some();
        self.dom.hit(x, y).is_some_and(|h| self.dom.node_chain(h.node_id).into_iter().any(has_text))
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

    /// What a press at this place may begin to select.
    fn press_at(&self, x: f32, y: f32) -> Option<Drag> {
        let outside = self.dom.get_hover_node_id().and_then(|n| self.dom.get_node(n)).is_none_or(|n| n.is_root_element() || n.parent.is_none());
        let from = self.dom.find_text_position(x, y);
        // Fields and buttons are pressed.
        let pressed = self.dom.get_hover_node_id().is_some_and(|n| ["button", "input", "textarea", "select", "img"].iter().any(|t| self.up(n, t).is_some()));
        if from.is_none() && !outside && pressed {
            return None;
        }
        Some(Drag { place: (x, y), from: from.or_else(|| self.nearest_text(x, y))?, on_text: from.is_some() && !pressed, outside })
    }

    /// Goes on with a selection where Blitz does not: in the empty places of the page.
    fn drag_to(&mut self, x: f32, y: f32) {
        let Some(d) = &self.drag else { return };
        let on_text = self.dom.find_text_position(x, y);
        if (x - d.place.0).abs().max((y - d.place.1).abs()) <= 2.0 || !(d.outside || on_text.is_none() && (d.on_text || self.dom.has_text_selection())) {
            return;
        }
        let from = d.from;
        if let Some(to) = on_text.or_else(|| self.nearest_text(x, y)) {
            self.select(from, to);
        }
    }

    /// The text closest to a place that has none: on the same line if there is one.
    fn nearest_text(&self, x: f32, y: f32) -> Option<(NodeId, usize)> {
        let beside = |at: f32, from: f32, long: f32| (from - at).max(at - from - long).max(0.0);
        let far = |a: &Area| (beside(y, a.y, a.h), beside(x, a.x, a.w));
        let (id, a) = self
            .texts()
            .into_iter()
            // A line with only a button or a picture has no letters.
            .filter(|(_, text)| text.chars().any(|c| c != OBJECT))
            .filter_map(|(id, _)| Some((id, self.area(id)?)))
            .filter(|(_, a)| a.w > 0.0 && a.h > 0.0)
            .min_by(|(_, a), (_, b)| far(a).partial_cmp(&far(b)).unwrap_or(std::cmp::Ordering::Equal))?;
        let end = self.text_of(id)?.len();
        // Above a text is before it, and under it is behind.
        if y < a.y || y >= a.y + a.h {
            return Some((id, if y < a.y { 0 } else { end }));
        }
        let inside = (x.clamp(a.x + 0.5, a.x + a.w - 0.5), y);
        Some(self.dom.find_text_position(inside.0, inside.1).filter(|(n, _)| *n == id).unwrap_or((id, if x < a.x { 0 } else { end })))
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
    // The clock of `rt` stands still where the tests run.
    #[cfg(test)]
    return std::time::UNIX_EPOCH.elapsed().map_or(0.0, |t| t.as_millis() as f64);
    #[cfg(not(test))]
    return rt::time::now_ms() as f64;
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
    fn a_page_is_as_large_as_what_can_be_seen() {
        // A long row in a box that cuts it off does not make the page wide.
        let row = |css: &str| page(&format!("<body style='margin:0'><div style='{css}'><p style='margin:0;width:5000px;height:900px'>x</p></div>")).size();
        assert_eq!(row("overflow:hidden;height:20px"), (600.0, 400.0));
        assert_eq!(row("overflow:auto"), (600.0, 900.0));
        assert_eq!(row(""), (5000.0, 900.0));
        assert_eq!(row("position:absolute;left:100px;top:50px"), (5100.0, 950.0));
        assert_eq!(page("<style>html,body{height:100%;margin:0;overflow-x:hidden}</style><p style='margin:0;height:900px'>x").size().1, 900.0);
    }
    /// The color of a dot of the page.
    fn dot(p: &mut Page, x: usize, y: usize) -> [u8; 3] {
        assert!(p.resolve(VIEW));
        let pixels = p.draw(&mut VelloCpuImageRenderer::new(8, 8), VIEW.width, VIEW.height, 0.0);
        let at = (y * VIEW.width as usize + x) * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    }
    #[test]
    fn an_aspect_ratio_makes_the_height_of_every_box() {
        // The two last ones have more in them than fits, and a height of their own.
        let mut p = page(
            "<style>body{margin:0;width:400px}.r{aspect-ratio:4;background:#00ff00}.f{display:flex}.g{display:grid}i{display:block;height:130px;width:9px}</style>\
             <div class=r>x</div><div class='r f'>x</div><div class='r g'>x</div><div class=f style='flex-direction:column'><a><div class='r f'>x</div></a></div>\
             <div class='r f'><i></i></div><div class='r f' style='height:50px'><i></i></div><p id=end>",
        );
        p.run("document.title=''");
        let mut tops = Vec::new();
        for (id, n) in p.dom.tree().iter() {
            if n.attr(local_name!("class")).is_some_and(|c| c.split(' ').any(|c| c == "r")) {
                tops.push(p.dom.get_client_bounding_rect(id).unwrap().height);
            }
        }
        tops.sort_by(f64::total_cmp);
        assert_eq!(tops, [50.0, 100.0, 100.0, 100.0, 100.0, 130.0]);
    }
    #[test]
    fn an_element_can_be_chosen_by_what_is_in_it() {
        let mut p = page(
            "<style>body{margin:0}div{height:20px;background:#ff0000}#a:not(:has(>b)){background:#00ff00}#c:has(i.on) ~ #d{background:#0000ff}\
             body:has(input:checked) #e{background:#00ff00}#f:has(u:hover){background:#00ff00}#f u{display:block;height:20px}</style>\
             <div id=a><!----></div><div id=c><i id=i></i></div><div id=d></div><div id=e></div><div id=f><u></u></div><input type=checkbox id=k>",
        );
        let red = [255, 0, 0];
        let rows = |p: &mut Page| [10, 50, 70].map(|y| dot(p, 10, y));
        assert_eq!(rows(&mut p), [[0, 255, 0], red, red]);
        // It follows what scripts put in and take out, however deep the change is.
        p.run("a.append(document.createElement('b'));i.className='on';k.checked=true");
        assert_eq!(rows(&mut p), [red, [0, 0, 255], [0, 255, 0]]);
        p.run("a.replaceChildren();i.className='';k.checked=false");
        assert_eq!(rows(&mut p), [[0, 255, 0], red, red]);
        // And the pointer, for the element itself.
        assert_eq!(dot(&mut p, 10, 90), red);
        drag(&mut p, (10.0, 90.0), (10.0, 90.0));
        assert_eq!(dot(&mut p, 10, 90), [0, 255, 0]);
    }
    #[test]
    fn style_sheets_paint_drawings() {
        let mut p = page(
            "<style>body{margin:0;color:#0000ff}svg{display:block}.a{fill:#ff0000}.b path{fill:#00ff00}.c{fill:currentColor}.d{fill:red}</style>\
             <svg class=a width=20 height=20><path d='M0 0h20v20h-20z'/></svg>\
             <svg class=b width=20 height=20><path fill='#123456' d='M0 0h20v20h-20z'/></svg>\
             <svg class=c width=20 height=20><path d='M0 0h20v20h-20z'/></svg>\
             <svg class=d width=20 height=20><path fill='#123456' d='M0 0h20v20h-20z'/></svg>\
             <svg id=e fill=none width=20 height=20><path d='M0 0h20v20h-20z'/></svg>",
        );
        let got = [10, 30, 50, 70, 90].map(|y| dot(&mut p, 10, y));
        assert_eq!(got, [[255, 0, 0], [0, 255, 0], [0, 0, 255], [0x12, 0x34, 0x56], [255, 255, 255]]);
        // They follow a class that a script sets and takes away, and scripts see only their own.
        p.run("e.setAttribute('class','a')");
        assert_eq!(dot(&mut p, 10, 90), [255, 0, 0]);
        p.run("e.setAttribute('class','');document.title=e.attributes.length+e.outerHTML.slice(0,60)");
        assert_eq!(dot(&mut p, 10, 90), [255, 255, 255]);
        assert_eq!(p.scripts.host.doc().title().as_deref(), Some("5<svg id=\"e\" fill=\"none\" width=\"20\" height=\"20\" class=\"\"><pat"));
    }
    #[test]
    fn drawings_use_parts_of_others() {
        let mut p = page(
            "<style>body{margin:0}svg{display:block}.g{fill:url(#g)}</style>\
             <svg style='display:none'><symbol id=i viewBox='0 0 10 10'><use href='#j'/></symbol><path id=j fill='red' d='M0 0h10v10h-10z'/>\
             <linearGradient id=g><stop stop-color='lime'/></linearGradient></svg>\
             <svg id=a width=20 height=20><use href='#i'/></svg><svg width=20 height=20><path fill='url(#g)' d='M0 0h20v20h-20z'/></svg>\
             <svg width=20 height=20><path class=g d='M0 0h20v20h-20z'/><linearGradient id=g><stop stop-color='blue'/></linearGradient></svg>\
             <svg width=20 height=20><use href='#late'/></svg><svg id=me width=20 height=20><use href='#me'/><use href='#none'/></svg>",
        );
        assert_eq!([10, 30, 50, 70].map(|y| dot(&mut p, 10, y)), [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]]);
        // One that a script brings later is found, and scripts do not see the copies.
        p.run("document.body.insertAdjacentHTML('beforeend','<svg hidden><path id=late fill=#00f d=\"M0 0h20v20h-20z\"/></svg>');document.title=a.innerHTML+document.querySelectorAll('#j').length");
        assert_eq!(dot(&mut p, 10, 70), [0, 0, 255]);
        assert_eq!(p.scripts.host.doc().title().as_deref(), Some("<use href=\"#i\"></use>1"));
        // Parts that use each other come to an end.
        let many: String = (0..300).map(|i| format!("<svg><g id=a{i}><use href='#a{}'/><use href='#a{}'/></g></svg>", (i + 1) % 300, (i + 7) % 300)).collect();
        page(&many);
    }
    #[test]
    fn a_button_is_as_wide_as_it_says() {
        let p = page("<button style='width:50px'>x</button>");
        let id = p.dom.query_selector("button").unwrap().unwrap();
        assert_eq!(p.dom.get_node(id).unwrap().final_layout().size.width, 50.0);
    }
    #[test]
    fn what_is_for_browsers_without_scripts_is_only_text() {
        assert_eq!(
            hush("<p title='<noscript>'>a<!-- <noscript> --><script>'<noscript>'</script></p>").0,
            "<p title='<noscript>'>a<!-- <noscript> --><script>'<noscript>'</script></p>"
        );
        assert_eq!(
            hush("<NoScript id=a><b c=\"&\"></NOSCRIPT>x<noscript").0,
            "<NoScript id=a data-ochre-noscript=\"<b c=&quot;&amp;&quot;>\"></NOSCRIPT>x<noscript"
        );
        // The style there does not count, and the picture does not end the head.
        let p = page(
            "<head><noscript><img src=a.png><style>#a{display:none}</style></noscript><title>t</title></head><body><noscript>no <i>scripts</i></noscript><p id=a>seen</p>\
             <script>const [x,y]=document.getElementsByTagName('noscript');\
             a.textContent=[x.parentNode.tagName,x.children.length,y.textContent,y.attributes.length].join()</script>",
        );
        assert_eq!(text(&p), "HEAD,0,no <i>scripts</i>,0");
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

    /// Presses the button at one place and lets it go at another.
    fn drag(p: &mut Page, from: (f32, f32), to: (f32, f32)) {
        use blitz_traits::events::*;
        for i in 0..4 {
            let down = i == 1 || i == 2;
            let (x, y) = if i < 2 { from } else { to };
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
                0 | 2 => UiEventData::PointerMove(e),
                1 => UiEventData::PointerDown(e),
                _ => UiEventData::PointerUp(e),
            });
        }
        p.resolve(VIEW);
    }

    fn click(p: &mut Page, x: f32, y: f32) {
        drag(p, (x, y), (x, y));
    }

    fn click_text(p: &mut Page, text: &str) {
        let a = p.areas(p.find(text)[0])[0];
        click(p, a.x + 0.5 * a.w, a.y + 0.5 * a.h);
    }

    #[test]
    fn dragging_selects_text_also_from_and_to_the_empty_places() {
        let mut p = page("<p>first line</p><p>second line</p><button>push</button>");
        let place = |p: &Page, text: &str| p.areas(p.find(text)[0])[0];
        let (a, b) = (place(&p, "first line"), place(&p, "second line"));
        let middle = |a: Area| a.y + 0.5 * a.h;
        // Inside a line.
        drag(&mut p, (a.x + 1.0, middle(a)), (a.x + a.w - 1.0, middle(a)));
        assert_eq!(p.selected_text().as_deref(), Some("first line"));
        // From the margin beside the text, which clears what was selected.
        drag(&mut p, (2.0, middle(a)), (2.0, middle(a)));
        assert_eq!(p.selected_text(), None);
        drag(&mut p, (2.0, middle(a)), (a.x + a.w - 1.0, middle(a)));
        assert_eq!(p.selected_text().as_deref(), Some("first line"));
        // To the empty place under the last line, and back up into the gap between the two.
        drag(&mut p, (a.x + 1.0, middle(a)), (300.0, 500.0));
        assert!(p.selected_text().is_some_and(|t| t.starts_with("first line") && t.contains("second line")), "{:?}", p.selected_text());
        drag(&mut p, (b.x + b.w - 1.0, middle(b)), (b.x + b.w - 1.0, b.y - 4.0));
        assert!(p.selected_text().is_some());
        // A button is pressed, not selected.
        drag(&mut p, (2.0, middle(a)), (2.0, middle(a)));
        click_text(&mut p, "push");
        assert_eq!(p.selected_text(), None);
    }

    #[test]
    fn selected_text_and_fields_are_found_under_the_pointer() {
        let mut p = page("<p>first line</p><p>second line</p><input value=x>");
        let place = |p: &Page, text: &str| p.areas(p.find(text)[0])[0];
        let (a, b) = (place(&p, "first line"), place(&p, "second line"));
        let middle = |a: Area| (a.x + 0.5 * a.w, a.y + 0.5 * a.h);
        assert!(!p.is_selected_at(middle(a).0, middle(a).1));
        drag(&mut p, (a.x + 1.0, middle(a).1), (a.x + a.w - 1.0, middle(a).1));
        assert!(p.is_selected_at(middle(a).0, middle(a).1) && !p.is_selected_at(middle(b).0, middle(b).1));
        assert!(!p.is_selected_at(a.x + a.w + 20.0, middle(a).1), "beside it nothing is selected");
        let field = p.dom.query_selector("input").unwrap().and_then(|n| p.area(n)).unwrap();
        assert!(p.is_field_at(middle(field).0, middle(field).1) && !p.is_field_at(middle(a).0, middle(a).1));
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

    /// What the scripts of a page want, and a small server for it.
    #[derive(Clone, Default)]
    struct Wanted(Rc<RefCell<(Vec<Wish>, Vec<u64>)>>);

    impl Wishes for Wanted {
        fn wish(&self, w: Wish) {
            self.0.borrow_mut().0.push(w);
        }

        fn abort(&self, id: u64) {
            self.0.borrow_mut().1.push(id);
        }
    }

    const FILES: [(&str, &str); 5] = [
        ("http://a.b/one.js", "log.push('one')"),
        ("http://a.b/two.js", "log.push('two')"),
        ("http://a.b/m.js", "import { n } from './n.js'; export function m() { return 'm' } log.push(n() + m())"),
        ("http://a.b/n.js", "import { m } from './m.js'; export function n() { return 'n' + m() }"),
        ("http://a.b/list.json", "[\"first\", \"second\"]"),
    ];

    /// Answers what the page wants by now, the last wish first.
    fn serve(p: &mut Page, wanted: &Wanted) -> usize {
        let all = std::mem::take(&mut wanted.0.borrow_mut().0);
        let count = all.len();
        let text = |url: &str| FILES.iter().find(|f| f.0 == url).map(|f| f.1.to_string());
        for w in all.into_iter().rev() {
            p.answer(match w {
                Wish::Script(node, url) => Answer::Script(node, url.clone(), text(&url)),
                Wish::Module(url) => Answer::Module(url.clone(), text(&url).map(|t| (url, t)).ok_or("none".into())),
                Wish::Request(r) => {
                    let got = web::fetch::run(&r, "http://a.b/c", &mut |m| {
                        let body = text(&m.url).unwrap_or_default().into_bytes();
                        Ok(web::fetch::Answer { status: 200, body, ..Default::default() })
                    });
                    Answer::Request(r.id, r.url, got)
                }
            });
        }
        count
    }

    fn live(html: &str) -> (Page, Wanted) {
        let mut p = Page::new(html, "http://a.b/c", VIEW, Arc::new(DummyNetProvider), || {});
        let wanted = Wanted::default();
        p.wishes = Some(Box::new(wanted.clone()));
        p.run_scripts(&HashMap::new());
        assert!(p.resolve(VIEW));
        (p, wanted)
    }

    fn js(p: &mut Page, code: &str) {
        p.run(code);
        p.resolve(VIEW);
    }

    /// The value of an expression, which goes through the title.
    fn value(p: &mut Page, code: &str) -> String {
        js(p, &format!("document.title = 'v' + ({code})"));
        p.title().unwrap()[1..].to_string()
    }

    #[test]
    fn a_page_builds_itself_from_what_it_loads() {
        let (mut p, wanted) = live(
            "<ul id=l></ul><p id=e></p><script>
             fetch('/list.json').then(r => r.json()).then(all => { for (const t of all) { const i = document.createElement('li'); i.textContent = t; l.append(i) } });
             fetch('http://other.test/x').catch(x => { e.textContent = x.name });</script>",
        );
        assert_eq!(serve(&mut p, &wanted), 2);
        assert!(p.resolve(VIEW));
        assert_eq!(text(&p), "first|second|TypeError");
        // What nobody waits for is dropped.
        js(
            &mut p,
            "const c = new AbortController(); fetch('/list.json', { signal: c.signal }).catch(x => { e.textContent = x.name }); setTimeout(() => c.abort(), 0)",
        );
        std::thread::sleep(Duration::from_millis(5));
        p.tick();
        assert!(p.resolve(VIEW));
        assert_eq!((wanted.0.borrow().1.len(), text(&p).as_str()), (1, "first|second|AbortError"));
        serve(&mut p, &wanted);
        p.resolve(VIEW);
        assert_eq!(text(&p), "first|second|AbortError");
    }

    #[test]
    fn a_page_from_a_file_has_an_address_too() {
        let mut p = Page::new("<p id=a></p>", "/home/x/y.html", VIEW, Arc::new(DummyNetProvider), || {});
        p.run_scripts(&HashMap::new());
        assert_eq!(
            value(&mut p, "location.href + ' ' + new URL('z.js', document.baseURI) + ' ' + new Request('data:,x').url"),
            "file:///home/x/y.html file:///home/x/z.js data:,x"
        );
        js(&mut p, "history.pushState(null, '', '#a')");
        assert_eq!(p.take_entries().map(|e| e.0), Some(vec!["file:///home/x/y.html".into(), "file:///home/x/y.html#a".into()]));
    }

    #[test]
    fn scripts_come_in_the_order_they_need() {
        let (mut p, wanted) = live(
            "<script>var log = []; for (const u of ['one.js', 'none.js', 'two.js']) { const s = document.createElement('script'); s.src = u; s.async = false; s.onerror = () => log.push('error'); document.head.append(s) }
             window.onload = () => log.push('load')</script><script type=module src=m.js></script>",
        );
        for _ in 0..3 {
            serve(&mut p, &wanted);
        }
        assert_eq!(value(&mut p, "log.join()"), "one,error,two,nmm,load");
    }

    #[test]
    fn focus_and_forms_follow_the_scripts() {
        let mut p = page(
            "<input id=a><form id=f action=/s><input id=b name=q value=x><button id=k name=k value=1>Go</button></form><script>var log = []; for (const e of [a, b]) for (const t of ['focus', 'blur']) e.addEventListener(t, () => log.push(e.id + t))</script>",
        );
        js(&mut p, "b.focus()");
        assert!(p.field().is_some());
        assert_eq!(value(&mut p, "log.join()"), "bfocus");
        let a = p.scripts.known.iter().find(|(_, n)| p.scripts.host.doc().attr(**n, "id") == Some("a")).map(|k| *k.0).unwrap();
        let at = p.area(a).unwrap();
        click(&mut p, at.x + 5.0, at.y + 5.0);
        assert_eq!(value(&mut p, "log.join() + document.activeElement.id"), "bfocus,bblur,afocusa");
        js(&mut p, "a.blur()");
        assert!(p.field().is_none());
        js(&mut p, "f.requestSubmit(k)");
        assert_eq!(p.take_go().expect("the form").url, "http://a.b/s?q=x&k=1");
        js(&mut p, "f.onsubmit = () => false; f.requestSubmit(k)");
        assert!(p.take_go().is_none());
    }

    #[test]
    fn scripts_know_where_things_are_and_how_they_look() {
        let mut p = page(
            "<style>body{margin:0;--own:7px} #a{height:1000px;color:#010203;padding:1px 2px} #b{height:50px;display:flex}</style><div id=a></div><div id=b></div>
             <script>var log = []; new IntersectionObserver(all => log.push(all[0].isIntersecting)).observe(b); addEventListener('scroll', () => log.push('scroll ' + scrollY)); addEventListener('resize', () => log.push('resize ' + innerWidth))</script>",
        );
        assert_eq!(
            value(
                &mut p,
                "[getComputedStyle(a).color, getComputedStyle(b).display, getComputedStyle(a).padding, getComputedStyle(document.body).getPropertyValue('--own').trim(), getComputedStyle(b).height].join('|')"
            ),
            "rgb(1, 2, 3)|flex|1px 2px 1px 2px|7px|50px"
        );
        assert_eq!(value(&mut p, "b.getBoundingClientRect().top"), "1002");
        p.set_scroll(0.0, 652.0);
        p.resolve(VIEW);
        assert_eq!(value(&mut p, "b.getBoundingClientRect().top + log.join()"), "350false,true,scroll 652");
        js(&mut p, "scrollTo(0, 10)");
        assert_eq!(p.take_moved(), Some((0.0, 10.0)));
        p.set_scroll(0.0, 10.0);
        assert!(p.resolve(View { width: 500, ..VIEW }));
        assert!(value(&mut p, "log.join()").ends_with("scroll 10,resize 500"));
    }

    #[test]
    fn shadow_trees_are_shown() {
        let p = page(
            "<x-a><b>light</b></x-a><script>customElements.define('x-a', class extends HTMLElement { connectedCallback() { this.attachShadow({ mode: 'open' }).innerHTML = '<p>before</p><slot></slot><p>after</p>' } })</script>",
        );
        assert_eq!(text(&p), "before|light|after");
    }

    #[test]
    fn scripts_find_what_is_in_templates_and_comments() {
        let mut p = page(
            "<!--a--><title>t</title><style>i{display:none}</style><p>x<!--b --> <!----><!--->y</p><template id=t><style>p{display:none}</style><b>in</b><!--c--><template><u>deep</u></template></template>\
             <table><?d><tr><td>z</table><script>'<!--no-->'</script><!x>",
        );
        assert_eq!(text(&p), "x y|z");
        assert_eq!(
            value(&mut p, "[t.content.childNodes.length,t.content.querySelector('b').textContent,t.childNodes.length,document.querySelector('b')].join()"),
            "4,in,0,"
        );
        assert_eq!(value(&mut p, "t.content.lastChild.content.firstChild.outerHTML"), "<u>deep</u>");
        let all =
            "const w=document.createTreeWalker(document,128),r=[t.content.childNodes[2].data];while(w.nextNode())r.push(w.currentNode.data);return r.join('|')";
        assert_eq!(value(&mut p, &format!("(()=>{{{all}}})()")), "c|a|b |||?d|x");
        js(&mut p, "document.body.append(t.content.cloneNode(true).querySelector('b'))");
        assert!(p.resolve(VIEW));
        assert_eq!(text(&p), "x y|z|in");
    }

    #[test]
    fn the_styles_of_a_shadow_tree_stay_in_it() {
        // The colors of all links and paragraphs, in the order of the page.
        let colors = |html: &str| {
            let mut p = page(&format!("<style>*{{color:#000}}x-a{{display:block}}</style>{html}"));
            js(&mut p, "0");
            assert!(p.resolve(VIEW));
            let ids = p.dom.query_selector_all("a,p").unwrap();
            ids.into_iter()
                .map(|id| style_value(p.dom.get_node(id).unwrap().primary_styles().as_ref().unwrap(), "color").unwrap())
                .map(|c| c.replace("rgb", ""))
                .collect::<Vec<_>>()
                .join("")
        };
        let (black, red, blue) = ("(0, 0, 0)", "(255, 0, 0)", "(0, 0, 255)");
        let css = "a{color:red} ::slotted(p){color:blue} @media all{p{color:red}}";
        // A tree that a script makes, one that takes a sheet over, and one that is written in the page.
        let made = format!(
            "<a>1</a><x-a id=e><p>2</p></x-a><script>e.attachShadow({{mode:'open'}}).innerHTML='<style>{css}</style><a>3</a><slot></slot><p>4</p>'</script>"
        );
        assert_eq!(colors(&made), [black, red, blue, red].concat());
        let taken = format!(
            "<a>1</a><x-a id=e></x-a><x-a id=f></x-a><script>const s=new CSSStyleSheet;s.replaceSync('{css}');\
             for(const x of [e,f])x.attachShadow({{mode:'open'}}).innerHTML='<a>2</a>';e.shadowRoot.adoptedStyleSheets.push(s)</script>"
        );
        assert_eq!(colors(&taken), [black, red, black].concat());
        assert_eq!(colors(&taken.replace("e.shadowRoot.ad", "document.ad")), [red, red, red].concat());
        let written = format!("<a>1</a><x-a><template shadowrootmode=open><style>{css}</style><a>2</a><slot></slot></template><p>3</p></x-a>");
        assert_eq!(colors(&written), [black, red, blue].concat());
    }

    #[test]
    fn a_page_has_addresses_of_its_own() {
        let mut p = page(
            "<a href=#part>jump</a><p id=part>x</p><script>var log = []; onpopstate = e => log.push('pop ' + JSON.stringify(e.state)); onhashchange = e => log.push('hash')</script>",
        );
        assert!(p.take_entries().is_none());
        js(&mut p, "history.pushState({ n: 1 }, '', '/new/place')");
        assert_eq!(p.take_entries(), Some((vec!["http://a.b/c".into(), "http://a.b/new/place".into()], 1, true)));
        assert_eq!((p.url.as_str(), p.base.as_str()), ("http://a.b/new/place", "http://a.b/new/place"));
        click_text(&mut p, "jump");
        assert!(p.take_go().is_none(), "the page stays");
        let (all, at, added) = p.take_entries().unwrap();
        assert_eq!((all[at].as_str(), at, added), ("http://a.b/new/place#part", 2, true));
        p.go(-1);
        assert_eq!(p.take_entries().map(|e| (e.1, e.2)), Some((1, false)));
        std::thread::sleep(Duration::from_millis(5));
        p.tick();
        assert_eq!(value(&mut p, "log.filter(x => x[0] === 'p').join()"), "pop {\"n\":1}");
        js(&mut p, "location.replace('/other')");
        let go = p.take_go().unwrap();
        assert_eq!((go.url.as_str(), go.ask.nav, go.ask.reload), ("http://a.b/other", Some(Nav::Replace), false));
        js(&mut p, "location.reload()");
        assert!(p.take_go().is_some_and(|g| g.ask.reload));
        js(&mut p, "history.go(-5)");
        assert_eq!(p.take_travel(), Some(-4), "from the first of its two");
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
    fn scripts_hear_which_animation_ended() {
        let mut p = page(
            "<style>@keyframes go { to { opacity: 0 } } #a { animation: go 20ms }</style><b id=a>x</b><i id=i></i><script>
             a.addEventListener('animationend', (e) => i.textContent = [e.constructor.name, e.animationName, e.elapsedTime > 0].join());</script>",
        );
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            p.resolve(VIEW);
        }
        assert_eq!(text(&p), "xAnimationEvent,go,true");
    }

    #[test]
    fn scripts_scroll_boxes() {
        let mut p = page(
            "<div id=b style='height:50px;overflow:auto'><p id=p style='height:500px;margin:0'>x</p></div><i id=i></i><script>
             b.onscroll = () => i.textContent = [b.scrollTop, b.scrollHeight, b.clientHeight].join();
             setTimeout(() => b.scrollTop = 120, 20);</script>",
        );
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            p.tick();
            p.resolve(VIEW);
        }
        assert_eq!(text(&p), "x|120,500,50");
        let id = p.dom.query_selector("#b").unwrap().unwrap();
        assert_eq!(p.dom.get_node(id).unwrap().scroll_offset().y, 120.0);
    }

    #[test]
    fn a_canvas_shows_what_scripts_draw() {
        let p = page(
            "<canvas id=c width=20 height=10></canvas><i id=i></i><script>
             var x = c.getContext('2d'), at = (l, t) => [...x.getImageData(l, t, 1, 1).data].join();
             x.fillStyle = 'red'; x.fillRect(0, 0, 10, 10);
             x.globalAlpha = 0.5; x.fillStyle = '#00f'; x.fillRect(10, 0, 5, 10); x.globalAlpha = 1;
             x.clearRect(0, 0, 5, 5);
             var o = document.createElement('canvas'); o.width = o.height = 2;
             var y = o.getContext('2d'); y.fillStyle = 'lime'; y.fillRect(0, 0, 2, 2);
             x.drawImage(o, 17, 0);
             i.textContent = [at(2, 2), at(2, 7), at(12, 5), at(18, 1), at(18, 5), at(-1, 0), c.toDataURL().slice(0, 26)].join(' ');</script>",
        );
        assert_eq!(text(&p), "0,0,0,0 255,0,0,255 0,0,255,128 0,255,0,255 0,0,0,0 0,0,0,0 data:image/png;base64,iVBO");
        let id = p.dom.query_selector("#c").unwrap().unwrap();
        let shown = p.dom.get_node(id).unwrap().element_data().unwrap().raster_image_data().unwrap();
        assert_eq!((shown.width, shown.height, &shown.data.data()[(20 * 7 + 2) * 4..][..4]), (20, 10, &[255, 0, 0, 255][..]));
    }

    #[test]
    fn lines_text_and_clips_are_drawn() {
        let p = page(
            "<canvas id=c width=100 height=100></canvas><i id=i></i><script>
             var x = c.getContext('2d'), n = (l, t, w, h) => x.getImageData(l, t, w, h).data.filter((v, i) => i % 4 == 3 && v > 200).length;
             x.scale(2, 2); x.lineWidth = 5; x.moveTo(0, 5); x.lineTo(50, 5); x.stroke();
             var line = n(0, 0, 100, 30);
             x.resetTransform(); x.clearRect(0, 0, 100, 100);
             x.save(); x.beginPath(); x.rect(0, 0, 10, 10); x.clip(); x.fillRect(5, 5, 50, 50); x.restore();
             var clip = n(0, 0, 100, 100);
             x.clearRect(0, 0, 100, 100); x.font = 'bold 40px sans-serif'; x.fillText('MM', 10, 60);
             var above = n(0, 0, 100, 62), below = n(0, 62, 100, 38), left = n(0, 0, 9, 100);
             i.textContent = [line, clip, above > 200, below, left, x.measureText('MM').width > 40].join();</script>",
        );
        assert_eq!(text(&p), "1000,25,true,0,0,true");
    }

    #[test]
    fn pictures_of_other_sites_stay_secret() {
        let mut p = page("<canvas id=c width=4 height=4></canvas><img id=a src='http://a.b/x.png'><img id=b src='http://c.d/x.png'><i id=i></i>");
        for id in ["#a", "#b"] {
            let id = p.dom.query_selector(id).unwrap().unwrap();
            let red = blitz_dom::node::RasterImageData::new(1, 1, Arc::new(vec![255, 0, 0, 255]));
            p.dom.get_node_mut(id).unwrap().element_data_mut().unwrap().special_data = SpecialElementData::Image(Box::new(ImageData::Raster(red)));
        }
        p.tell_pictures();
        let src = "var x = c.getContext('2d'); x.drawImage(a, 0, 0); var r = [...x.getImageData(0, 0, 1, 1).data].join();
                   x.drawImage(b, 1, 0); try { x.getImageData(0, 0, 1, 1); r += 'told' } catch (e) { r += e.name } r";
        let host = &mut p.scripts.host;
        let r = host.it.run(src).map(|v| host.it.to_display_string(&v));
        assert_eq!(r.ok().as_deref(), Some("255,0,0,255SecurityError"));
    }

    #[test]
    fn canvases_that_are_too_large_stay_empty() {
        let p = page(
            "<canvas id=c width=100000 height=100000></canvas><i id=i></i><script>
             var x = c.getContext('2d'); x.fillRect(0, 0, 9, 9); x.translate(1e300, 0); x.arc(1e308, 1e308, 1e308, 0, 9); x.lineWidth = 1e300; x.stroke();
             c.width = 10; c.height = 10; x.lineWidth = 3; x.setLineDash([1e-9]); x.moveTo(0, 0); x.lineTo(1e9, 1e9); x.stroke();
             i.textContent = x.getImageData(5, 5, 1, 1).data[3];</script>",
        );
        assert_eq!(text(&p), "255");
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
