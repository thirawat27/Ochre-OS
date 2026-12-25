// Interfaces around the tree: who watches it, elements that scripts define,
// walks through it, and other documents. `changed`, `looked` and the others
// that this returns are called by `script.rs`.
(function (h) {
"use strict";
const g = globalThis;
const str = String;
const { hide, tag, add } = h;

// ---- MutationObserver ----

const observers = new Set();
let told = false;
function tell() {
    told = false;
    for (const o of [...observers]) h.guard(() => flush(o));
}
class MutationObserver {
    #f;
    #on = [];
    #records = [];
    constructor(f) {
        if (typeof f !== "function") throw new TypeError("parameter 1 is not of type 'Function'");
        this.#f = f;
    }
    observe(node, o = {}) {
        if (!(node instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'");
        const filter = o.attributeFilter && Array.from(o.attributeFilter, str);
        const q = { node, subtree: !!o.subtree, childList: !!o.childList, filter, attributes: o.attributes ?? !!(filter || o.attributeOldValue), oldAttributes: !!o.attributeOldValue,
            text: o.characterData ?? !!o.characterDataOldValue, oldText: !!o.characterDataOldValue };
        if (!q.childList && !q.attributes && !q.text) throw new TypeError("one of childList, attributes and characterData must be true");
        this.#on = this.#on.filter((x) => x.node !== node);
        this.#on.push(q);
        observers.add(this);
        h.watch(true);
    }
    disconnect() {
        this.#on = [];
        this.#records = [];
        observers.delete(this);
        h.watch(observers.size + defined.size > 0);
    }
    takeRecords() { return this.#records.splice(0); }
    static note(o, r) {
        let old = null, hit = false;
        for (const q of o.#on) {
            if (q.node !== r.target && !(q.subtree && q.node.contains(r.target))) continue;
            if (r.type === "childList" ? !q.childList : r.type === "characterData" ? !q.text : !q.attributes || q.filter && !q.filter.includes(r.attributeName)) continue;
            hit = true;
            if (r.type === "attributes" ? q.oldAttributes : q.oldText) old = r.oldValue;
        }
        if (!hit || o.#records.length >= 100000) return;
        o.#records.push(Object.assign(Object.create(MutationRecord.prototype), r, { oldValue: old }));
        if (!told) {
            told = true;
            queueMicrotask(tell);
        }
    }
    static flush(o) {
        const r = o.takeRecords();
        if (r.length) o.#f.call(o, r, o);
    }
}
const { note, flush } = MutationObserver;
delete MutationObserver.note;
delete MutationObserver.flush;
class MutationRecord {}
tag(MutationRecord.prototype, "MutationRecord");
tag(MutationObserver.prototype, "MutationObserver");
hide(g, "MutationRecord", MutationRecord);
hide(g, "MutationObserver", MutationObserver);

const TYPES = ["attributes", "characterData", "childList"];
// Called right after the tree changed, before the script goes on.
function changed(list) {
    for (const [type, target, attributeName, oldValue, addedNodes, removedNodes, previousSibling, nextSibling] of list) {
        if (observers.size) {
            const r = { type: TYPES[type], target, attributeName, attributeNamespace: null, oldValue, addedNodes, removedNodes, previousSibling, nextSibling };
            for (const o of observers) note(o, r);
        }
        if (!defined.size) continue;
        if (type === 0) {
            const d = made.get(target);
            if (d?.names.includes(attributeName)) h.guard(() => d.attributeChanged?.call(target, attributeName, oldValue, target.getAttribute(attributeName), null));
        } else if (type === 2) {
            for (const n of removedNodes) for (const e of h.customs(n)) connect(e);
            for (const n of addedNodes) for (const e of h.customs(n)) connect(e);
        }
    }
}

// ---- customElements ----

const defined = new Map(), names = new Map(), waiting = new Map();
// The definition of each element that was made or upgraded, and who is in the page.
const made = new WeakMap(), present = new WeakSet();
const building = [];
// The definition for an element: by its name, or by its attribute `is` for one that extends a
// kind of element that is there already.
function definition(e) {
    const own = defined.get(e.localName);
    if (own && !own.of) return own;
    const is = e.getAttribute("is"), d = is === null ? undefined : defined.get(is);
    return d?.of === e.localName ? d : undefined;
}
h.construct = (C) => {
    const name = C && names.get(C);
    if (!name) throw new TypeError("Illegal constructor");
    const b = building.at(-1), d = defined.get(name);
    let e;
    if (b?.C === C) {
        e = b.e;
        b.C = null;
    } else {
        e = h.element(d.of ?? name);
        if (d.of) e.setAttribute("is", name);
    }
    Object.setPrototypeOf(e, C.prototype);
    made.set(e, d);
    return e;
};

function upgrade(e) {
    const d = definition(e);
    if (!d || made.has(e)) return made.has(e);
    made.set(e, { names: [] });
    building.push({ C: d.C, e });
    try {
        new d.C();
        made.set(e, d);
    } catch (x) {
        h.report(x);
        return false;
    } finally {
        building.pop();
    }
    for (const k of d.names) {
        const v = e.getAttribute(k);
        if (v !== null) h.guard(() => d.attributeChanged?.call(e, k, null, v, null));
    }
    return true;
}
function connect(e) {
    const now = e.isConnected;
    if (now && !upgrade(e) || present.has(e) === now) return;
    const d = made.get(e);
    if (!d) return;
    if (now) {
        present.add(e);
        h.guard(() => d.connected?.call(e));
    } else {
        present.delete(e);
        h.guard(() => d.disconnected?.call(e));
    }
}
class CustomElementRegistry {
    define(name, C, o) {
        name = str(name);
        if (typeof C !== "function") throw new TypeError("parameter 2 is not a constructor");
        if (!/^[a-z][^A-Z\0-,/:-@[-^`{-\x7f]*-[^A-Z\0-,/:-@[-^`{-\x7f]*$/.test(name)) throw new DOMException(`'${name}' is not a valid custom element name`, "SyntaxError");
        if (defined.has(name) || names.has(C)) throw new DOMException(`the name '${name}' or the class was used already`, "NotSupportedError");
        const p = C.prototype, f = (k) => {
            if (p[k] !== undefined && typeof p[k] !== "function") throw new TypeError(`${k} is not a function`);
            return p[k];
        };
        const d = { C, connected: f("connectedCallback"), disconnected: f("disconnectedCallback"), attributeChanged: f("attributeChangedCallback"), names: [],
            of: o?.extends === undefined ? undefined : str(o.extends) };
        if (d.attributeChanged) d.names = Array.from(C.observedAttributes ?? [], str);
        defined.set(name, d);
        names.set(C, name);
        h.watch(true);
        for (const e of h.customs(document)) if (definition(e) === d) connect(e);
        waiting.get(name)?.resolve(C);
        waiting.delete(name);
    }
    get(name) { return defined.get(name)?.C; }
    getName(C) { return names.get(C) ?? null; }
    whenDefined(name) {
        if (defined.has(name)) return Promise.resolve(defined.get(name).C);
        if (!waiting.has(name)) waiting.set(name, Promise.withResolvers());
        return waiting.get(name).promise;
    }
    upgrade(root) { for (const e of h.customs(root)) upgrade(e); }
}
tag(CustomElementRegistry.prototype, "CustomElementRegistry");
hide(g, "CustomElementRegistry", CustomElementRegistry);
hide(g, "customElements", Object.create(CustomElementRegistry.prototype));
const createElement = Document.prototype.createElement;
add(Document.prototype, {
    createElement(name, o) {
        const e = createElement.call(this, name);
        // Its constructor runs at once.
        const is = typeof o === "object" ? o?.is : o;
        if (is !== undefined) e.setAttribute("is", is);
        if (defined.size && definition(e)) upgrade(e);
        return e;
    },
    importNode(n, deep = false) {
        const c = n.cloneNode(deep);
        if (defined.size) customElements.upgrade(c);
        return c;
    },
});

// A shadow tree is shown in the place of the children, which go into its slots.
class ElementInternals {
    constructor(key) { if (key !== h) throw new TypeError("Illegal constructor"); }
    get shadowRoot() { return shadows.get(hosts.get(this)) ?? null; }
    get form() { return hosts.get(this).closest("form"); }
    get labels() { return document.querySelectorAll("label").filter((l) => l.control === hosts.get(this)); }
    get willValidate() { return false; }
    setFormValue() {}
    setValidity() {}
    checkValidity() { return true; }
    reportValidity() { return true; }
}
const hosts = new WeakMap();
tag(ElementInternals.prototype, "ElementInternals");
hide(g, "ElementInternals", ElementInternals);
class ShadowRoot extends DocumentFragment {}
const shadows = new WeakMap();
// The shadow trees that are written in the page.
const planted = new WeakSet();
function plant(root) {
    for (const t of root.querySelectorAll("template[shadowrootmode]")) {
        const e = t.parentNode, mode = t.getAttribute("shadowrootmode").toLowerCase();
        t.remove();
        if (e?.nodeType !== 1 || shadows.has(e) || !/^(open|closed)$/.test(mode)) continue;
        const s = e.attachShadow({ mode });
        s.append(t.content);
        planted.add(e);
        plant(s);
    }
}
const html = Object.getOwnPropertyDescriptor(Element.prototype, "innerHTML");
Object.defineProperty(ShadowRoot.prototype, "innerHTML", html);
add(ShadowRoot.prototype, {
    get host() { return shadows.get(this).host; },
    get mode() { return shadows.get(this).mode; },
    get delegatesFocus() { return false; },
    get styleSheets() { return this.querySelectorAll("style").map((e) => e.sheet).filter(Boolean); },
    elementFromPoint(x, y) { return document.elementFromPoint(x, y); },
    elementsFromPoint(x, y) { return document.elementsFromPoint(x, y); },
    getSelection() { return selection; },
    get activeElement() { return this.contains(document.activeElement) ? document.activeElement : null; },
});
add(ShadowRoot.prototype, h.adopt);
tag(ShadowRoot.prototype, "ShadowRoot");
hide(g, "ShadowRoot", ShadowRoot);
add(Element.prototype, {
    attachShadow(o) {
        if (o?.mode !== "open" && o?.mode !== "closed") throw new TypeError("the mode must be open or closed");
        if (planted.delete(this)) {
            // The page had this tree already: a script that makes one begins anew.
            const s = shadows.get(this);
            s.replaceChildren();
            shadows.get(s).mode = o.mode;
            return s;
        }
        if (shadows.has(this)) throw new DOMException("the element has a shadow tree already", "NotSupportedError");
        const s = Object.setPrototypeOf(h.shadow(this), ShadowRoot.prototype);
        shadows.set(this, s);
        shadows.set(s, { host: this, mode: o.mode });
        return s;
    },
    get shadowRoot() {
        const s = shadows.get(this);
        return s?.mode === "open" ? s : null;
    },
    attachInternals() {
        const i = new ElementInternals(h);
        hosts.set(i, this);
        i.states = new Set();
        return i;
    },
    get assignedSlot() {
        const s = this.parentNode && shadows.get(this.parentNode);
        return s?.querySelectorAll?.("slot").find((x) => (x.getAttribute("name") ?? "") === (this.getAttribute?.("slot") ?? "")) ?? null;
    },
    assignedNodes() {
        const root = this.getRootNode();
        if (this.localName !== "slot" || !(root instanceof ShadowRoot)) return [];
        const name = this.getAttribute("name") ?? "";
        return [...root.host.childNodes].filter((n) => n.nodeType === 1 ? (n.getAttribute("slot") ?? "") === name : n.nodeType === 3 && name === "");
    },
    assignedElements() { return this.assignedNodes().filter((n) => n.nodeType === 1); },
});

// ---- sizes and sight ----

class DOMRectReadOnly {
    constructor(x = 0, y = 0, width = 0, height = 0) {
        [this.x, this.y, this.width, this.height] = [x, y, width, height];
    }
    static fromRect(r = {}) { return new this(r.x, r.y, r.width, r.height); }
    get left() { return Math.min(this.x, this.x + this.width); }
    get top() { return Math.min(this.y, this.y + this.height); }
    get right() { return Math.max(this.x, this.x + this.width); }
    get bottom() { return Math.max(this.y, this.y + this.height); }
    toJSON() { return { x: this.x, y: this.y, width: this.width, height: this.height, top: this.top, right: this.right, bottom: this.bottom, left: this.left }; }
}
class DOMRect extends DOMRectReadOnly {}
for (const C of [DOMRectReadOnly, DOMRect]) {
    tag(C.prototype, C.name);
    hide(g, C.name, C);
}
const rect = (l, t, r, b) => new DOMRect(l, t, Math.max(0, r - l), Math.max(0, b - t));

const lookers = new Set();
function look(o, on) {
    if (on) lookers.add(o);
    else lookers.delete(o);
    h.look(lookers.size > 0);
}
// Called after the layout and when the page scrolls.
function looked() {
    for (const o of [...lookers]) h.guard(() => o[LOOK]());
}
const LOOK = Symbol();
class IntersectionObserver {
    #f;
    #seen = new Map();
    #records = [];
    #margin;
    constructor(f, o = {}) {
        if (typeof f !== "function") throw new TypeError("parameter 1 is not of type 'Function'");
        this.#f = f;
        this.root = o.root ?? null;
        this.thresholds = [o.threshold ?? 0].flat().map(Number).sort((a, b) => a - b);
        if (this.thresholds.some((t) => !(t >= 0 && t <= 1))) throw new RangeError("a threshold must be from 0 to 1");
        const m = str(o.rootMargin ?? "0px").trim().split(/\s+/).map((x) => /^(-?[\d.]+)(px|%)?$/.exec(x));
        if (m.length > 4 || m.some((x) => !x || !x[2] && Number(x[1]) !== 0)) throw new DOMException("rootMargin must be in pixels or percent", "SyntaxError");
        const [t, r = t, b = t, l = r] = m;
        this.#margin = [t, r, b, l];
        this.rootMargin = this.#margin.map((x) => x[1] + (x[2] ?? "px")).join(" ");
    }
    observe(e) {
        if (!(e instanceof Element)) throw new TypeError("parameter 1 is not of type 'Element'");
        if (!this.#seen.has(e)) this.#seen.set(e, -1);
        look(this, true);
    }
    unobserve(e) { this.#seen.delete(e); if (!this.#seen.size) look(this, false); }
    disconnect() { this.#seen.clear(); this.#records = []; look(this, false); }
    takeRecords() { return this.#records.splice(0); }
    [LOOK]() {
        const of = this.root instanceof Element ? this.root.getBoundingClientRect() : rect(0, 0, innerWidth, innerHeight);
        const by = this.#margin.map((x, i) => x[2] === "%" ? x[1] / 100 * (i % 2 ? of.width : of.height) : Number(x[1]));
        const rootBounds = rect(of.left - by[3], of.top - by[0], of.right + by[1], of.bottom + by[2]);
        for (const [target, before] of this.#seen) {
            const r = target.getBoundingClientRect(), shown = target.isConnected && h.placed(target);
            const seen = rect(Math.max(r.left, rootBounds.left), Math.max(r.top, rootBounds.top), Math.min(r.right, rootBounds.right), Math.min(r.bottom, rootBounds.bottom));
            const isIntersecting = shown && r.left <= rootBounds.right && r.right >= rootBounds.left && r.top <= rootBounds.bottom && r.bottom >= rootBounds.top;
            const all = r.width * r.height, ratio = !isIntersecting ? 0 : all > 0 ? Math.min(1, seen.width * seen.height / all) : 1;
            const step = isIntersecting ? 1 + this.thresholds.filter((t) => ratio >= t).length : 0;
            if (step === before) continue;
            this.#seen.set(target, step);
            this.#records.push(Object.assign(Object.create(IntersectionObserverEntry.prototype), { target, time: performance.now(), rootBounds, boundingClientRect: r,
                intersectionRect: isIntersecting ? seen : rect(0, 0, 0, 0), intersectionRatio: ratio, isIntersecting }));
        }
        const all = this.takeRecords();
        if (all.length) this.#f.call(this, all, this);
    }
}
class IntersectionObserverEntry {}
hide(IntersectionObserverEntry.prototype, "isIntersecting", false);
hide(IntersectionObserverEntry.prototype, "intersectionRatio", 0);
class ResizeObserver {
    #f;
    #seen = new Map();
    constructor(f) {
        if (typeof f !== "function") throw new TypeError("parameter 1 is not of type 'Function'");
        this.#f = f;
    }
    observe(e) {
        if (!(e instanceof Element)) throw new TypeError("parameter 1 is not of type 'Element'");
        this.#seen.set(e, "");
        look(this, true);
    }
    unobserve(e) { this.#seen.delete(e); if (!this.#seen.size) look(this, false); }
    disconnect() { this.#seen.clear(); look(this, false); }
    [LOOK]() {
        const all = [];
        for (const [target, before] of this.#seen) {
            const { width, height } = target.getBoundingClientRect(), now = width + " " + height;
            if (now === before) continue;
            this.#seen.set(target, now);
            const s = getComputedStyle(target), px = (...k) => k.reduce((n, x) => n + (parseFloat(s[x]) || 0), 0);
            const w = Math.max(0, width - px("paddingLeft", "paddingRight", "borderLeftWidth", "borderRightWidth"));
            const t = Math.max(0, height - px("paddingTop", "paddingBottom", "borderTopWidth", "borderBottomWidth"));
            const size = (inlineSize, blockSize) => [{ inlineSize, blockSize }];
            all.push(Object.assign(Object.create(ResizeObserverEntry.prototype), { target, contentRect: new DOMRectReadOnly(px("paddingLeft"), px("paddingTop"), w, t),
                contentBoxSize: size(w, t), borderBoxSize: size(width, height), devicePixelContentBoxSize: size(w, t) }));
        }
        if (all.length) this.#f.call(this, all, this);
    }
}
class ResizeObserverEntry {}
for (const C of [IntersectionObserver, IntersectionObserverEntry, ResizeObserver, ResizeObserverEntry]) {
    tag(C.prototype, C.name);
    hide(g, C.name, C);
}

// ---- walks ----

const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256, SHOW_DOCUMENT_FRAGMENT: 1024 };
hide(g, "NodeFilter", NodeFilter);
class Walk {
    constructor(root, what = 0xffffffff, filter = null) {
        if (!(root instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'");
        [this.root, this.whatToShow, this.filter] = [root, what >>> 0, filter];
    }
}
const test = (w, n) => {
    if (!(w.whatToShow >>> n.nodeType - 1 & 1)) return 3;
    if (!w.filter) return 1;
    return Number(typeof w.filter === "function" ? w.filter(n) : w.filter.acceptNode(n));
};
class TreeWalker extends Walk {
    constructor(...a) {
        super(...a);
        this.currentNode = this.root;
    }
    #go(n) {
        if (n) this.currentNode = n;
        return n;
    }
    parentNode() {
        for (let n = this.currentNode; n && n !== this.root;) {
            n = n.parentNode;
            if (n && test(this, n) === 1) return this.#go(n);
        }
        return null;
    }
    #child(first, next) {
        let n = this.currentNode[first];
        while (n) {
            const r = test(this, n);
            if (r === 1) return this.#go(n);
            if (r === 3 && n[first]) {
                n = n[first];
                continue;
            }
            while (n && !n[next]) {
                n = n.parentNode;
                if (!n || n === this.root || n === this.currentNode) return null;
            }
            n = n?.[next];
        }
        return null;
    }
    firstChild() { return this.#child("firstChild", "nextSibling"); }
    lastChild() { return this.#child("lastChild", "previousSibling"); }
    #sibling(first, next) {
        let n = this.currentNode;
        while (n && n !== this.root) {
            let s = n[next];
            while (s) {
                n = s;
                const r = test(this, n);
                if (r === 1) return this.#go(n);
                s = r === 2 ? n[next] : n[first] ?? n[next];
            }
            n = n.parentNode;
            if (!n || n === this.root || test(this, n) === 1) return null;
        }
        return null;
    }
    nextSibling() { return this.#sibling("firstChild", "nextSibling"); }
    previousSibling() { return this.#sibling("lastChild", "previousSibling"); }
    nextNode() {
        let n = this.currentNode, r = 1;
        for (;;) {
            while (r !== 2 && n.firstChild) {
                n = n.firstChild;
                r = test(this, n);
                if (r === 1) return this.#go(n);
            }
            while (n && n !== this.root && !n.nextSibling) n = n.parentNode;
            if (!n || n === this.root) return null;
            n = n.nextSibling;
            r = test(this, n);
            if (r === 1) return this.#go(n);
        }
    }
    previousNode() {
        let n = this.currentNode;
        while (n && n !== this.root) {
            let s = n.previousSibling;
            while (s) {
                n = s;
                let r = test(this, n);
                while (r !== 2 && n.lastChild) {
                    n = n.lastChild;
                    r = test(this, n);
                }
                if (r === 1) return this.#go(n);
                s = n.previousSibling;
            }
            if (n === this.root || !n.parentNode) return null;
            n = n.parentNode;
            if (test(this, n) === 1) return this.#go(n);
        }
        return null;
    }
}
const after = (n, root) => {
    if (n.firstChild) return n.firstChild;
    while (n && n !== root && !n.nextSibling) n = n.parentNode;
    return !n || n === root ? null : n.nextSibling;
};
const before = (n, root) => {
    if (n === root) return null;
    let p = n.previousSibling;
    if (!p) return n.parentNode;
    while (p.lastChild) p = p.lastChild;
    return p;
};
class NodeIterator extends Walk {
    constructor(...a) {
        super(...a);
        this.referenceNode = this.root;
        this.pointerBeforeReferenceNode = true;
    }
    #move(step, first) {
        let n = this.referenceNode;
        if (this.pointerBeforeReferenceNode !== first) n = step(n, this.root);
        for (; n; n = step(n, this.root)) {
            if (test(this, n) !== 1) continue;
            this.referenceNode = n;
            this.pointerBeforeReferenceNode = !first;
            return n;
        }
        return null;
    }
    nextNode() { return this.#move(after, true); }
    previousNode() { return this.#move(before, false); }
    detach() {}
}
for (const C of [TreeWalker, NodeIterator]) {
    tag(C.prototype, C.name);
    hide(g, C.name, C);
}
add(Document.prototype, {
    createTreeWalker(root, what, filter) { return new TreeWalker(root, what, filter); },
    createNodeIterator(root, what, filter) { return new NodeIterator(root, what, filter); },
    createRange() { return new Range(); },
    getSelection() { return selection; },
});

// ---- ranges ----

const isText = (n) => n.nodeType === 3 || n.nodeType === 8;
const size = (n) => isText(n) ? n.data.length : n.childNodes.length;
const indexOf = (n) => n.parentNode.childNodes.indexOf(n);
// Which of two places comes first: -1, 0 or 1.
function order(a, i, b, j) {
    if (a === b) return Math.sign(i - j);
    if (a.contains(b)) {
        while (b.parentNode !== a) b = b.parentNode;
        return indexOf(b) < i ? 1 : -1;
    }
    if (b.contains(a)) return -order(b, j, a, i);
    return a.compareDocumentPosition(b) & 4 ? -1 : 1;
}
// Ranges do not follow changes of the tree that they did not make themselves.
class Range {
    #a = document;
    #i = 0;
    #b = document;
    #j = 0;
    get startContainer() { return this.#a; }
    get startOffset() { return this.#i; }
    get endContainer() { return this.#b; }
    get endOffset() { return this.#j; }
    get collapsed() { return this.#a === this.#b && this.#i === this.#j; }
    get commonAncestorContainer() {
        let n = this.#a;
        while (!n.contains(this.#b)) n = n.parentNode;
        return n;
    }
    static #check(n, i) {
        if (!(n instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'");
        if (i < 0 || i > size(n)) throw new DOMException("there is no such offset", "IndexSizeError");
    }
    setStart(n, i) {
        Range.#check(n, i);
        [this.#a, this.#i] = [n, i];
        if (n.getRootNode() !== this.#b.getRootNode() || order(n, i, this.#b, this.#j) > 0) [this.#b, this.#j] = [n, i];
    }
    setEnd(n, i) {
        Range.#check(n, i);
        [this.#b, this.#j] = [n, i];
        if (n.getRootNode() !== this.#a.getRootNode() || order(this.#a, this.#i, n, i) > 0) [this.#a, this.#i] = [n, i];
    }
    setStartBefore(n) { this.setStart(n.parentNode, indexOf(n)); }
    setStartAfter(n) { this.setStart(n.parentNode, indexOf(n) + 1); }
    setEndBefore(n) { this.setEnd(n.parentNode, indexOf(n)); }
    setEndAfter(n) { this.setEnd(n.parentNode, indexOf(n) + 1); }
    selectNode(n) { this.setStartBefore(n); this.setEndAfter(n); }
    selectNodeContents(n) { this.setStart(n, 0); this.setEnd(n, size(n)); }
    collapse(start = false) {
        if (start) [this.#b, this.#j] = [this.#a, this.#i];
        else [this.#a, this.#i] = [this.#b, this.#j];
    }
    cloneRange() {
        const r = new Range();
        r.setStart(this.#a, this.#i);
        r.setEnd(this.#b, this.#j);
        return r;
    }
    detach() {}
    compareBoundaryPoints(how, r) {
        const [n, i] = how === 0 || how === 3 ? [this.#a, this.#i] : [this.#b, this.#j];
        const [m, j] = how === 0 || how === 1 ? [r.startContainer, r.startOffset] : [r.endContainer, r.endOffset];
        return order(n, i, m, j);
    }
    comparePoint(n, i) { return order(n, i, this.#a, this.#i) < 0 ? -1 : order(n, i, this.#b, this.#j) > 0 ? 1 : 0; }
    isPointInRange(n, i) { return n.getRootNode() === this.#a.getRootNode() && this.comparePoint(n, i) === 0; }
    intersectsNode(n) {
        const p = n.parentNode;
        if (!p) return true;
        const i = indexOf(n);
        return order(p, i, this.#b, this.#j) < 0 && order(p, i + 1, this.#a, this.#i) > 0;
    }
    // The part of `n` in the range: a copy, or the nodes themselves if they are taken out.
    #part(n, out, into) {
        const from = n === this.#a || n.contains(this.#a) && !isText(n), to = n === this.#b || n.contains(this.#b) && !isText(n);
        if (isText(n)) {
            const i = from ? this.#i : 0, j = to ? this.#j : n.data.length;
            if (into) {
                const c = n.cloneNode();
                c.data = n.data.slice(i, j);
                into.appendChild(c);
            }
            if (out) n.data = n.data.slice(0, i) + n.data.slice(j);
            return;
        }
        for (const c of [...n.childNodes]) {
            const i = indexOf(c);
            if (order(n, i + 1, this.#a, this.#i) <= 0 && !c.contains(this.#a) || order(n, i, this.#b, this.#j) >= 0) continue;
            const whole = !(c.contains(this.#a) && (c !== this.#a || this.#i > 0)) && !(c.contains(this.#b) && (c !== this.#b || this.#j < size(c)));
            if (whole) {
                if (into) into.appendChild(out ? c : c.cloneNode(true));
                else if (out) c.remove();
                continue;
            }
            const copy = into && !isText(c) ? into.appendChild(c.cloneNode()) : into;
            this.#part(c, out, copy);
        }
    }
    #take(out, into) {
        if (this.collapsed) return into;
        const top = this.commonAncestorContainer;
        // Where the range is once its nodes are gone.
        let [n, i] = [this.#a, this.#i];
        if (n !== top) {
            while (n.parentNode !== top) n = n.parentNode;
            [n, i] = [top, indexOf(n) + 1];
        }
        this.#part(top, out, into);
        if (out) [this.#a, this.#i, this.#b, this.#j] = [n, i, n, i];
        return into;
    }
    cloneContents() { return this.#take(false, document.createDocumentFragment()); }
    extractContents() { return this.#take(true, document.createDocumentFragment()); }
    deleteContents() { this.#take(true, null); }
    insertNode(n) {
        let [p, i] = [this.#a, this.#i];
        const last = n.nodeType === 11 ? n.lastChild : n;
        if (isText(p)) {
            const rest = p.splitText(i);
            [p, i] = [rest.parentNode, indexOf(rest)];
        }
        p.insertBefore(n, p.childNodes[i] ?? null);
        if (this.collapsed && last) this.setEndAfter(last);
    }
    surroundContents(n) {
        const all = this.extractContents();
        n.replaceChildren();
        this.insertNode(n);
        n.appendChild(all);
        this.selectNode(n);
    }
    createContextualFragment(s) {
        const t = document.createElement("template"), f = document.createDocumentFragment();
        t.innerHTML = str(s);
        f.append(...t.content.childNodes);
        return f;
    }
    toString() {
        if (this.#a === this.#b && isText(this.#a)) return this.#a.data.slice(this.#i, this.#j);
        const w = new TreeWalker(this.commonAncestorContainer, NodeFilter.SHOW_TEXT), out = [];
        while (w.nextNode()) {
            const n = w.currentNode;
            if (!this.intersectsNode(n) && n !== this.#a && n !== this.#b) continue;
            out.push(n.data.slice(n === this.#a ? this.#i : 0, n === this.#b ? this.#j : undefined));
        }
        return out.join("");
    }
    getBoundingClientRect() {
        const n = this.commonAncestorContainer;
        return (n.getBoundingClientRect ? n : n.parentElement)?.getBoundingClientRect() ?? new DOMRect();
    }
    getClientRects() { return [this.getBoundingClientRect()]; }
}
["START_TO_START", "START_TO_END", "END_TO_END", "END_TO_START"].forEach((k, i) => { Range[k] = Range.prototype[k] = i; });
tag(Range.prototype, "Range");
hide(g, "Range", Range);
add(Text.prototype, {
    splitText(i) {
        if (i < 0 || i > this.data.length) throw new DOMException("there is no such offset", "IndexSizeError");
        const rest = document.createTextNode(this.data.slice(i));
        this.parentNode?.insertBefore(rest, this.nextSibling);
        this.data = this.data.slice(0, i);
        return rest;
    },
    get wholeText() { return this.data; },
});

// What the user selected is not known here: only what scripts choose.
class Selection {
    #r = null;
    get rangeCount() { return this.#r ? 1 : 0; }
    get isCollapsed() { return this.#r?.collapsed ?? true; }
    get type() { return this.#r ? this.#r.collapsed ? "Caret" : "Range" : "None"; }
    get anchorNode() { return this.#r?.startContainer ?? null; }
    get anchorOffset() { return this.#r?.startOffset ?? 0; }
    get focusNode() { return this.#r?.endContainer ?? null; }
    get focusOffset() { return this.#r?.endOffset ?? 0; }
    getRangeAt(i) {
        if (i !== 0 || !this.#r) throw new DOMException("there is no such range", "IndexSizeError");
        return this.#r;
    }
    addRange(r) { this.#r ??= r; }
    removeRange(r) { if (this.#r === r) this.#r = null; }
    removeAllRanges() { this.#r = null; }
    empty() { this.#r = null; }
    collapse(n, i = 0) {
        this.#r = null;
        if (!n) return;
        this.#r = new Range();
        this.#r.setStart(n, i);
        this.#r.collapse(true);
    }
    selectAllChildren(n) {
        this.#r = new Range();
        this.#r.selectNodeContents(n);
    }
    toString() { return this.#r?.toString() ?? ""; }
}
tag(Selection.prototype, "Selection");
hide(g, "Selection", Selection);
const selection = new Selection();
hide(g, "getSelection", function getSelection() { return selection; });

// ---- other documents ----

// They are never shown, and their scripts do not run.
class ParsedDocument extends DocumentFragment {}
const part = (sel) => function () { return this.querySelector(sel); };
add(ParsedDocument.prototype, {
    get nodeType() { return 9; },
    get nodeName() { return "#document"; },
    get documentElement() { return this.firstElementChild; },
    get doctype() { return this.childNodes.find((n) => n.nodeType === 10) ?? null; },
    get title() { return (this.querySelector("title")?.textContent ?? "").trim().replace(/\s+/g, " "); },
    set title(v) { const t = this.querySelector("title") ?? this.head?.appendChild(document.createElement("title")); if (t) t.textContent = v; },
    get defaultView() { return null; },
    get ownerDocument() { return null; },
    get URL() { return document.URL; },
    get readyState() { return "complete"; },
});
for (const k of ["head", "body"]) Object.defineProperty(ParsedDocument.prototype, k, { get: part(k), configurable: true });
for (const k of ["createElement", "createElementNS", "createTextNode", "createComment", "createDocumentFragment", "importNode", "adoptNode", "createTreeWalker", "createNodeIterator",
    "createRange", "createEvent", "getElementsByName"]) hide(ParsedDocument.prototype, k, Document.prototype[k]);
Object.defineProperty(g.Document, Symbol.hasInstance, { value: (d) => d === document || d instanceof ParsedDocument });
const parse = (s) => Object.setPrototypeOf(h.parse(str(s)), ParsedDocument.prototype);
class DOMParser {
    parseFromString(s, type) {
        if (!["text/html", "text/xml", "application/xml", "application/xhtml+xml", "image/svg+xml"].includes(type)) throw new TypeError(`'${type}' is not a type of document`);
        return parse(s);
    }
}
tag(DOMParser.prototype, "DOMParser");
hide(g, "DOMParser", DOMParser);
class XMLSerializer {
    serializeToString(n) { return n.outerHTML ?? (n.documentElement?.outerHTML || n.textContent); }
}
tag(XMLSerializer.prototype, "XMLSerializer");
hide(g, "XMLSerializer", XMLSerializer);
hide(document, "implementation", {
    createHTMLDocument(title = "") {
        const d = parse("<!DOCTYPE html><title></title>");
        d.title = title;
        return d;
    },
    hasFeature: () => true,
});

return { changed, looked, plant: () => plant(document) };
})
