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
function face(name, proto) {
    const C = { [name]: function () { throw new TypeError("Illegal constructor"); } }[name];
    if (proto) {
        defineProperty(C, "prototype", { value: proto, writable: false });
        hide(proto, "constructor", C);
        tag(proto, name);
    }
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
});
event("PointerEvent", MouseEvent, { pointerId: 0, width: 1, height: 1, pressure: 0, pointerType: "", isPrimary: false });
event("WheelEvent", MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 });
event("KeyboardEvent", UIEvent, { ...keys, key: "", code: "", location: 0, repeat: false, isComposing: false, keyCode: 0, charCode: 0, which: 0 });
event("InputEvent", UIEvent, { data: null, inputType: "", isComposing: false });
event("FocusEvent", UIEvent, { relatedTarget: null });
event("SubmitEvent", Event, { submitter: null });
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
add(h.Text, data);
add(h.Comment, data);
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
hide(g, "HTMLCollection", g.NodeList);
add(h.NodeList, {
    item(i) { return this[i] ?? null; },
    namedItem(n) { return this.find((e) => e.id === n || e.getAttribute("name") === n) ?? null; },
});

// ---- elements ----

face("Element", h.Element);
hide(g, "HTMLElement", g.Element);
const kinds = { Anchor: "a", Image: "img", Input: "input", Button: "button", Form: "form", Select: "select", Option: "option", TextArea: "textarea",
    Div: "div", Span: "span", Paragraph: "p", Script: "script", Style: "style", Link: "link", Meta: "meta", Template: "template", Table: "table",
    TableRow: "tr", TableCell: "td th", Label: "label", Canvas: "canvas", Video: "video", Audio: "audio", IFrame: "iframe", Body: "body", Head: "head",
    Html: "html", UList: "ul", OList: "ol", LI: "li", Heading: "h1 h2 h3 h4 h5 h6", Dialog: "dialog", Details: "details", Title: "title", Base: "base" };
for (const [k, tags] of Object.entries(kinds)) {
    const names = tags.toUpperCase().split(" ");
    const C = face(`HTML${k}Element`);
    defineProperty(C, "prototype", { value: Object.create(h.Element) });
    defineProperty(C, Symbol.hasInstance, { value: (e) => e instanceof g.Element && names.includes(e.tagName) });
}
hide(g, "Image", function Image(w, hh) {
    const e = g.document.createElement("img");
    if (w !== undefined) e.width = w;
    if (hh !== undefined) e.height = hh;
    return e;
});
hide(g, "Option", function Option(text = "", value, selected) {
    const e = g.document.createElement("option");
    e.textContent = text;
    if (value !== undefined) e.value = value;
    if (selected) e.setAttribute("selected", "");
    return e;
});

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
    "content", "media", "max", "min", "step", "wrap", "label", "crossOrigin", "integrity", "referrerPolicy", "srcset", "sizes", "loading", "download",
    "slot", "accessKey", "enctype", "align", "charset", "role", "defaultValue=value"], (v) => v ?? "", put);
