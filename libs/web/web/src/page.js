// Interfaces of web pages that are easier to say in JavaScript than in Rust.
// `h` holds the prototypes of `script.rs` and functions for what is below them.
(function (h) {
"use strict";
const g = globalThis;
const { defineProperty, getOwnPropertyDescriptors } = Object;
const str = String;

// Copy methods and accessors from `from` without making them enumerable.
function add(to, from) {
    for (const [k, d] of Object.entries(getOwnPropertyDescriptors(from))) {
        d.enumerable = false;
        defineProperty(to, k, d);
    }
}
function hide(o, k, v) {
    defineProperty(o, k, { value: v, writable: true, enumerable: false, configurable: true });
}
function tag(proto, name) {
    defineProperty(proto, Symbol.toStringTag, { value: name, configurable: true });
}
// A global that scripts can test with `instanceof` but not construct.
function face(name, proto = {}, make = () => { throw new TypeError("Illegal constructor"); }) {
    const C = { [name]: function () { return make(new.target); } }[name];
    defineProperty(C, "prototype", { value: proto, writable: false });
    hide(proto, "constructor", C);
    tag(proto, name);
    // Like the prototypes, the constructors inherit from each other.
    const up = Object.getPrototypeOf(proto)?.constructor;
    if (up && up !== Object && up !== Array) Object.setPrototypeOf(C, up);
    hide(g, name, C);
    return C;
}
// Runs a callback of the page; what goes wrong in it stops nothing else.
function guard(f) {
    try {
        f();
    } catch (x) {
        h.report(x);
    }
}
// The parts of an address, in the order of `h.url`.
const PARTS = ["href", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash", "origin"];
const kebab = (s) => s.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());

// ---- events ----

hide(g, "DOMException", class DOMException extends Error {
    constructor(message = "", name = "Error") {
        super(message);
        hide(this, "name", str(name));
    }
});

class Event {
    constructor(type, init) {
        if (arguments.length === 0) throw new TypeError("Event needs a type");
        const o = init ?? {};
        this.type = str(type);
        this.target = this.currentTarget = null;
        this.eventPhase = 0;
        this.bubbles = !!o.bubbles;
        this.cancelable = !!o.cancelable;
        this.composed = !!o.composed;
        this.defaultPrevented = false;
        this.isTrusted = false;
        this.timeStamp = h.elapsed();
        for (const [k, v] of Object.entries(new.target.defaults ?? {})) this[k] = o[k] === undefined ? v : o[k];
    }
    preventDefault() { h.cancel(this); }
    stopPropagation() { h.stop(this, false); }
    stopImmediatePropagation() { h.stop(this, true); }
    get srcElement() { return this.target; }
    get returnValue() { return !this.defaultPrevented; }
    set returnValue(v) { if (!v) h.cancel(this); }
    get cancelBubble() { return false; }
    set cancelBubble(v) { if (v) h.stop(this, false); }
    composedPath() {
        const path = [];
        if (this.currentTarget === null) return path;
        for (let n = this.target; n && n !== g; n = n.parentNode) path.push(n);
        if (this.target === g || path.at(-1) === g.document) path.push(g);
        return path;
    }
    initEvent(type, bubbles = false, cancelable = false) {
        this.type = str(type);
        this.bubbles = !!bubbles;
        this.cancelable = !!cancelable;
        this.defaultPrevented = false;
    }
}
["NONE", "CAPTURING_PHASE", "AT_TARGET", "BUBBLING_PHASE"].forEach((k, i) => {
    defineProperty(Event, k, { value: i, enumerable: true });
    defineProperty(Event.prototype, k, { value: i, enumerable: true });
});
const ui = { view: null, detail: 0 };
const keys = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
const mouse = { ...ui, ...keys, screenX: 0, screenY: 0, clientX: 0, clientY: 0, button: 0, buttons: 0, relatedTarget: null };
const made = { DOMException: g.DOMException.prototype };
function event(name, base, defaults) {
    const C = { [name]: class extends base {} }[name];
    C.defaults = { ...base.defaults, ...defaults };
    hide(C, "defaults", C.defaults);
    // What an event made by the browser does not say has its usual value.
    for (const [k, v] of Object.entries(C.defaults)) defineProperty(C.prototype, k, { value: v, writable: true, configurable: true });
    tag(C.prototype, name);
    hide(g, name, C);
    made[name] = C.prototype;
    return C;
}
tag(Event.prototype, "Event");
hide(g, "Event", Event);
made.Event = Event.prototype;
const UIEvent = event("UIEvent", Event, ui);
const MouseEvent = event("MouseEvent", UIEvent, mouse);
add(MouseEvent.prototype, {
    get x() { return this.clientX; },
    get y() { return this.clientY; },
    get pageX() { return this.clientX + g.scrollX; },
    get pageY() { return this.clientY + g.scrollY; },
    get offsetX() { return this.clientX - (this.target?.getBoundingClientRect?.().left ?? 0); },
    get offsetY() { return this.clientY - (this.target?.getBoundingClientRect?.().top ?? 0); },
    get movementX() { return 0; },
    get movementY() { return 0; },
    getModifierState(k) { return !!this[{ Control: "ctrlKey", Shift: "shiftKey", Alt: "altKey", Meta: "metaKey" }[k]]; },
});
event("PointerEvent", MouseEvent, { pointerId: 0, width: 1, height: 1, pressure: 0, pointerType: "", isPrimary: false });
event("WheelEvent", MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 });
event("KeyboardEvent", UIEvent, { ...keys, key: "", code: "", location: 0, repeat: false, isComposing: false, keyCode: 0, charCode: 0, which: 0 });
add(g.KeyboardEvent.prototype, { getModifierState: MouseEvent.prototype.getModifierState });
event("InputEvent", UIEvent, { data: null, inputType: "", isComposing: false });
event("FocusEvent", UIEvent, { relatedTarget: null });
event("CompositionEvent", UIEvent, { data: "" });
event("DragEvent", MouseEvent, { dataTransfer: null });
event("SubmitEvent", Event, { submitter: null });
event("AnimationEvent", Event, { animationName: "", elapsedTime: 0, pseudoElement: "" });
event("TransitionEvent", Event, { propertyName: "", elapsedTime: 0, pseudoElement: "" });
event("ClipboardEvent", Event, { clipboardData: null });
event("CloseEvent", Event, { wasClean: false, code: 0, reason: "" });
event("PageTransitionEvent", Event, { persisted: false });
event("PromiseRejectionEvent", Event, { promise: null, reason: undefined });
event("ToggleEvent", Event, { oldState: "", newState: "" });
event("MediaQueryListEvent", Event, { media: "", matches: false });
event("BeforeUnloadEvent", Event, {});
event("FormDataEvent", Event, { formData: null });
event("PopStateEvent", Event, { state: null });
event("HashChangeEvent", Event, { oldURL: "", newURL: "" });
event("MessageEvent", Event, { data: null, origin: "", lastEventId: "", source: null });
event("ErrorEvent", Event, { message: "", filename: "", lineno: 0, colno: 0, error: undefined });
event("StorageEvent", Event, { key: null, oldValue: null, newValue: null, url: "", storageArea: null });
const CustomEvent = event("CustomEvent", Event, { detail: null });
add(CustomEvent.prototype, {
    initCustomEvent(type, bubbles, cancelable, detail = null) {
        this.initEvent(type, bubbles, cancelable);
        this.detail = detail;
    },
});

// `new EventTarget()` and classes that extend it: no tree, only a list.
const nodeMethods = { ...getOwnPropertyDescriptors(h.EventTarget) };
const lists = new WeakMap();
class EventTarget {
    constructor() { lists.set(this, []); }
    addEventListener(type, f, o) {
        const list = lists.get(this);
        if (!list) return nodeMethods.addEventListener.value.call(this, type, f, o);
        if (f == null) return;
        const capture = !!(typeof o === "object" ? o?.capture : o);
        type = str(type);
        if (list.length >= 10000) throw new RangeError("too many event listeners");
        if (!list.some((l) => l.type === type && l.f === f && l.capture === capture)) list.push({ type, f, capture, once: !!o?.once });
    }
    removeEventListener(type, f, o) {
        const list = lists.get(this);
        if (!list) return nodeMethods.removeEventListener.value.call(this, type, f, o);
        const capture = !!(typeof o === "object" ? o?.capture : o);
        const i = list.findIndex((l) => l.type === str(type) && l.f === f && l.capture === capture);
        if (i >= 0) list.splice(i, 1);
    }
    dispatchEvent(e) {
        const list = lists.get(this);
        if (!list) return nodeMethods.dispatchEvent.value.call(this, e);
        if (!(e instanceof Event)) throw new TypeError("parameter 1 is not of type 'Event'");
        e.target = e.currentTarget = this;
        const own = this["on" + e.type];
        if (typeof own === "function") guard(() => own.call(this, e));
        for (const l of list.slice()) {
            if (l.type !== e.type || !list.includes(l)) continue;
            if (l.once) list.splice(list.indexOf(l), 1);
            guard(() => typeof l.f === "function" ? l.f.call(this, e) : l.f.handleEvent(e));
        }
        e.currentTarget = null;
        return !e.defaultPrevented;
    }
}
tag(EventTarget.prototype, "EventTarget");
add(h.EventTarget, Object.fromEntries(["addEventListener", "removeEventListener", "dispatchEvent"].map((k) => [k, nodeMethods[k].value])));
for (const k of ["addEventListener", "removeEventListener", "dispatchEvent"]) hide(g, k, nodeMethods[k].value);
Object.setPrototypeOf(h.EventTarget, EventTarget.prototype);
hide(g, "EventTarget", EventTarget);

// ---- nodes ----

face("Node", h.Node);
["ELEMENT_NODE", 1, "TEXT_NODE", 3, "COMMENT_NODE", 8, "DOCUMENT_NODE", 9, "DOCUMENT_TYPE_NODE", 10, "DOCUMENT_FRAGMENT_NODE", 11,
    "DOCUMENT_POSITION_DISCONNECTED", 1, "DOCUMENT_POSITION_PRECEDING", 2, "DOCUMENT_POSITION_FOLLOWING", 4, "DOCUMENT_POSITION_CONTAINS", 8,
    "DOCUMENT_POSITION_CONTAINED_BY", 16].forEach((k, i, all) => {
    if (i % 2) return;
    for (const o of [g.Node, h.Node]) defineProperty(o, k, { value: all[i + 1], enumerable: true });
});
add(h.Node, {
    get ownerDocument() { return this === g.document ? null : g.document; },
    isSameNode(n) { return this === n; },
    isEqualNode(n) {
        return !!n && this.nodeType === n.nodeType && (this.outerHTML ?? this.textContent) === (n.outerHTML ?? n.textContent);
    },
    normalize() {
        for (const n of [...this.childNodes]) {
            if (n.nodeType !== 3) n.normalize();
            else if (n.data === "") n.remove();
            else if (n.previousSibling?.nodeType === 3) {
                n.previousSibling.data += n.data;
                n.remove();
            }
        }
    },
});
const data = {
    get data() { return this.nodeValue; },
    set data(v) { this.nodeValue = v; },
    get length() { return this.nodeValue.length; },
    appendData(s) { this.nodeValue += s; },
};
Object.assign(data, {
    insertData(i, s) { this.replaceData(i, 0, s); },
    deleteData(i, n) { this.replaceData(i, n, ""); },
    substringData(i, n) { return this.data.slice(i, i + n); },
    replaceData(i, n, s) {
        if (i > this.length) throw new DOMException("there is no such offset", "IndexSizeError");
        this.data = this.data.slice(0, i) + s + this.data.slice(i + n);
    },
});
const letters = Object.create(h.Node);
add(letters, data);
face("CharacterData", letters);
for (const p of [h.Text, h.Comment]) Object.setPrototypeOf(p, letters);
// Neither is in a page of HTML, but scripts look for them.
face("CDATASection", Object.create(h.Text));
face("ProcessingInstruction", Object.create(letters));
made.doctype = Object.create(h.Node);
face("DocumentType", made.doctype);
add(made.doctype, { get name() { return this.nodeName; }, publicId: "", systemId: "" });
hide(g, "Text", function Text(s = "") { return g.document.createTextNode(s); });
hide(g, "Comment", function Comment(s = "") { return g.document.createComment(s); });
hide(g, "DocumentFragment", function DocumentFragment() { return g.document.createDocumentFragment(); });
for (const k of ["Text", "Comment", "DocumentFragment"]) {
    g[k].prototype = h[k];
    hide(h[k], "constructor", g[k]);
    tag(h[k], k);
}
add(h.DocumentFragment, { getElementById(id) { return this.querySelector("#" + CSS.escape(id)); } });
face("NodeList", h.NodeList);
for (const k of ["HTMLCollection", "HTMLOptionsCollection", "HTMLFormControlsCollection", "RadioNodeList"]) hide(g, k, g.NodeList);
add(h.NodeList, {
    item(i) { return this[i] ?? null; },
    namedItem(n) { return this.find((e) => e.id === n || e.getAttribute("name") === n) ?? null; },
});

// ---- elements ----

face("Element", h.Element);
// Each kind of element has a prototype of its own; `script.rs` gives them to the elements.
const kinds = {};
const HTML = Object.create(h.Element), SVG = Object.create(h.Element);
// Only elements that a script defined can be made with `new` (see `tree.js`).
face("HTMLElement", HTML, (t) => h.construct(t));
face("SVGElement", SVG);
face("MathMLElement", kinds.math = Object.create(h.Element));
const protos = { HTML, SVG };
for (const k of ["Media", "Unknown"]) face(`HTML${k}Element`, protos[k] = Object.create(HTML));
for (const [k, tags] of Object.entries({ Anchor: "a", Area: "area", BR: "br", Base: "base", Body: "body", Button: "button", Canvas: "canvas", DList: "dl", Data: "data",
    DataList: "datalist", Details: "details", Dialog: "dialog", Div: "div", Embed: "embed", FieldSet: "fieldset", Font: "font", Form: "form", FrameSet: "frameset", Frame: "frame",
    HR: "hr", Head: "head", Heading: "h1 h2 h3 h4 h5 h6", Html: "html", IFrame: "iframe", Image: "img", Input: "input", LI: "li", Label: "label", Legend: "legend", Link: "link",
    Map: "map", Marquee: "marquee", Menu: "menu", Meta: "meta", Meter: "meter", Mod: "del ins", OList: "ol", Object: "object", OptGroup: "optgroup", Option: "option", Output: "output",
    Paragraph: "p", Param: "param", Picture: "picture", Pre: "pre listing xmp", Progress: "progress", Quote: "q blockquote", Script: "script", Select: "select", Slot: "slot",
    Source: "source", Span: "span", Style: "style", Table: "table", TableCaption: "caption", TableCell: "td th", TableCol: "col colgroup", TableRow: "tr", TableSection: "tbody thead tfoot",
    Template: "template", TextArea: "textarea", Time: "time", Title: "title", Track: "track", UList: "ul", Audio: "audio", Video: "video" })) {
    protos[k] = Object.create(/^(Audio|Video)$/.test(k) ? protos.Media : HTML);
    face(`HTML${k}Element`, protos[k], (t) => h.construct(t));
    for (const t of tags.split(" ")) kinds[t] = protos[k];
}
for (const t of ("abbr acronym address article aside b basefont bdi bdo big center cite code dd dfn dt em figcaption figure footer header hgroup i kbd main mark nav nobr noembed " +
    "noframes noscript plaintext rb rp rt rtc ruby s samp search section small strike strong sub summary sup tt u var wbr").split(" ")) kinds[t] = HTML;
face("SVGGraphicsElement", protos.Graphics = Object.create(SVG));
face("SVGGeometryElement", protos.Geometry = Object.create(protos.Graphics));
face("SVGGradientElement", protos.Gradient = Object.create(SVG));
for (const [up, names] of Object.entries({ Graphics: "svg:SVG g use image text a defs switch symbol tspan textPath foreignObject", Geometry: "path rect circle ellipse line polyline polygon",
    Gradient: "linearGradient radialGradient", SVG: "stop clipPath mask pattern marker title desc metadata style script filter animate animateMotion animateTransform set view" })) {
    for (const [t, k = { tspan: "TSpan" }[t] ?? t[0].toUpperCase() + t.slice(1)] of names.split(" ").map((n) => n.split(":"))) {
        face(`SVG${k}Element`, kinds["svg " + t] = Object.create(protos[up]));
    }
}

hide(g, "Image", function Image(w, hh) {
    const e = g.document.createElement("img");
    if (w !== undefined) e.width = w;
    if (hh !== undefined) e.height = hh;
    return e;
});
g.Image.prototype = protos.Image;
hide(g, "Option", function Option(text = "", value, selected) {
    const e = g.document.createElement("option");
    e.textContent = text;
    if (value !== undefined) e.value = value;
    if (selected) e.setAttribute("selected", "");
    return e;
});
g.Option.prototype = protos.Option;

// Properties that show an attribute.
function reflect(names, get, set) {
    for (const [k, a = k.toLowerCase()] of names.map((n) => n.split("="))) {
        defineProperty(h.Element, k, {
            get() { return get(this.getAttribute(a), this, a); },
            set(v) { set(this, a, v); },
            enumerable: true,
            configurable: true,
        });
    }
}
const put = (e, a, v) => e.setAttribute(a, v);
reflect(["id", "className=class", "title", "lang", "dir", "name", "alt", "rel", "placeholder", "htmlFor=for", "target", "pattern", "autocomplete", "accept",
    "content", "media", "max", "min", "step", "wrap", "label", "integrity", "referrerPolicy", "srcset", "sizes", "download",
    "slot", "accessKey", "enctype", "encoding=enctype", "align", "charset", "defaultValue=value", "hreflang", "ping", "coords", "shape", "useMap", "allow", "srcdoc", "scrolling", "frameBorder", "color",
    "face", "scope", "headers", "abbr", "dateTime", "kind", "srclang", "dirName", "httpEquiv=http-equiv", "nonce", "inputMode", "enterKeyHint", "autocapitalize", "formTarget", "formEnctype",
    "bgColor", "border", "cellPadding", "cellSpacing", "vAlign", "as", "fetchPriority", "event", "summary", "preload", "sandbox", "scheme",
    "acceptCharset=accept-charset"], (v) => v ?? "", put);
// Those that are null without an attribute.
const orNull = (e, a, v) => { if (v == null) e.removeAttribute(a); else e.setAttribute(a, v); };
reflect(["role", "crossOrigin", ...("Atomic AutoComplete Busy Checked ColCount ColIndex ColSpan Current Description Disabled Expanded HasPopup Hidden Invalid KeyShortcuts Label Level Live Modal " +
    "MultiLine MultiSelectable Orientation Placeholder PosInSet Pressed ReadOnly Required RoleDescription RowCount RowIndex RowSpan Selected SetSize Sort ValueMax ValueMin ValueNow ValueText")
    .split(" ").map((k) => `aria${k}=aria-${k.toLowerCase()}`)], (v) => v, orNull);
reflect(["loading"], (v) => /^lazy$/i.test(v) ? "lazy" : "eager", put);
reflect(["decoding"], (v) => /^(sync|async)$/i.test(v) ? v.toLowerCase() : "auto", put);
reflect(["href", "src", "action", "poster", "formAction", "cite", "data", "longDesc"], (v) => v === null ? "" : h.url(v, h.base())?.[0] ?? v, put);
reflect(["hidden", "disabled", "required", "readOnly", "multiple", "autofocus", "open", "controls", "loop", "autoplay", "defer",
    "noModule", "noValidate", "formNoValidate", "defaultChecked=checked", "defaultSelected=selected", "reversed", "allowFullscreen", "inert", "isMap", "playsInline", "defaultMuted=muted", "default",
    "noWrap", "compact", "noShade"],
    (v) => v !== null, (e, a, v) => { if (v) e.setAttribute(a, ""); else e.removeAttribute(a); });
// A script that must not be `async` runs in the order it was put into the page.
defineProperty(h.Element, "async", {
    get() { return this.hasAttribute("async"); },
    set(v) {
        if (v) this.setAttribute("async", "");
        else this.removeAttribute("async");
        h.inOrder(this, !v);
    },
    enumerable: true,
    configurable: true,
});
const number = (other) => (v) => { const n = parseInt(v, 10); return isNaN(n) ? other : n; };
reflect(["maxLength", "minLength"], number(-1), put);
reflect(["colSpan", "rowSpan"], number(1), put);
reflect(["size", "cols", "start", "span", "hspace", "vspace"], number(0), put);
reflect(["width", "height"], (v, e, a) => number(e[a === "width" ? "offsetWidth" : "offsetHeight"])(v), put);
reflect(["tabIndex"], (v, e) => number(/^(A|BUTTON|INPUT|SELECT|TEXTAREA|IFRAME)$/.test(e.tagName) ? 0 : -1)(v), put);
reflect(["type"], (v, e) => {
    const t = (v ?? "").toLowerCase();
    if (e.tagName === "INPUT") return t || "text";
    if (e.tagName === "BUTTON") return t === "button" || t === "reset" ? t : "submit";
    if (e.tagName === "SELECT") return e.multiple ? "select-multiple" : "select-one";
    return e.tagName === "TEXTAREA" ? "textarea" : v ?? "";
}, put);
reflect(["method", "formMethod"], (v) => /^(post|dialog)$/i.test(v) ? v.toLowerCase() : "get", put);

class DOMTokenList {
    #e;
    #a;
    constructor(e, a) { this.#e = e; this.#a = a; }
    #all() { return [...new Set((this.#e.getAttribute(this.#a) ?? "").split(/[ \t\n\f\r]+/).filter(Boolean))]; }
    #put(all) { this.#e.setAttribute(this.#a, all.join(" ")); }
    static #check(t) {
        t = str(t);
        if (t === "") throw new DOMException("the token must not be empty", "SyntaxError");
        if (/[ \t\n\f\r]/.test(t)) throw new DOMException("the token must not contain white space", "InvalidCharacterError");
        return t;
    }
    add(...t) {
        const all = this.#all(), n = all.length;
        for (const x of t.map(DOMTokenList.#check)) if (!all.includes(x)) all.push(x);
        if (all.length !== n) this.#put(all);
    }
    remove(...t) {
        const all = this.#all(), gone = t.map(DOMTokenList.#check), left = all.filter((x) => !gone.includes(x));
        if (left.length !== all.length) this.#put(left);
    }
    toggle(t, force) {
        const now = this.contains(DOMTokenList.#check(t)), want = force === undefined ? !now : !!force;
        if (want !== now) this[want ? "add" : "remove"](t);
        return want;
    }
    replace(a, b) {
        const all = this.#all(), i = all.indexOf(DOMTokenList.#check(a));
        b = DOMTokenList.#check(b);
        if (i < 0) return false;
        all[i] = b;
        this.#put([...new Set(all)]);
        return true;
    }
    contains(t) { return this.#all().includes(str(t)); }
    item(i) { return this.#all()[i] ?? null; }
    get length() { return this.#all().length; }
    get value() { return this.#e.getAttribute(this.#a) ?? ""; }
    set value(v) { this.#e.setAttribute(this.#a, v); }
    toString() { return this.value; }
    forEach(f, t) { this.#all().forEach((x, i) => f.call(t, x, i, this)); }
    keys() { return this.#all().keys(); }
    values() { return this.#all().values(); }
    entries() { return this.#all().entries(); }
    [Symbol.iterator]() { return this.#all().values(); }
}
tag(DOMTokenList.prototype, "DOMTokenList");
hide(g, "DOMTokenList", DOMTokenList);

// element.style: a view of the attribute, so both always agree.
const cssName = (k) => k === "cssFloat" ? "float" : k.includes("-") ? k : kebab(k).replace(/^(webkit|moz|ms)-/, "-$1-");
const styled = new WeakMap();
class CSSStyleDeclaration {
    get cssText() { return styled.get(this).getAttribute("style") ?? ""; }
    get length() { return h.style(styled.get(this)).length; }
    item(i) { return h.style(styled.get(this))[i] ?? ""; }
    getPropertyValue(k) { return h.style(styled.get(this), str(k))[0] ?? ""; }
    getPropertyPriority(k) { return h.style(styled.get(this), str(k))[1] ?? ""; }
    setProperty(k, v, p) { h.setStyle(styled.get(this), str(k), v == null ? "" : str(v), /^important$/i.test(p)); }
    removeProperty(k) {
        const old = this.getPropertyValue(k);
        if (old !== "") h.setStyle(styled.get(this), str(k), "", false);
        return old;
    }
}
tag(CSSStyleDeclaration.prototype, "CSSStyleDeclaration");
hide(g, "CSSStyleDeclaration", CSSStyleDeclaration);
function styleOf(e) {
    const t = new CSSStyleDeclaration();
    const p = new Proxy(t, {
        get(t, k, self) {
            if (typeof k === "symbol" || k in t) return Reflect.get(t, k, self);
            if (/^\d+$/.test(k)) return h.style(e)[k];
            return h.style(e, cssName(k))[0] ?? "";
        },
        set(t, k, v) {
            if (k === "cssText") e.setAttribute("style", v);
            else if (typeof k === "string") h.setStyle(e, cssName(k), v === null ? "" : str(v), false);
            return true;
        },
        has: (t, k) => k in t || typeof k === "string" && /^[a-zA-Z-]+$/.test(k),
    });
    styled.set(t, e);
    styled.set(p, e);
    return p;
}
const cached = (map, e, make) => {
    let v = map.get(e);
    if (!v) map.set(e, v = make(e));
    return v;
};
const ofPage = (e) => e === g.document.documentElement || e === g.document.body;
const styles = new WeakMap(), parts = new WeakMap(), classes = new WeakMap(), rels = new WeakMap(), sets = new WeakMap();

function dataset(e) {
    const name = (k) => {
        if (/-[a-z]/.test(k)) throw new DOMException(`'${k}' is not a valid property name`, "SyntaxError");
        return "data-" + kebab(k);
    };
    const key = (a) => a.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase());
    return new Proxy({}, {
        get: (t, k) => typeof k === "symbol" ? t[k] : e.getAttribute("data-" + kebab(k)) ?? t[k],
        set(t, k, v) { e.setAttribute(name(k), v); return true; },
        has: (t, k) => typeof k === "string" && e.hasAttribute("data-" + kebab(k)) || k in t,
        deleteProperty(t, k) { e.removeAttribute(name(k)); return true; },
        ownKeys: () => h.attributes(e).filter((a) => a.startsWith("data-")).map(key),
        getOwnPropertyDescriptor(t, k) {
            const v = typeof k === "string" ? e.getAttribute("data-" + kebab(k)) : null;
            return v === null ? undefined : { value: v, writable: true, enumerable: true, configurable: true };
        },
    });
}

const ATTR = Object.create(h.Node), NAMED = Object.create(Array.prototype), attributes = new WeakMap();
face("Attr", ATTR);
face("NamedNodeMap", NAMED);
add(ATTR, {
    get name() { return attributes.get(this).name; },
    get localName() { return this.name.replace(/^.*:/, ""); },
    get prefix() { return /^(.*):/.exec(this.name)?.[1] ?? null; },
    get namespaceURI() { return null; },
    get specified() { return true; },
    get nodeType() { return 2; },
    get nodeName() { return this.name; },
    get ownerElement() { return attributes.get(this).e; },
    get value() { return attributes.get(this).value; },
    set value(v) {
        const a = attributes.get(this);
        a.value = str(v);
        a.e?.setAttribute(a.name, a.value);
    },
    get nodeValue() { return this.value; },
    set nodeValue(v) { this.value = v; },
    get textContent() { return this.value; },
    set textContent(v) { this.value = v; },
    get parentNode() { return null; },
});
function attribute(name, value, e = null) {
    const a = Object.create(ATTR);
    attributes.set(a, { name, value, e });
    return a;
}
add(NAMED, {
    getNamedItem(n) { return this.find((a) => a.name === n) ?? null; },
    getNamedItemNS(_, n) { return this.getNamedItem(n); },
    setNamedItem(a) { return this[0]?.ownerElement.setAttributeNode(a) ?? null; },
    removeNamedItem(n) { const a = this.getNamedItem(n); a?.ownerElement.removeAttribute(n); return a; },
    item(i) { return this[i] ?? null; },
});
const options = (e) => e.querySelectorAll("option");
const fields = "input, select, textarea, button, fieldset, output";
// Links have the parts of their address.
PARTS.forEach((k, i) => {
    if (i === 0) return;
    const parts = (e) => h.url(e.getAttribute("href") ?? "", h.base());
    defineProperty(h.Element, k, {
        get() { return parts(this)?.[i] ?? (k === "protocol" ? ":" : ""); },
        set: k === "origin" ? undefined : function (v) { const p = parts(this); if (p) this.setAttribute("href", change(p, k, v)[0]); },
        enumerable: true,
        configurable: true,
    });
});
add(h.Element, {
    get namespaceURI() { return h.space(this); },
    get classList() { return cached(classes, this, (e) => new DOMTokenList(e, "class")); },
    set classList(v) { this.className = v; },
    get relList() { return cached(rels, this, (e) => new DOMTokenList(e, "rel")); },
    get style() { return cached(styles, this, styleOf); },
    set style(v) { this.setAttribute("style", v); },
    get dataset() { return cached(sets, this, dataset); },
    get attributes() {
        const all = h.attributes(this).map((name) => attribute(name, this.getAttribute(name), this));
        for (const a of all) if (!(a.name in all)) hide(all, a.name, a);
        return Object.setPrototypeOf(all, NAMED);
    },
    getAttributeNames() { return h.attributes(this); },
    getAttributeNode(n) { return this.attributes.getNamedItem(str(n).toLowerCase()); },
    hasAttributes() { return h.attributes(this).length > 0; },
    toggleAttribute(k, force) {
        const now = this.hasAttribute(k), want = force === undefined ? !now : !!force;
        if (want && !now) this.setAttribute(k, "");
        if (!want && now) this.removeAttribute(k);
        return want;
    },
    // Names with a namespace are plain names here.
    getAttributeNS(_, k) { return this.getAttribute(k); },
    setAttributeNS(_, k, v) { this.setAttribute(k, v); },
    removeAttributeNS(_, k) { this.removeAttribute(k); },
    get prefix() { return null; },
    get part() { return cached(parts, this, (e) => new DOMTokenList(e, "part")); },
    getAttributeNodeNS(_, n) { return this.getAttributeNode(n); },
    hasAttributeNS(_, k) { return this.hasAttribute(k); },
    setAttributeNode(a) {
        const old = this.getAttributeNode(a.name);
        this.setAttribute(a.name, a.value);
        return old;
    },
    removeAttributeNode(a) { this.removeAttribute(a.name); return a; },
    webkitMatchesSelector(s) { return this.matches(s); },
    getElementsByTagNameNS(_, name) { return this.getElementsByTagName(name); },
    // Boxes that scroll: `[left, top, all of its width, all of its height, border left, border top, width, height]`.
    get scrollLeft() { return ofPage(this) ? g.scrollX : h.box(this)?.[0] ?? 0; },
    set scrollLeft(x) { if (ofPage(this)) scrollTo(x, g.scrollY); else h.scrollBox(this, Number(x) || 0, this.scrollTop); },
    get scrollTop() { return ofPage(this) ? g.scrollY : h.box(this)?.[1] ?? 0; },
    set scrollTop(y) { if (ofPage(this)) scrollTo(g.scrollX, y); else h.scrollBox(this, this.scrollLeft, Number(y) || 0); },
    get scrollWidth() { return h.box(this)?.[2] ?? 0; },
    get scrollHeight() { return h.box(this)?.[3] ?? 0; },
    get clientLeft() { return h.box(this)?.[4] ?? 0; },
    get clientTop() { return h.box(this)?.[5] ?? 0; },
    get clientWidth() { return this === g.document.documentElement ? g.innerWidth : h.box(this)?.[6] ?? 0; },
    get clientHeight() { return this === g.document.documentElement ? g.innerHeight : h.box(this)?.[7] ?? 0; },
    scrollTo(x, y) {
        const [l, t] = place(x, y);
        if (l !== undefined) this.scrollLeft = l;
        if (t !== undefined) this.scrollTop = t;
    },
    scroll(x, y) { this.scrollTo(x, y); },
    scrollBy(x, y) {
        const [l, t] = place(x, y);
        this.scrollTo(this.scrollLeft + (Number(l) || 0), this.scrollTop + (Number(t) || 0));
    },
    requestFullscreen() { return Promise.reject(new TypeError("a page cannot fill the screen")); },
    setPointerCapture() {},
    releasePointerCapture() {},
    hasPointerCapture() { return false; },
    checkVisibility() { return this.isConnected && this.offsetWidth + this.offsetHeight > 0; },
    get contentEditable() { return this.getAttribute("contenteditable")?.toLowerCase().replace(/^$/, "true") ?? "inherit"; },
    set contentEditable(v) { if (v === "inherit") this.removeAttribute("contenteditable"); else this.setAttribute("contenteditable", v); },
    get isContentEditable() { return !!this.closest("[contenteditable]:not([contenteditable=false])"); },
    get draggable() { return this.getAttribute("draggable") === "true" || !this.hasAttribute("draggable") && /^(A|IMG)$/.test(this.tagName); },
    set draggable(v) { this.setAttribute("draggable", !!v); },
    get spellcheck() { return this.getAttribute("spellcheck") !== "false"; },
    set spellcheck(v) { this.setAttribute("spellcheck", !!v); },
    get translate() { return !this.closest("[translate=no]"); },
    set translate(v) { this.setAttribute("translate", v ? "yes" : "no"); },
    get outerText() { return this.innerText; },
    set outerText(v) { this.replaceWith(str(v)); },
    get offsetTop() { return this.getBoundingClientRect().top + g.scrollY; },
    get offsetLeft() { return this.getBoundingClientRect().left + g.scrollX; },
    get offsetParent() { return this.isConnected && this.offsetWidth + this.offsetHeight > 0 && this !== g.document.body ? g.document.body : null; },
    getClientRects() { return this.offsetWidth + this.offsetHeight > 0 ? [this.getBoundingClientRect()] : []; },
    get content() {
        return this.tagName === "TEMPLATE" ? h.content(this) : this.getAttribute("content") ?? "";
    },
    set content(v) { this.setAttribute("content", v); },
    get text() { return this.textContent; },
    set text(v) { this.textContent = v; },
    // Forms and their controls.
    get elements() {
        const all = g.document.querySelectorAll(fields).filter((e) => e.form === this);
        for (const e of all) for (const k of [e.id, e.getAttribute("name")]) if (k && !(k in all)) hide(all, k, e);
        return all;
    },
    submit() { h.submit(this); },
    requestSubmit(submitter = null) {
        if (this.dispatchEvent(new SubmitEvent("submit", { bubbles: true, cancelable: true, submitter }))) h.submit(this, submitter);
    },
    reset() {
        if (!this.dispatchEvent(new Event("reset", { bubbles: true, cancelable: true }))) return;
        for (const e of this.elements) {
            if (e.tagName === "SELECT") e.value = (options(e).findLast((o) => o.hasAttribute("selected")) ?? options(e)[0])?.value ?? "";
            else if (e.tagName === "TEXTAREA") e.value = e.textContent;
            else if (e.tagName === "INPUT" && /^(checkbox|radio)$/.test(e.type)) e.checked = e.defaultChecked;
            else if (e.tagName === "INPUT") e.value = e.defaultValue;
        }
    },
    select() { this.focus(); },
    get valueAsNumber() { return this.value.trim() === "" ? NaN : Number(this.value); },
    set valueAsNumber(v) { this.value = v; },
    get options() { return options(this); },
    get selectedIndex() { return options(this).findIndex((o) => o.value === this.value); },
    set selectedIndex(i) { this.value = options(this)[i]?.value ?? ""; },
    get selectedOptions() { return options(this).filter((o) => o.selected); },
    get selected() { return this === options(this.closest("select") ?? this).find((o) => o.value === this.closest("select")?.value); },
    set selected(v) { const s = this.closest("select"); if (v && s) s.value = this.value; },
    get index() { return options(this.closest("select") ?? this).indexOf(this); },
    get control() { return this.htmlFor ? g.document.getElementById(this.htmlFor) : this.querySelector(fields); },
    get labels() { return g.document.querySelectorAll("label").filter((l) => l.control === this); },
    // Tables; the lines of a text area.
    get rows() {
        if (this.tagName === "TEXTAREA") return parseInt(this.getAttribute("rows"), 10) || 2;
        return this.children.flatMap((e) => e.tagName === "TR" ? [e] : /^T(HEAD|BODY|FOOT)$/.test(e.tagName) ? e.rows : []);
    },
    set rows(v) { this.setAttribute("rows", v); },
    get tBodies() { return this.children.filter((e) => e.tagName === "TBODY"); },
    get cells() { return this.children.filter((e) => /^T[DH]$/.test(e.tagName)); },
});

// The state of a control, as `:invalid` has it.
class ValidityState {
    #e;
    constructor(e, key) { if (key !== h) throw new TypeError("Illegal constructor"); this.#e = e; }
    get customError() { return !!said.get(this.#e); }
    get valueMissing() {
        const e = this.#e;
        if (!e.required || e.disabled) return false;
        if (e.type === "radio") return ![...(e.form ?? g.document).querySelectorAll("input[type=radio]")].some((x) => x.name === e.name && x.checked);
        return e.type === "checkbox" ? !e.checked : e.value === "";
    }
    get typeMismatch() {
        const { type, value } = this.#e;
        return value !== "" && (type === "email" && !/^[^\s@]+@[^\s@.]+(\.[^\s@.]+)*$/.test(value) || type === "url" && !URL.canParse(value));
    }
    get patternMismatch() {
        const { pattern, value } = this.#e;
        if (!pattern || value === "") return false;
        try { return !new RegExp(`^(?:${pattern})$`, "u").test(value); } catch { return false; }
    }
    get tooLong() { return this.#e.maxLength >= 0 && this.#e.value.length > this.#e.maxLength; }
    get tooShort() { return this.#e.minLength > 0 && this.#e.value !== "" && this.#e.value.length < this.#e.minLength; }
    get badInput() { return this.#e.type === "number" && this.#e.value !== "" && isNaN(this.#e.value); }
    #beyond(k, way) {
        const e = this.#e;
        return /^(number|range)$/.test(e.type) && e.value !== "" && e[k] !== "" && way * (Number(e.value) - Number(e[k])) > 0;
    }
    get rangeOverflow() { return this.#beyond("max", 1); }
    get rangeUnderflow() { return this.#beyond("min", -1); }
    get stepMismatch() { return false; }
    get valid() {
        return !(this.customError || this.valueMissing || this.typeMismatch || this.patternMismatch || this.tooLong || this.tooShort || this.badInput || this.rangeOverflow || this.rangeUnderflow);
    }
}
tag(ValidityState.prototype, "ValidityState");
hide(g, "ValidityState", ValidityState);
const said = new WeakMap(), states = new WeakMap(), marks = new WeakMap();
const caret = (e) => marks.get(e) ?? [e.value.length, e.value.length, "none"];
add(h.Element, {
    get validity() { return cached(states, this, (e) => new ValidityState(e, h)); },
    get willValidate() { return !this.disabled && !this.readOnly && !/^(hidden|button|reset)$/.test(this.type); },
    get validationMessage() { return said.get(this) || (this.validity.valid ? "" : "Please correct this field."); },
    setCustomValidity(m) { said.set(this, str(m)); },
    checkValidity() {
        if (this.tagName === "FORM") return this.elements.map((e) => e.checkValidity?.() ?? true).every(Boolean);
        if (!this.willValidate || this.validity.valid) return true;
        this.dispatchEvent(new Event("invalid", { cancelable: true }));
        return false;
    },
    reportValidity() { return this.checkValidity(); },
    // Where the caret of a field is, as far as scripts have set it.
    get selectionStart() { return caret(this)[0]; },
    set selectionStart(i) { this.setSelectionRange(i, Math.max(i, caret(this)[1])); },
    get selectionEnd() { return caret(this)[1]; },
    set selectionEnd(i) { this.setSelectionRange(Math.min(i, caret(this)[0]), i); },
    get selectionDirection() { return caret(this)[2]; },
    set selectionDirection(d) { this.setSelectionRange(...caret(this).slice(0, 2), d); },
    setSelectionRange(a, b, way = "none") {
        const n = this.value.length;
        b = Math.min(b >>> 0, n);
        marks.set(this, [Math.min(a >>> 0, b), b, way]);
    },
    setRangeText(s, a = caret(this)[0], b = caret(this)[1]) { this.value = this.value.slice(0, a) + s + this.value.slice(b); },
    get valueAsDate() {
        const d = new Date(this.value);
        return isNaN(d) ? null : d;
    },
    set valueAsDate(d) { this.value = d ? d.toISOString().slice(0, 10) : ""; },
    get files() { return this.type === "file" ? [] : null; },
    get list() { return this.getAttribute("list") ? g.document.getElementById(this.getAttribute("list")) : null; },
    stepUp(n = 1) { this.value = (Number(this.value) || 0) + n * (Number(this.step) || 1); },
    stepDown(n = 1) { this.stepUp(-n); },
    get textLength() { return this.value.length; },
    get length() { return (this.tagName === "FORM" ? this.elements : options(this)).length; },
    item(i) { return options(this)[i] ?? null; },
    add(o, before = null) {
        if (typeof before === "number") before = options(this)[before] ?? null;
        if (before) before.before(o);
        else this.append(o);
    },
    // Of a list: one of its options.
    remove(i) {
        if (this.tagName === "SELECT" && i !== undefined) options(this)[i]?.remove();
        else h.Node.remove.call(this);
    },
    // Pictures: what scripts can know of them is that they are here.
    get complete() { return !this.getAttribute("src") || this.isConnected && g.document.readyState === "complete"; },
    get currentSrc() { return this.src; },
    get naturalWidth() { return h.pictureSize(this)?.[0] ?? this.offsetWidth; },
    get naturalHeight() { return h.pictureSize(this)?.[1] ?? this.offsetHeight; },
    get x() { return this.offsetLeft; },
    get y() { return this.offsetTop; },
    decode() { return Promise.resolve(); },
    // Tables.
    get tHead() { return this.children.find((e) => e.tagName === "THEAD") ?? null; },
    get tFoot() { return this.children.find((e) => e.tagName === "TFOOT") ?? null; },
    get caption() { return this.children.find((e) => e.tagName === "CAPTION") ?? null; },
    insertRow(i = -1) {
        const all = this.rows, r = g.document.createElement("tr");
        if (i < -1 || i > all.length) throw new DOMException("there is no such row", "IndexSizeError");
        if (all[i]) all[i].before(r);
        else (this.tagName === "TABLE" ? this.tBodies.at(-1) ?? this.appendChild(g.document.createElement("tbody")) : this).append(r);
        return r;
    },
    deleteRow(i) { this.rows.at(i)?.remove(); },
    insertCell(i = -1) {
        const c = g.document.createElement("td");
        this.insertBefore(c, this.cells[i] ?? null);
        return c;
    },
    deleteCell(i) { this.cells.at(i)?.remove(); },
    get rowIndex() { return this.closest("table")?.rows.indexOf(this) ?? -1; },
    get sectionRowIndex() { return this.parentNode?.rows?.indexOf(this) ?? -1; },
    get cellIndex() { return this.parentNode?.cells?.indexOf(this) ?? -1; },
    // Dialogs and what opens.
    show() { this.open = true; },
    showModal() {
        if (this.open) throw new DOMException("the dialog is open already", "InvalidStateError");
        this.open = true;
    },
    close(v) {
        if (!this.open) return;
        this.open = false;
        if (v !== undefined) this.returnValue = str(v);
        setTimeout(() => this.dispatchEvent(new Event("close")), 0);
    },
    // Other pages inside this one are not loaded.
    get contentWindow() { return null; },
    get contentDocument() { return null; },
    get sheet() { return cached(sheets, this, (e) => e.isConnected ? new CSSStyleSheet(e) : null); },
    get position() { return this.hasAttribute("value") ? this.value / this.max : -1; },
});
add(protos.Dialog, { returnValue: "" });
const sheets = new WeakMap();

class CSSRule {
    constructor(sheet, text) {
        this.parentStyleSheet = sheet;
        hide(this, "text", text);
    }
    get cssText() { return this.text; }
    get type() { return 0; }
}
["STYLE_RULE", "CHARSET_RULE", "IMPORT_RULE", "MEDIA_RULE", "FONT_FACE_RULE", "PAGE_RULE", "KEYFRAMES_RULE"].forEach((k, i) => { CSSRule[k] = i + 1; });
class CSSStyleRule extends CSSRule {
    get type() { return 1; }
    get selectorText() { return this.text.slice(0, this.text.indexOf("{")).trim(); }
    get style() {
        return cached(styles, this, () => {
            const e = h.element("i");
            e.setAttribute("style", this.text.slice(this.text.indexOf("{") + 1, this.text.lastIndexOf("}")));
            return e.style;
        });
    }
}
class CSSGroupingRule extends CSSRule {
    get cssRules() {
        const body = this.text.slice(this.text.indexOf("{") + 1, this.text.lastIndexOf("}"));
        return ruleList(h.rules(body).map((t) => rule(this.parentStyleSheet, t)));
    }
}
class CSSMediaRule extends CSSGroupingRule {
    get type() { return 4; }
    get conditionText() { return this.text.slice(6, this.text.indexOf("{")).trim(); }
    get media() { return { mediaText: this.conditionText }; }
}
class CSSRuleList extends Array {
    item(i) { return this[i] ?? null; }
}
const ruleList = (all) => Object.setPrototypeOf(all, CSSRuleList.prototype);
const rule = (sheet, text) => new (text[0] !== "@" ? CSSStyleRule : /^@media\b/i.test(text) ? CSSMediaRule : /^@(supports|layer|container)\b.*\{/is.test(text) ? CSSGroupingRule : CSSRule)(sheet, text);
// The rules of a sheet are those that are written in its element: each has a node for its text as
// soon as a script changes one.
class CSSStyleSheet {
    #e;
    #nodes = null;
    #text;
    #rules;
    constructor(o) {
        if (o instanceof g.Element) this.#e = o;
        else this.#text = "";
    }
    get type() { return "text/css"; }
    get href() { return this.#e?.localName === "link" ? this.#e.href : null; }
    get ownerNode() { return this.#text === undefined ? this.#e : null; }
    get ownerRule() { return null; }
    get parentStyleSheet() { return null; }
    get title() { return this.ownerNode?.getAttribute("title") ?? null; }
    get media() { return { mediaText: this.#e?.getAttribute("media") ?? "", length: 0 }; }
    get disabled() { return this.#e?.getAttribute("media") === "not all"; }
    set disabled(v) { if (v) this.#own().setAttribute("media", "not all"); else this.#e?.removeAttribute("media"); }
    #own() { return this.#e ??= g.document.createElement("style"); }
    #read() {
        if (this.#e?.localName === "link") throw new DOMException("the rules of a linked sheet cannot be read", "SecurityError");
        const text = this.#own().textContent;
        if (this.#rules?.text !== text) this.#rules = { text, all: ruleList(h.rules(text).map((t) => rule(this, t))) };
        return this.#rules.all;
    }
    get cssRules() { return this.#read(); }
    get rules() { return this.#read(); }
    // A node for each rule.
    #split() {
        const e = this.#own();
        if (!this.#nodes || e.childNodes.length !== this.#nodes.length || e.lastChild !== this.#nodes.at(-1)) {
            const all = this.#read().map((r) => g.document.createTextNode(r.text + "\n"));
            e.replaceChildren(...all);
            this.#nodes = Array.from(all);
        }
        return this.#nodes;
    }
    insertRule(text, i = 0) {
        const [r, more] = h.rules(str(text));
        if (!r || more) throw new DOMException("one rule is needed", "SyntaxError");
        const all = this.#split();
        if (i > all.length) throw new DOMException("there is no such place", "IndexSizeError");
        const n = g.document.createTextNode(r + "\n");
        this.#e.insertBefore(n, all[i] ?? null);
        all.splice(i, 0, n);
        return i;
    }
    deleteRule(i) {
        const all = this.#split();
        if (!(i in all)) throw new DOMException("there is no such rule", "IndexSizeError");
        all.splice(i, 1)[0].remove();
    }
    addRule(selector, style, i) {
        this.insertRule(`${selector} {${style}}`, i ?? this.#split().length);
        return -1;
    }
    removeRule(i = 0) { this.deleteRule(i); }
    replaceSync(text) {
        if (this.#text === undefined) throw new DOMException("only sheets that scripts made can be replaced", "NotAllowedError");
        this.#own().textContent = text;
    }
    async replace(text) {
        this.replaceSync(text);
        return this;
    }
    // A sheet that a page or a shadow tree takes over is an element of its own.
    static use(s) {
        const e = s.#own();
        if (s.#text === undefined) throw new DOMException("only sheets that scripts made can be taken over", "NotAllowedError");
        if (!e.isConnected) (g.document.head ?? g.document.documentElement).append(e);
        return e;
    }
}
const { use } = CSSStyleSheet;
delete CSSStyleSheet.use;
for (const C of [CSSRule, CSSStyleRule, CSSGroupingRule, CSSMediaRule, CSSRuleList, CSSStyleSheet]) {
    tag(C.prototype, C.name);
    hide(g, C.name, C);
}
hide(g, "StyleSheet", CSSStyleSheet);
const adopted = new WeakMap();
// Scripts may change the list itself.
const taken = (tree, all) => new Proxy(all, {
    set(o, k, v, p) {
        if (k !== "length") use(v);
        const ok = Reflect.set(o, k, v, p);
        h.takeOver(tree, o.filter(Boolean).map(use));
        return ok;
    },
});
made.adopt = {
    get adoptedStyleSheets() { return cached(adopted, this, () => taken(this, [])); },
    set adoptedStyleSheets(all) {
        all = Array.from(all);
        h.takeOver(this, all.map(use));
        adopted.set(this, taken(this, all));
    },
};
add(h.Document, made.adopt);
h.adopt = made.adopt;

// Nothing is played: there is nothing here that could.
class TimeRanges {
    get length() { return 0; }
    start() { throw new DOMException("there is no such range", "IndexSizeError"); }
    end() { throw new DOMException("there is no such range", "IndexSizeError"); }
}
tag(TimeRanges.prototype, "TimeRanges");
hide(g, "TimeRanges", TimeRanges);
class MediaError {
    constructor(code) { this.code = code; }
    get message() { return "media are not supported"; }
}
hide(g, "MediaError", MediaError);
const players = new WeakMap();
const player = (e) => cached(players, e, () => ({ volume: 1, playbackRate: 1, defaultPlaybackRate: 1, currentTime: 0, muted: e.hasAttribute("muted"), error: null }));
add(protos.Media, {
    get paused() { return true; },
    get ended() { return false; },
    get seeking() { return false; },
    get duration() { return NaN; },
    get readyState() { return 0; },
    get networkState() { return this.src ? 3 : 0; },
    get error() { return player(this).error; },
    get currentSrc() { return ""; },
    get textTracks() { return []; },
    get srcObject() { return null; },
    set srcObject(v) { },
    canPlayType() { return ""; },
    load() {
        if (!this.src) return;
        player(this).error = new MediaError(4);
        setTimeout(() => this.dispatchEvent(new Event("error")), 0);
    },
    pause() {},
    async play() { throw new DOMException("media are not supported", "NotSupportedError"); },
});
for (const k of ["buffered", "played", "seekable"]) defineProperty(protos.Media, k, { get: () => new TimeRanges(), configurable: true });
for (const k of ["volume", "playbackRate", "defaultPlaybackRate", "currentTime", "muted"]) {
    defineProperty(protos.Media, k, { get() { return player(this)[k]; }, set(v) { player(this)[k] = k === "muted" ? !!v : Number(v); }, enumerable: true, configurable: true });
}
["HAVE_NOTHING", "HAVE_METADATA", "HAVE_CURRENT_DATA", "HAVE_FUTURE_DATA", "HAVE_ENOUGH_DATA"].forEach((k, i) => { g.HTMLMediaElement[k] = protos.Media[k] = i; });
["NETWORK_EMPTY", "NETWORK_IDLE", "NETWORK_LOADING", "NETWORK_NO_SOURCE"].forEach((k, i) => { g.HTMLMediaElement[k] = protos.Media[k] = i; });
add(protos.Video, { get videoWidth() { return 0; }, get videoHeight() { return 0; } });
hide(g, "Audio", function Audio(src) {
    const e = g.document.createElement("audio");
    if (src !== undefined) e.src = src;
    return e;
});
g.Audio.prototype = protos.Audio;

// All of these were defined on `Element`. A property that only one kind of element has must not
// be there: elements that scripts define often have their own with that name.
const link = "href target rel relList download hreflang type text protocol host hostname port pathname search hash origin username password referrerPolicy ping charset name coords shape";
const check = "validity willValidate validationMessage setCustomValidity checkValidity reportValidity form";
const field = `${check} value type name disabled labels autocomplete required`;
const typed = "placeholder readOnly maxLength minLength defaultValue selectionStart selectionEnd selectionDirection setSelectionRange setRangeText select dirName";
const sends = "formAction formEnctype formMethod formNoValidate formTarget";
const PLACES = {
    HTML: "title lang dir hidden accessKey innerText outerText click offsetTop offsetLeft offsetParent offsetWidth offsetHeight contentEditable isContentEditable draggable spellcheck translate inert " +
        "inputMode enterKeyHint autocapitalize style dataset focus blur tabIndex autofocus nonce",
    SVG: "style dataset focus blur tabIndex autofocus nonce", math: "style dataset focus blur tabIndex autofocus nonce",
    Anchor: link, Area: link + " alt", Base: "href target", Body: "bgColor", Button: `${field} ${sends}`, Canvas: "width height", Data: "value", Details: "open name",
    Dialog: "open show showModal close", Embed: "src type width height", FieldSet: `${check} disabled name type elements`, Font: "color face size",
    Form: "action method enctype encoding target name acceptCharset autocomplete noValidate elements length submit requestSubmit reset checkValidity reportValidity rel relList", HR: "align color size width noShade",
    IFrame: "src srcdoc name width height allow allowFullscreen loading referrerPolicy contentWindow contentDocument scrolling frameBorder align sandbox", Frame: "src name contentWindow contentDocument",
    Image: "src srcset sizes alt width height crossOrigin referrerPolicy loading decoding fetchPriority useMap isMap complete currentSrc naturalWidth naturalHeight x y decode name align border hspace vspace longDesc",
    Input: `${field} ${typed} ${sends} checked defaultChecked accept max min step size pattern multiple src alt width height valueAsNumber valueAsDate files list stepUp stepDown align useMap`,
    LI: "value type", Label: "htmlFor control form", Legend: "form", Link: "href rel relList media type as crossOrigin integrity referrerPolicy hreflang sizes disabled sheet fetchPriority charset",
    Map: "name", Meta: "name content httpEquiv media scheme", Meter: "value min max labels", Mod: "cite dateTime", OList: "start reversed type compact", UList: "type compact",
    Object: `data type name width height contentWindow contentDocument ${check}`, OptGroup: "label disabled", Option: "value text label selected defaultSelected index disabled form",
    Output: `${check} value name defaultValue labels htmlFor`, Paragraph: "align", Param: "name value", Progress: "value max position labels", Quote: "cite",
    Script: "src type async defer text noModule crossOrigin integrity referrerPolicy charset htmlFor event fetchPriority",
    Select: `${field} options selectedIndex selectedOptions multiple size length item namedItem add remove`, Slot: "name assignedNodes assignedElements", Source: "src srcset sizes type media width height",
    Style: "media type sheet disabled", Table: "rows tBodies tHead tFoot caption insertRow deleteRow border cellPadding cellSpacing width align bgColor summary",
    TableCell: "colSpan rowSpan cellIndex headers scope abbr align vAlign width height bgColor noWrap", TableCol: "span width align vAlign",
    TableRow: "cells rowIndex sectionRowIndex insertCell deleteCell align vAlign bgColor", TableSection: "rows insertRow deleteRow align vAlign", Template: "content",
    TextArea: `${field} ${typed} rows cols wrap textLength`, Time: "dateTime", Title: "text", Track: "src kind srclang label default", Media: "src autoplay loop controls defaultMuted crossOrigin preload",
    Video: "poster width height playsInline", Marquee: "width height bgColor", Div: "align", Heading: "align",
};
const all = getOwnPropertyDescriptors(h.Element), gone = new Set();
for (const [kind, names] of Object.entries(PLACES)) {
    for (const k of names.split(" ").filter(Boolean)) {
        if (!all[k]) continue;
        gone.add(k);
        // The method that every node has is not taken away.
        defineProperty(protos[kind] ?? kinds[kind], k, all[k]);
    }
}
for (const k of gone) delete h.Element[k];
for (const k of ["Anchor", "Area"]) add(protos[k], { toString() { return this.href; } });
add(protos.Media, { get muted() { return player(this).muted; }, set muted(v) { player(this).muted = !!v; } });
// The names of classes are an object here.
add(SVG, {
    get className() {
        const e = this;
        return { get baseVal() { return e.getAttribute("class") ?? ""; }, set baseVal(v) { e.setAttribute("class", v); }, get animVal() { return this.baseVal; } };
    },
    get ownerSVGElement() { return this.parentElement?.closest("svg") ?? null; },
    get viewportElement() { return this.ownerSVGElement; },
});
add(protos.Graphics, {
    getBBox() { const { x, y, width, height } = this.getBoundingClientRect(); return new DOMRect(x, y, width, height); },
});

// A handler that is not set is undefined here, where others have null: `handler` in `script.rs`
// looks at the attribute then.
const HANDLERS = ("abort animationcancel animationend animationiteration animationstart auxclick beforeinput beforetoggle blur cancel canplay canplaythrough change click close contextmenu copy cuechange cut " +
    "dblclick drag dragend dragenter dragleave dragover dragstart drop durationchange emptied ended error focus formdata gotpointercapture input invalid keydown keypress keyup load loadeddata loadedmetadata " +
    "loadstart lostpointercapture mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove pointerout " +
    "pointerover pointerup progress ratechange reset resize scroll scrollend seeked seeking select selectionchange selectstart stalled submit suspend timeupdate toggle transitioncancel transitionend " +
    "transitionrun transitionstart volumechange waiting wheel").split(" ").map((k) => "on" + k);
const WINDOW = "afterprint beforeprint beforeunload hashchange languagechange message messageerror offline online pagehide pageshow popstate rejectionhandled storage unhandledrejection unload".split(" ").map((k) => "on" + k);
for (const o of [HTML, SVG, h.Document, g]) for (const k of HANDLERS) hide(o, k, undefined);
for (const o of [protos.Body, g]) for (const k of WINDOW) hide(o, k, undefined);
for (const k of ["onreadystatechange", "onvisibilitychange"]) hide(h.Document, k, undefined);

// ---- document ----

face("Document", h.Document);
hide(g, "HTMLDocument", g.Document);
const listOf = (sel) => function () { return this.querySelectorAll(sel); };
for (const [k, sel] of Object.entries({ forms: "form", images: "img", links: "a[href], area[href]", scripts: "script", anchors: "a[name]" })) {
    defineProperty(h.Document, k, { get: listOf(sel), configurable: true });
}
add(h.Document, {
    get defaultView() { return g; },
    get location() { return g.location; },
    set location(v) { g.location = v; },
    get documentURI() { return h.address(); },
    get baseURI() { return h.base(); },
    get domain() { return g.location.hostname; },
    get referrer() { return ""; },
    get characterSet() { return "UTF-8"; },
    get charset() { return "UTF-8"; },
    get contentType() { return "text/html"; },
    get compatMode() { return "CSS1Compat"; },
    get styleSheets() { return this.querySelectorAll("style, link[rel~=stylesheet]").map((e) => e.sheet).filter(Boolean); },
    get fullscreenElement() { return null; },
    get pointerLockElement() { return null; },
    get fullscreenEnabled() { return false; },
    get inputEncoding() { return "UTF-8"; },
    get lastModified() { return new Date(h.began()).toLocaleString("en-US"); },
    get dir() { return this.documentElement?.dir ?? ""; },
    set dir(v) { this.documentElement.dir = v; },
    get designMode() { return "off"; },
    get embeds() { return this.querySelectorAll("embed"); },
    get plugins() { return this.embeds; },
    execCommand() { return false; },
    queryCommandSupported() { return false; },
    elementFromPoint(x, y) { return this.elementsFromPoint(x, y)[0] ?? null; },
    elementsFromPoint(x, y) { return h.at(Number(x) || 0, Number(y) || 0); },
    get all() { return h.all(); },
    get visibilityState() { return "visible"; },
    get hidden() { return false; },
    get scrollingElement() { return this.documentElement; },
    get doctype() { return this.childNodes.find((n) => n.nodeType === 10) ?? null; },
    hasFocus() { return true; },
    getElementsByName(n) { return this.querySelectorAll("[name]").filter((e) => e.getAttribute("name") === str(n)); },
    createElementNS(space, name) {
        space = space === null ? "" : str(space);
        name = str(name);
        return space === "http://www.w3.org/1999/xhtml" ? this.createElement(name.replace(/^.*:/, "")) : h.elementNS(space, name);
    },
    createEvent(kind) {
        const C = { customevent: CustomEvent, mouseevent: MouseEvent, mouseevents: MouseEvent, uievent: UIEvent }[str(kind).toLowerCase()] ?? Event;
        return new C("");
    },
    createAttribute(name) { return attribute(str(name).toLowerCase(), ""); },
    createAttributeNS(_, name) { return attribute(str(name), ""); },
    createCDATASection(s) { return this.createTextNode(s); },
    createProcessingInstruction() { return this.createComment(""); },
    adoptNode(n) { n.remove?.(); return n; },
    open() { return this; },
    close() {},
    writeln(...a) { this.write(...a, "\n"); },
});

// ---- addresses ----

class URLSearchParams {
    #list = [];
    #changed = null;
    constructor(init = "") {
        if (init !== null && typeof init === "object") {
            const pairs = typeof init[Symbol.iterator] === "function" ? init : Object.entries(init);
            for (const p of pairs) {
                const [k, v, ...rest] = p;
                if (v === undefined || rest.length) throw new TypeError("each pair must have a name and a value");
                this.#list.push([str(k), str(v)]);
            }
        } else {
            this.#read(str(init));
        }
    }
    #read(s) {
        const plain = (t) => {
            t = t.replaceAll("+", " ");
            // Bytes that are not UTF-8 become replacement characters, one by one here.
            return t.replace(/(?:%[0-9a-f]{2})+/gi, (m) => { try { return decodeURIComponent(m); } catch { return "\ufffd"; } });
        };
        this.#list = s.replace(/^\?/, "").split("&").filter(Boolean).map((p) => {
            const i = p.indexOf("=");
            return i < 0 ? [plain(p), ""] : [plain(p.slice(0, i)), plain(p.slice(i + 1))];
        });
    }
    static link(p, s, changed) {
        p.#changed = null;
        p.#read(s);
        p.#changed = changed;
    }
    #tell() { this.#changed?.(this.toString()); }
    get size() { return this.#list.length; }
    append(k, v) { this.#list.push([str(k), str(v)]); this.#tell(); }
    delete(k, v) {
        this.#list = this.#list.filter((p) => p[0] !== str(k) || v !== undefined && p[1] !== str(v));
        this.#tell();
    }
    get(k) { return this.#list.find((p) => p[0] === str(k))?.[1] ?? null; }
    getAll(k) { return this.#list.filter((p) => p[0] === str(k)).map((p) => p[1]); }
    has(k, v) { return this.#list.some((p) => p[0] === str(k) && (v === undefined || p[1] === str(v))); }
    set(k, v) {
        const i = this.#list.findIndex((p) => p[0] === str(k));
        if (i < 0) this.#list.push([str(k), str(v)]);
        else this.#list = this.#list.filter((p, j) => j <= i || p[0] !== str(k)).with(i, [str(k), str(v)]);
        this.#tell();
    }
    sort() { this.#list.sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0); this.#tell(); }
    forEach(f, t) { for (const [k, v] of this.#list) f.call(t, v, k, this); }
    keys() { return this.#list.map((p) => p[0]).values(); }
    values() { return this.#list.map((p) => p[1]).values(); }
    entries() { return this.#list.map((p) => [...p]).values(); }
    [Symbol.iterator]() { return this.entries(); }
    toString() {
        const plain = (s) => encodeURIComponent(s.toWellFormed()).replace(/%20|[!'()~]/g, (c) => c === "%20" ? "+" : "%" + c.charCodeAt(0).toString(16).toUpperCase());
        return this.#list.map(([k, v]) => plain(k) + "=" + plain(v)).join("&");
    }
}
const linkParams = URLSearchParams.link;
delete URLSearchParams.link;
tag(URLSearchParams.prototype, "URLSearchParams");
hide(g, "URLSearchParams", URLSearchParams);

// The address `p` with one part changed; the old one if that is not possible.
function change(p, k, v) {
    v = str(v);
    const now = Object.fromEntries(PARTS.map((n, i) => [n, p[i]]));
    if (p[5] === "" && !["protocol", "pathname", "search", "hash"].includes(k)) return p;
    now[k] = v;
    if (k === "protocol") now.protocol = v.replace(/:.*$/s, "") + ":";
    if (k === "host") [now.hostname, now.port] = [v.replace(/:\d*$/, ""), /:(\d+)$/.exec(v)?.[1] ?? now.port];
    if (k === "port") now.port = /^\d*/.exec(v)[0];
    if (k === "hostname" && /[/?#:@\\]/.test(v)) return p;
    if (k === "username" || k === "password") now[k] = encodeURIComponent(v);
    if (k === "pathname") now.pathname = v.replace(/[?#]/g, encodeURIComponent);
    if (k === "search") now.search = v === "" ? "" : "?" + v.replace(/^\?/, "").replaceAll("#", "%23");
    if (k === "hash") now.hash = v === "" ? "" : "#" + v.replace(/^#/, "");
    if (p[5] !== "" && !/^[/\\]/.test(now.pathname)) now.pathname = "/" + now.pathname;
    const who = now.username || now.password ? now.username + (now.password && ":" + now.password) + "@" : "";
    const host = p[5] !== "" || p[1] === "file:" ? "//" + who + now.hostname + (now.port && ":" + now.port) : "";
    return h.url(now.protocol + host + now.pathname + now.search + now.hash) ?? p;
}

class URL {
    #p;
    #q = null;
    constructor(url, base) {
        this.#p = h.url(str(url), base === undefined ? undefined : str(base));
        if (!this.#p) throw new TypeError(`Failed to construct 'URL': Invalid URL`);
    }
    static canParse(url, base) { return h.url(str(url), base === undefined ? undefined : str(base)) !== null; }
    static parse(url, base) { return URL.canParse(url, base) ? new URL(url, base) : null; }
    static part(u, i) { return u.#p[i]; }
    static set(u, k, v) {
        if (k === "href") {
            const p = h.url(str(v));
            if (!p) throw new TypeError("Invalid URL");
            u.#p = p;
        } else {
            u.#p = change(u.#p, k, v);
        }
        if (u.#q && (k === "href" || k === "search")) u.#link();
    }
    #link() { linkParams(this.#q, this.#p[8], (s) => { this.#p = change(this.#p, "search", s); }); }
    get searchParams() {
        if (!this.#q) {
            this.#q = new URLSearchParams();
            this.#link();
        }
        return this.#q;
    }
    toString() { return this.#p[0]; }
    toJSON() { return this.#p[0]; }
}
const { part, set: setPart } = URL;
delete URL.part;
delete URL.set;
PARTS.forEach((k, i) => defineProperty(URL.prototype, k, {
    get() { return part(this, i); },
    set: k === "origin" ? undefined : function (v) { setPart(this, k, v); },
    enumerable: true,
    configurable: true,
}));
tag(URL.prototype, "URL");
hide(g, "URL", URL);

const here = () => h.url(h.address()) ?? [h.address(), "about:", "", "", "", "", "", "", "", "", "null"];
const location = {};
PARTS.forEach((k, i) => {
    if (k === "username" || k === "password") return;
    defineProperty(location, k, {
        get: () => here()[i],
        set: k === "origin" ? undefined : (v) => {
            if (k === "hash") goHash(change(here(), k, v)[0]);
            else h.navigate(k === "href" ? str(v) : change(here(), k, v)[0]);
        },
        enumerable: true,
    });
});
// A new fragment stays on this page: the browser scrolls, scripts are told.
function goHash(url, replace = false) {
    const oldURL = h.address();
    if (url === oldURL) return;
    h.setAddress(url);
    h.navigate(here()[9] || "#", 3);
    push(null, replace);
    setTimeout(() => g.dispatchEvent(new HashChangeEvent("hashchange", { oldURL, newURL: url })), 0);
}
add(location, {
    assign(u) { h.navigate(str(u)); },
    replace(u) { h.navigate(str(u), 1); },
    reload() { h.navigate(h.address(), 2); },
    toString() { return h.address(); },
});
defineProperty(g, "location", { get: () => location, set: (v) => { h.navigate(str(v)); }, enumerable: true });

// The entries of this page; earlier and later pages are the browser's.
let entries = [{ state: null, url: h.address() }], at = 0;
function push(state, replace, url = h.address()) {
    if (replace) {
        entries[at] = { state, url };
    } else {
        entries = [...entries.slice(Math.max(0, at - 98), at + 1), { state, url }];
        at = entries.length - 1;
    }
    h.entered(entries.map((e) => e.url), at, !replace);
}
function enter(state, url, replace) {
    state = structuredClone(state);
    if (url != null) {
        const u = h.url(str(url), h.base());
        if (!u || u[10] !== here()[10] || u[10] === "null" && u[0].split("#")[0] !== h.address().split("#")[0]) {
            throw new DOMException("a history entry cannot have an address of another origin", "SecurityError");
        }
        h.setAddress(u[0]);
    }
    push(state, replace);
}
// Goes to another entry of this page.
function show(to) {
    if (!entries[to]) return;
    const oldURL = h.address();
    at = to;
    h.setAddress(entries[at].url);
    h.entered(entries.map((e) => e.url), at, false);
    g.dispatchEvent(new PopStateEvent("popstate", { state: entries[at].state }));
    const newURL = h.address();
    if (newURL !== oldURL && newURL.split("#")[0] === oldURL.split("#")[0]) {
        g.dispatchEvent(new HashChangeEvent("hashchange", { oldURL, newURL }));
    }
}
const history = {
    get length() { return entries.length; },
    get state() { return entries[at].state; },
    scrollRestoration: "auto",
};
add(history, {
    pushState(state, _, url) { enter(state, url, false); },
    replaceState(state, _, url) { enter(state, url, true); },
    go(n = 0) {
        const to = at + (Math.trunc(n) || 0);
        if (to === at) return n ? undefined : location.reload();
        // The pages before and after this one.
        if (!entries[to]) return h.travel(to < 0 ? to : to - entries.length + 1);
        setTimeout(() => show(to), 0);
    },
    back() { this.go(-1); },
    forward() { this.go(1); },
});
hide(g, "history", history);

// ---- window ----

for (const k of ["self", "parent", "top", "frames"]) hide(g, k, g);
hide(g, "origin", here()[10]);
hide(g, "name", "");
hide(g, "closed", false);
hide(g, "opener", null);
hide(g, "devicePixelRatio", 1);
hide(g, "length", 0);
hide(g, "frameElement", null);
hide(g, "isSecureContext", /^(https|file):/.test(h.address()) || /^http:\/\/(localhost|127\.0\.0\.1|\[::1\])([:/]|$)/.test(h.address()));
hide(g, "crossOriginIsolated", false);
for (const k of ["screenX", "screenY", "screenLeft", "screenTop"]) hide(g, k, 0);
for (const k of ["menubar", "toolbar", "locationbar", "personalbar", "scrollbars", "statusbar"]) hide(g, k, { visible: true });
hide(g, "status", "");
for (const [k, of] of [["outerWidth", "innerWidth"], ["outerHeight", "innerHeight"]]) defineProperty(g, k, { get: () => g[of], configurable: true });
hide(g, "screen", {
    get width() { return g.innerWidth; },
    get height() { return g.innerHeight; },
    get availWidth() { return g.innerWidth; },
    get availHeight() { return g.innerHeight; },
    colorDepth: 24,
    pixelDepth: 24,
});
const place = (x, y) => typeof x === "object" && x !== null ? [x.left, x.top] : [x, y];
function scrollTo(x, y) {
    const [l, t] = place(x, y);
    h.scroll(Number(l ?? g.scrollX) || 0, Number(t ?? g.scrollY) || 0);
}
function scrollBy(x, y) {
    const [l, t] = place(x, y);
    h.scroll(g.scrollX + (Number(l) || 0), g.scrollY + (Number(t) || 0));
}
for (const f of [scrollTo, scrollBy]) hide(g, f.name, f);
hide(g, "scroll", scrollTo);
for (const f of ["focus", "blur", "stop", "print", "close", "moveTo", "moveBy", "resizeTo", "resizeBy"]) hide(g, f, { [f]() {} }[f]);
// Only the user opens windows.
hide(g, "open", function open() { return null; });
hide(g, "reportError", function reportError(e) { h.report(e); });
hide(g, "postMessage", function postMessage(data, to = "/") {
    if (typeof to === "object") to = to?.targetOrigin ?? "/";
    data = structuredClone(data);
    if (to !== "*" && to !== "/" && h.url(str(to))?.[10] !== here()[10]) return;
    setTimeout(() => g.dispatchEvent(new g.MessageEvent("message", { data, origin: here()[10], source: g })), 0);
});
const navigator = { userAgent: h.agent, language: "th-TH", languages: Object.freeze(["th-TH", "en"]), onLine: true, cookieEnabled: true, platform: "Ochre OS",
    vendor: "", appName: "Netscape", appVersion: h.agent.replace("Mozilla/", ""), product: "Gecko", maxTouchPoints: 0, hardwareConcurrency: 1, webdriver: false, doNotTrack: null };
add(navigator, { javaEnabled: () => false, appCodeName: "Mozilla", productSub: "20030107", vendorSub: "", plugins: [], mimeTypes: [], pdfViewerEnabled: false, deviceMemory: 4 });
hide(g, "navigator", navigator);
hide(g, "clientInformation", navigator);
class VisualViewport extends EventTarget {
    get width() { return g.innerWidth; }
    get height() { return g.innerHeight; }
    get pageLeft() { return g.scrollX; }
    get pageTop() { return g.scrollY; }
}
add(VisualViewport.prototype, { offsetLeft: 0, offsetTop: 0, scale: 1 });
hide(g, "VisualViewport", VisualViewport);
hide(g, "visualViewport", new VisualViewport());
// The things of the window have interfaces too; what is on the object itself stays there.
for (const [k, o] of Object.entries({ Location: location, History: history, Navigator: navigator, Screen: g.screen })) Object.setPrototypeOf(o, face(k).prototype);

// Elements can be reached by their id as if it were a global variable, unless
// something else has that name.
const element = (k) => typeof k === "string" && !k.startsWith("on") && g.document?.getElementById(k) || undefined;
const win = Object.create(EventTarget.prototype);
face("Window", win);
Object.setPrototypeOf(g, new Proxy(Object.create(win), {
    get: (t, k, self) => k in t ? Reflect.get(t, k, self) : element(k),
    has: (t, k) => k in t || element(k) !== undefined,
}));

// What the layout engine knows of an element; before the first layout, what its attribute says.
const computed = new WeakMap();
const readOnly = () => { throw new DOMException("the computed style is read-only", "NoModificationAllowedError"); };
hide(g, "getComputedStyle", function getComputedStyle(e, pseudo) {
    if (!(e instanceof g.Element)) throw new TypeError("parameter 1 is not of type 'Element'");
    // Boxes made by style sheets are not known here.
    if (pseudo && /^::?(before|after)$/.test(pseudo)) return new Proxy({ getPropertyValue: () => "" }, { get: (t, k) => t[k] ?? (typeof k === "string" ? "" : undefined) });
    return cached(computed, e, (e) => {
        const t = Object.create(CSSStyleDeclaration.prototype);
        const value = (k) => h.computed(e, k);
        const own = { getPropertyValue: (k) => value(str(k)), getPropertyPriority: () => "", setProperty: readOnly, removeProperty: readOnly, cssText: "", length: 0, item: () => "", parentRule: null };
        return new Proxy(t, {
            get: (t, k) => typeof k === "symbol" ? t[k] : k in own ? own[k] : value(cssName(k)),
            set: readOnly,
            has: (t, k) => typeof k === "string" && /^[a-zA-Z-]+$/.test(k),
        });
    });
});

// Media queries about the size of the window and a few preferences.
const length = (v) => parseFloat(v) * (/r?em$/.test(v) ? 16 : 1);
const RANGE = /^\(\s*(?:([\d.]+(?:px|r?em)?)\s*([<>]=?|=)\s*)?(width|height)\s*(?:([<>]=?|=)\s*([\d.]+(?:px|r?em)?)\s*)?\)$/;
const compare = (a, how, b) => how[0] === "<" && a < b || how[0] === ">" && a > b || how.endsWith("=") && a === b;
function media(query) {
    return query.toLowerCase().split(",").some((q) => {
        q = q.trim();
        const not = /^not\s/.test(q);
        const ok = q.replace(/^(not|only)\s+/, "").split(/\s+and\s+/).every((p) => {
            if (/^(all|screen)?$/.test(p)) return true;
            const r = RANGE.exec(p);
            if (r && (r[1] || r[5])) {
                const now = r[3] === "width" ? g.innerWidth : g.innerHeight;
                return (!r[1] || compare(length(r[1]), r[2], now)) && (!r[5] || compare(now, r[4], length(r[5])));
            }
            const [, k, v] = /^\(\s*([a-z-]+)\s*(?::\s*([^)]*?)\s*)?\)$/.exec(p) ?? [];
            const px = length(v), w = g.innerWidth, t = g.innerHeight;
            switch (k) {
                case "min-width": return w >= px;
                case "max-width": return w <= px;
                case "width": return w === px;
                case "min-height": return t >= px;
                case "max-height": return t <= px;
                case "height": return t === px;
                case "orientation": return v === (w > t ? "landscape" : "portrait");
                case "prefers-color-scheme": return v === "light";
                case "prefers-reduced-motion": return v === "no-preference";
                case "hover": case "any-hover": return v === undefined || v === "hover";
                case "pointer": case "any-pointer": return v === undefined || v === "fine";
                default: return false;
            }
        });
        return ok !== not;
    });
}
class MediaQueryList extends EventTarget {
    constructor(q) {
        super();
        this.media = q;
        this.onchange = null;
    }
    get matches() { return media(this.media); }
    addListener(f) { this.addEventListener("change", f); }
    removeListener(f) { this.removeEventListener("change", f); }
}
const watched = [];
hide(g, "matchMedia", function matchMedia(q) {
    const m = new MediaQueryList(str(q));
    if (watched.length < 1000) watched.push([m, m.matches]);
    return m;
});
g.addEventListener("resize", () => {
    for (const w of watched) {
        const matches = w[0].matches;
        if (matches === w[1]) continue;
        w[1] = matches;
        const e = Object.assign(new Event("change"), { matches, media: w[0].media });
        w[0].dispatchEvent(e);
    }
});

// The style sheets bring the fonts, and the layout does not wait for them, so scripts need not either.
class FontFace {
    #why = null;
    constructor(family, source, more = {}) {
        for (const k of ["style", "weight", "stretch", "display"]) this[k] = str(more[k] ?? (k === "display" ? "auto" : "normal"));
        Object.assign(this, { family: str(family), unicodeRange: str(more.unicodeRange ?? "U+0-10FFFF"), featureSettings: str(more.featureSettings ?? "normal"), status: "unloaded" });
    }
    // A font that a script brings is not used.
    load() {
        this.status = "error";
        this.#why ??= Promise.reject(new DOMException("fonts of scripts are not supported", "NetworkError"));
        return this.#why;
    }
    get loaded() { return this.#why ?? new Promise(() => {}); }
}
class FontFaceSet extends EventTarget {
    #all = new Set();
    #ready = Promise.resolve(this);
    onloading = null;
    onloadingdone = null;
    onloadingerror = null;
    get ready() { return this.#ready; }
    get status() { return "loaded"; }
    get size() { return this.#all.size; }
    add(f) { this.#all.add(f); return this; }
    delete(f) { return this.#all.delete(f); }
    clear() { this.#all.clear(); }
    has(f) { return this.#all.has(f); }
    forEach(f, t) { this.#all.forEach((x) => f.call(t, x, x, this)); }
    keys() { return this.#all.keys(); }
    values() { return this.#all.values(); }
    entries() { return this.#all.entries(); }
    [Symbol.iterator]() { return this.#all.values(); }
    check() { return true; }
    load() { return Promise.resolve([]); }
}
for (const C of [FontFace, FontFaceSet]) {
    tag(C.prototype, C.name);
    hide(g, C.name, C);
}
hide(g.document, "fonts", new FontFaceSet());

function storage(i) {
    const s = Object.create(Storage.prototype);
    const own = (k) => typeof k === "string" && !(k in s);
    const p = new Proxy(s, {
        get: (t, k) => own(k) ? h.stored(i, k) ?? undefined : Reflect.get(t, k, p),
        set(t, k, v) { h.store(i, k, str(v)); return true; },
        has: (t, k) => k in t || h.stored(i, k) !== null,
        deleteProperty(t, k) { h.store(i, k); return true; },
        ownKeys: () => h.storedKeys(i),
        getOwnPropertyDescriptor(t, k) {
            const v = own(k) ? h.stored(i, k) : null;
            return v === null ? undefined : { value: v, writable: true, enumerable: true, configurable: true };
        },
    });
    stores.set(p, i);
    return p;
}
const stores = new WeakMap();
class Storage {
    constructor() { throw new TypeError("Illegal constructor"); }
    getItem(k) { return h.stored(stores.get(this), k); }
    setItem(k, v) { h.store(stores.get(this), k, str(v)); }
    removeItem(k) { h.store(stores.get(this), k); }
    clear() { for (const k of h.storedKeys(stores.get(this))) h.store(stores.get(this), k); }
    key(i) { return h.storedKeys(stores.get(this))[i] ?? null; }
    get length() { return h.storedKeys(stores.get(this)).length; }
}
tag(Storage.prototype, "Storage");
hide(g, "Storage", Storage);
hide(g, "localStorage", storage(0));
hide(g, "sessionStorage", storage(1));

// ---- text and bytes ----

const ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const bad = (m) => new DOMException(m, "InvalidCharacterError");
hide(g, "btoa", function btoa(s) {
    s = str(s);
    if (/[^\0-\xff]/.test(s)) throw bad("the string contains characters outside of the Latin1 range");
    const out = [];
    for (let i = 0; i < s.length; i += 3) {
        const n = s.charCodeAt(i) << 16 | (s.charCodeAt(i + 1) || 0) << 8 | (s.charCodeAt(i + 2) || 0);
        out.push(ALPHABET[n >> 18] + ALPHABET[n >> 12 & 63] + (i + 1 < s.length ? ALPHABET[n >> 6 & 63] : "=") + (i + 2 < s.length ? ALPHABET[n & 63] : "="));
    }
    return out.join("");
});
hide(g, "atob", function atob(s) {
    s = str(s).replace(/[ \t\n\f\r]/g, "");
    if (s.length % 4 === 0) s = s.replace(/==?$/, "");
    if (s.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(s)) throw bad("the string to be decoded is not correctly encoded");
    const out = [];
    for (let i = 0; i < s.length; i += 4) {
        const c = [0, 1, 2, 3].map((j) => ALPHABET.indexOf(s[i + j] ?? "A")), n = c[0] << 18 | c[1] << 12 | c[2] << 6 | c[3];
        out.push(String.fromCharCode(...[n >> 16, n >> 8 & 255, n & 255].slice(0, Math.min(3, s.length - i - 1))));
    }
    return out.join("");
});
hide(g, "TextEncoder", class TextEncoder {
    get encoding() { return "utf-8"; }
    encode(s = "") { return h.utf8(str(s)); }
});
hide(g, "TextDecoder", class TextDecoder {
    #fatal;
    #bom;
    // The first bytes of a character that goes on in the next piece, and whether one came before.
    #left = [];
    #on = false;
    constructor(label = "utf-8", o = {}) {
        if (!/^\s*(utf-?8|unicode-1-1-utf-8)\s*$/i.test(label)) throw new RangeError(`the encoding '${label}' is not supported`);
        this.#fatal = !!o.fatal;
        this.#bom = !!o.ignoreBOM;
    }
    get encoding() { return "utf-8"; }
    get fatal() { return this.#fatal; }
    get ignoreBOM() { return this.#bom; }
    decode(b, o) {
        const more = !!o?.stream, first = !this.#on;
        if (more || this.#left.length) {
            const v = b === undefined ? [] : b instanceof ArrayBuffer ? new Uint8Array(b) : new Uint8Array(b.buffer, b.byteOffset, b.byteLength);
            const all = new Uint8Array(this.#left.length + v.length);
            all.set(this.#left);
            all.set(v, this.#left.length);
            let end = all.length;
            if (more) {
                // A character has four bytes at most; its first one tells how many.
                for (let i = 1; i <= 3 && i <= all.length; i++) {
                    const c = all[all.length - i];
                    if (c < 0x80) break;
                    if (c >= 0xc0) {
                        if ((c >= 0xf0 ? 4 : c >= 0xe0 ? 3 : 2) > i) end -= i;
                        break;
                    }
                }
            }
            this.#left = [...all.subarray(end)];
            b = all.subarray(0, end);
        }
        const s = b === undefined ? "" : h.fromUtf8(b, this.#fatal);
        this.#on = more && (!first || s !== "");
        return this.#bom || !first ? s : s.replace(/^\ufeff/, "");
    }
});
const crypto = {
    getRandomValues(a) {
        if (!ArrayBuffer.isView(a) || /^(Float|Data)/.test(a[Symbol.toStringTag])) throw new DOMException("an integer array is needed", "TypeMismatchError");
        if (a.byteLength > 65536) throw new DOMException("too many bytes asked for", "QuotaExceededError");
        new Uint8Array(a.buffer, a.byteOffset, a.byteLength).set(h.random(a.byteLength));
        return a;
    },
    randomUUID() {
        const b = h.random(16);
        b[6] = b[6] & 15 | 64;
        b[8] = b[8] & 63 | 128;
        return Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("").replace(/^(.{8})(.{4})(.{4})(.{4})/, "$1-$2-$3-$4-");
    },
};
// Not there at all unless the browser has good random numbers to give.
defineProperty(g, "crypto", { get: () => h.random(0) ? crypto : undefined, configurable: true });

const CSS = {
    escape(s) {
        s = str(s);
        return s.replace(/[\0-\x2c\x2e\x2f\x3a-\x40\x5b-\x5e\x60\x7b-\x7f]|^-?\d|^-$/g, (c) => {
            if (c === "\0") return "\ufffd";
            if (/^[\x01-\x1f\x7f]$/.test(c)) return "\\" + c.charCodeAt(0).toString(16) + " ";
            if (/\d$/.test(c)) return c.slice(0, -1) + "\\" + c.charCodeAt(c.length - 1).toString(16) + " ";
            return "\\" + c;
        });
    },
};
hide(g, "CSS", CSS);

Object.assign(h, { add, hide, tag, event, guard, face });
made.kinds = Object.entries(kinds).flat();
[made.html, made.svg, made.unknown] = [HTML, SVG, protos.Unknown];
made.go = (n) => show(at + n);
made.goHash = goHash;
// The names in an import map, each followed by its address.
made.importMap = (s) => Object.entries(JSON.parse(s).imports ?? {}).flatMap(([k, v]) => {
    const u = h.url(str(v), h.base());
    return u ? [k, u[0]] : [];
});
return made;
})