reflect(["href", "src", "action", "poster"], (v) => v === null ? "" : h.url(v, h.base())?.[0] ?? v, put);
reflect(["hidden", "disabled", "required", "readOnly", "multiple", "autofocus", "open", "controls", "loop", "muted", "autoplay", "defer",
    "noModule", "noValidate", "defaultChecked=checked", "defaultSelected=selected", "reversed", "allowFullscreen"],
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
reflect(["size", "cols", "start"], number(0), put);
reflect(["width", "height"], (v, e, a) => number(e[a === "width" ? "offsetWidth" : "offsetHeight"])(v), put);
reflect(["tabIndex"], (v, e) => number(/^(A|BUTTON|INPUT|SELECT|TEXTAREA|IFRAME)$/.test(e.tagName) ? 0 : -1)(v), put);
reflect(["type"], (v, e) => {
    const t = (v ?? "").toLowerCase();
    if (e.tagName === "INPUT") return t || "text";
    if (e.tagName === "BUTTON") return t === "button" || t === "reset" ? t : "submit";
    if (e.tagName === "SELECT") return e.multiple ? "select-multiple" : "select-one";
    return e.tagName === "TEXTAREA" ? "textarea" : v ?? "";
}, put);
reflect(["method"], (v) => /^(post|dialog)$/i.test(v) ? v.toLowerCase() : "get", put);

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
const styles = new WeakMap(), classes = new WeakMap(), rels = new WeakMap(), sets = new WeakMap();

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

const options = (e) => e.querySelectorAll("option");
const fields = "input, select, textarea, button, fieldset, output";
const viaUrl = (i) => function () { return h.url(this.getAttribute("href") ?? "", h.base())?.[i] ?? ""; };
add(h.Element, {
    get localName() { return this.tagName.toLowerCase(); },
    get namespaceURI() { return "http://www.w3.org/1999/xhtml"; },
    get classList() { return cached(classes, this, (e) => new DOMTokenList(e, "class")); },
    set classList(v) { this.className = v; },
    get relList() { return cached(rels, this, (e) => new DOMTokenList(e, "rel")); },
    get style() { return cached(styles, this, styleOf); },
    set style(v) { this.setAttribute("style", v); },
    get dataset() { return cached(sets, this, dataset); },
    get attributes() {
        const all = h.attributes(this).map((name) => ({ name, localName: name, value: this.getAttribute(name), specified: true, nodeType: 2 }));
        for (const a of all) if (!(a.name in all)) hide(all, a.name, a);
        hide(all, "getNamedItem", (n) => all.find((a) => a.name === n) ?? null);
        hide(all, "item", (i) => all[i] ?? null);
        return all;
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
    get offsetTop() { return this.getBoundingClientRect().top + g.scrollY; },
    get offsetLeft() { return this.getBoundingClientRect().left + g.scrollX; },
    get offsetParent() { return this.isConnected && this.offsetWidth + this.offsetHeight > 0 && this !== g.document.body ? g.document.body : null; },
    get clientWidth() { return this === g.document.documentElement ? g.innerWidth : this.offsetWidth; },
    get clientHeight() { return this === g.document.documentElement ? g.innerHeight : this.offsetHeight; },
    getClientRects() { return this.offsetWidth + this.offsetHeight > 0 ? [this.getBoundingClientRect()] : []; },
    get content() {
        return this.tagName === "TEMPLATE" ? h.content(this) : this.getAttribute("content") ?? "";
    },
    set content(v) { this.setAttribute("content", v); },
    // Links.
    get protocol() { return viaUrl(1).call(this); },
    get host() { return viaUrl(4).call(this); },
    get hostname() { return viaUrl(5).call(this); },
    get port() { return viaUrl(6).call(this); },
    get pathname() { return viaUrl(7).call(this); },
    get search() { return viaUrl(8).call(this); },
    get hash() { return viaUrl(9).call(this); },
    get origin() { return viaUrl(10).call(this); },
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
    get visibilityState() { return "visible"; },
    get hidden() { return false; },
    get scrollingElement() { return this.documentElement; },
    get doctype() { return this.childNodes.find((n) => n.nodeType === 10) ?? null; },
    hasFocus() { return true; },
    getElementsByName(n) { return this.querySelectorAll("[name]").filter((e) => e.getAttribute("name") === str(n)); },
    createElementNS(_, name) { return this.createElement(str(name).replace(/^.*:/, "")); },
    createEvent(kind) {
        const C = { customevent: CustomEvent, mouseevent: MouseEvent, mouseevents: MouseEvent, uievent: UIEvent }[str(kind).toLowerCase()] ?? Event;
        return new C("");
    },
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

const PARTS = ["href", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash", "origin"];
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
tag(location, "Location");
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
tag(history, "History");
hide(g, "history", history);

// ---- window ----

for (const k of ["self", "parent", "top", "frames"]) hide(g, k, g);
hide(g, "origin", here()[10]);
hide(g, "name", "");
hide(g, "closed", false);
hide(g, "opener", null);
hide(g, "devicePixelRatio", 1);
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
const navigator = { userAgent: h.agent, language: "th-TH", languages: Object.freeze(["th-TH", "en"]), onLine: true, cookieEnabled: true, platform: "Ochre OS",
    vendor: "", appName: "Netscape", appVersion: h.agent.replace("Mozilla/", ""), product: "Gecko", maxTouchPoints: 0, hardwareConcurrency: 1, webdriver: false, doNotTrack: null };
tag(navigator, "Navigator");
hide(g, "navigator", navigator);

// Elements can be reached by their id as if it were a global variable, unless
// something else has that name.
const element = (k) => typeof k === "string" && !k.startsWith("on") && g.document?.getElementById(k) || undefined;
Object.setPrototypeOf(g, new Proxy(Object.create(EventTarget.prototype), {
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
function media(query) {
    return query.toLowerCase().split(",").some((q) => {
        q = q.trim();
        const not = /^not\s/.test(q);
        const ok = q.replace(/^(not|only)\s+/, "").split(/\s+and\s+/).every((p) => {
            if (/^(all|screen)?$/.test(p)) return true;
            const [, k, v] = /^\(\s*([a-z-]+)\s*(?::\s*([^)]*?)\s*)?\)$/.exec(p) ?? [];
            const px = parseFloat(v) * (/r?em$/.test(v) ? 16 : 1), w = g.innerWidth, t = g.innerHeight;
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

const performance = { timeOrigin: h.began() };
add(performance, { now: () => h.elapsed(), mark() {}, measure() {}, getEntriesByType: () => [], getEntriesByName: () => [] });
hide(g, "performance", performance);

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
    constructor(label = "utf-8", o = {}) {
        if (!/^\s*(utf-?8|unicode-1-1-utf-8)\s*$/i.test(label)) throw new RangeError(`the encoding '${label}' is not supported`);
        this.#fatal = !!o.fatal;
        this.#bom = !!o.ignoreBOM;
    }
    get encoding() { return "utf-8"; }
    get fatal() { return this.#fatal; }
    get ignoreBOM() { return this.#bom; }
    decode(b) {
        const s = b === undefined ? "" : h.fromUtf8(b, this.#fatal);
        return this.#bom ? s : s.replace(/^\ufeff/, "");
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

Object.assign(h, { add, hide, tag, event, guard });
made.go = (n) => show(at + n);
made.goHash = goHash;
// The names in an import map, each followed by its address.
made.importMap = (s) => Object.entries(JSON.parse(s).imports ?? {}).flatMap(([k, v]) => {
    const u = h.url(str(v), h.base());
    return u ? [k, u[0]] : [];
});
return made;
})
