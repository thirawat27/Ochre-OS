// What scripts ask servers for: `fetch`, `XMLHttpRequest` and what belongs to
// them. `h.request` hands a request to `script.rs`; the answer comes to `answer`.
(function (h) {
"use strict";
const g = globalThis;
const str = String;
const { hide, tag } = h;
const token = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
const abortError = () => new DOMException("The operation was aborted.", "AbortError");

// ---- signals ----

class AbortSignal extends EventTarget {
    #reason;
    #on = false;
    constructor(key) {
        super();
        if (key !== secret) throw new TypeError("Illegal constructor");
        this.onabort = null;
    }
    get aborted() { return this.#on; }
    get reason() { return this.#reason; }
    throwIfAborted() { if (this.#on) throw this.#reason; }
    static stop(s, reason) {
        if (s.#on) return;
        s.#on = true;
        s.#reason = reason === undefined ? abortError() : reason;
        s.dispatchEvent(new Event("abort"));
    }
    static abort(reason) {
        const s = new AbortSignal(secret);
        stop(s, reason);
        return s;
    }
    static timeout(ms) {
        const s = new AbortSignal(secret);
        setTimeout(() => stop(s, new DOMException("The operation timed out.", "TimeoutError")), ms);
        return s;
    }
    static any(list) {
        const s = new AbortSignal(secret);
        for (const x of list) {
            if (x.aborted) stop(s, x.reason);
            else x.addEventListener("abort", () => stop(s, x.reason), { once: true });
        }
        return s;
    }
}
const secret = {};
const { stop } = AbortSignal;
delete AbortSignal.stop;
tag(AbortSignal.prototype, "AbortSignal");
hide(g, "AbortSignal", AbortSignal);
class AbortController {
    #signal = new AbortSignal(secret);
    get signal() { return this.#signal; }
    abort(reason) { stop(this.#signal, reason); }
}
tag(AbortController.prototype, "AbortController");
hide(g, "AbortController", AbortController);

// ---- bytes ----

const EMPTY = new Uint8Array(0);
function join(parts) {
    if (parts.length === 1) return parts[0];
    const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
        all.set(p, at);
        at += p.length;
    }
    return all;
}
const isBytes = (v) => v instanceof ArrayBuffer || ArrayBuffer.isView(v);
const view = (v) => v instanceof ArrayBuffer ? new Uint8Array(v) : new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
class Blob {
    #b = EMPTY;
    #type = "";
    constructor(parts = [], o = {}) {
        if (parts === null || typeof parts !== "object" || typeof parts[Symbol.iterator] !== "function") throw new TypeError("the parts of a Blob must be a list");
        this.#b = join(Array.from(parts, (p) => p instanceof Blob ? p.#b : isBytes(p) ? view(p).slice() : h.utf8(str(p))));
        this.#type = /[^ -~]/.test(o.type ?? "") ? "" : str(o.type ?? "").toLowerCase();
    }
    static bytes(b) { return b.#b; }
    get size() { return this.#b.length; }
    get type() { return this.#type; }
    slice(from = 0, to = this.size, type = "") { return new Blob([this.#b.slice(from, to)], { type }); }
    async text() { return h.fromUtf8(this.#b, false).replace(/^\ufeff/, ""); }
    async arrayBuffer() { return this.#b.slice().buffer; }
    async bytes() { return this.#b.slice(); }
    stream() { return new Body(this.#b).stream; }
}
const bytesOf = Blob.bytes;
delete Blob.bytes;
tag(Blob.prototype, "Blob");
hide(g, "Blob", Blob);
class File extends Blob {
    constructor(parts, name, o = {}) {
        super(parts, o);
        this.name = str(name);
        this.lastModified = o.lastModified ?? Date.now();
    }
}
tag(File.prototype, "File");
hide(g, "File", File);

const kept = new Map();
hide(URL, "createObjectURL", (b) => {
    if (!(b instanceof Blob)) throw new TypeError("a Blob is needed");
    const u = `blob:${location.origin}/${Math.random().toString(16).slice(2)}-${kept.size}`;
    kept.set(u, b);
    return u;
});
hide(URL, "revokeObjectURL", (u) => { kept.delete(str(u)); });

class FileReader extends EventTarget {
    constructor() {
        super();
        this.readyState = 0;
        this.result = this.error = null;
        this.onload = this.onloadend = this.onerror = null;
    }
    #read(b, f) {
        if (!(b instanceof Blob)) throw new TypeError("a Blob is needed");
        this.readyState = 1;
        setTimeout(() => {
            if (this.readyState !== 1) return;
            this.readyState = 2;
            this.result = f(bytesOf(b));
            this.dispatchEvent(new ProgressEvent("load"));
            this.dispatchEvent(new ProgressEvent("loadend"));
        }, 0);
    }
    readAsText(b) { this.#read(b, (x) => h.fromUtf8(x, false).replace(/^\ufeff/, "")); }
    readAsArrayBuffer(b) { this.#read(b, (x) => x.slice().buffer); }
    readAsDataURL(b) { this.#read(b, (x) => `data:${b.type || "application/octet-stream"};base64,` + btoa(latin1(x))); }
    abort() { this.readyState = 2; }
}
tag(FileReader.prototype, "FileReader");
hide(g, "FileReader", FileReader);
function latin1(b) {
    const out = [];
    for (let i = 0; i < b.length; i += 4096) out.push(String.fromCharCode(...b.subarray(i, i + 4096)));
    return out.join("");
}

// ---- forms ----

class FormData {
    #list = [];
    constructor(form, submitter = null) {
        if (form === undefined) return;
        if (!(form instanceof HTMLFormElement)) throw new TypeError("parameter 1 is not of type 'HTMLFormElement'");
        for (const e of form.elements) {
            const name = e.getAttribute("name");
            if (!name || e.disabled || e.tagName === "BUTTON" && e !== submitter) continue;
            if (e.tagName === "INPUT" && (/^(submit|image|reset|button)$/.test(e.type) && e !== submitter || /^(checkbox|radio)$/.test(e.type) && !e.checked)) continue;
            if (e.type === "file") this.append(name, new File([], ""));
            else if (e.tagName !== "FIELDSET" && e.tagName !== "OUTPUT") this.append(name, e.value);
        }
    }
    static #value(v, name) {
        if (!(v instanceof Blob)) return str(v);
        return v instanceof File && name === undefined ? v : new File([v], name ?? "blob", { type: v.type });
    }
    append(k, v, name) { this.#list.push([str(k), FormData.#value(v, name)]); }
    set(k, v, name) {
        k = str(k);
        const i = this.#list.findIndex((p) => p[0] === k);
        if (i < 0) return this.append(k, v, name);
        this.#list = this.#list.filter((p, j) => j <= i || p[0] !== k);
        this.#list[i] = [k, FormData.#value(v, name)];
    }
    delete(k) { this.#list = this.#list.filter((p) => p[0] !== str(k)); }
    get(k) { return this.#list.find((p) => p[0] === str(k))?.[1] ?? null; }
    getAll(k) { return this.#list.filter((p) => p[0] === str(k)).map((p) => p[1]); }
    has(k) { return this.#list.some((p) => p[0] === str(k)); }
    forEach(f, t) { for (const [k, v] of this.#list) f.call(t, v, k, this); }
    keys() { return this.#list.map((p) => p[0]).values(); }
    values() { return this.#list.map((p) => p[1]).values(); }
    entries() { return this.#list.map((p) => [...p]).values(); }
    [Symbol.iterator]() { return this.entries(); }
}
tag(FormData.prototype, "FormData");
hide(g, "FormData", FormData);

function multipart(form) {
    const mark = "----OchreFormBoundary" + Math.random().toString(36).slice(2) + Math.random().toString(36).slice(2);
    const plain = (s) => s.replace(/\r\n|\r|\n/g, "%0D%0A").replaceAll('"', "%22");
    const parts = [];
    for (const [k, v] of form) {
        const head = `--${mark}\r\nContent-Disposition: form-data; name="${plain(k)}"`;
        if (v instanceof File) parts.push(`${head}; filename="${plain(v.name)}"\r\nContent-Type: ${v.type || "application/octet-stream"}\r\n\r\n`, v, "\r\n");
        else parts.push(`${head}\r\n\r\n${v.replace(/\r\n|\r|\n/g, "\r\n")}\r\n`);
    }
    parts.push(`--${mark}--\r\n`);
    return [bytesOf(new Blob(parts)), "multipart/form-data; boundary=" + mark];
}
// The bytes of something sent, and what kind of thing it is.
function pack(v) {
    if (v == null) return [null, null];
    if (typeof v === "object") {
        if (v instanceof Blob) return [bytesOf(v), v.type || null];
        if (isBytes(v)) return [view(v).slice(), null];
        if (v instanceof FormData) return multipart(v);
        if (v instanceof URLSearchParams) return [h.utf8(v.toString()), "application/x-www-form-urlencoded;charset=UTF-8"];
        if (v instanceof ReadableStream) throw new TypeError("streams cannot be sent");
    }
    return [h.utf8(str(v)), "text/plain;charset=UTF-8"];
}

// ---- headers ----

class Headers {
    #map = new Map();
    #fixed = false;
    constructor(init) {
        if (init == null) return;
        if (typeof init !== "object") throw new TypeError("the headers must be an object");
        for (const p of typeof init[Symbol.iterator] === "function" ? init : Object.entries(init)) {
            const [k, v, ...rest] = p;
            if (v === undefined || rest.length) throw new TypeError("each header must have a name and a value");
            this.append(k, v);
        }
    }
    static fix(x) { x.#fixed = true; return x; }
    static #name(k) {
        k = str(k).toLowerCase();
        if (!token.test(k)) throw new TypeError(`'${k}' is not a valid header name`);
        return k;
    }
    static #value(v) {
        v = str(v).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, "");
        if (/[\0\r\n]|[^\0-\xff]/.test(v)) throw new TypeError("not a valid header value");
        return v;
    }
    #check() { if (this.#fixed) throw new TypeError("these headers cannot be changed"); }
    append(k, v) {
        [k, v] = [Headers.#name(k), Headers.#value(v)];
        this.#check();
        this.#map.set(k, this.#map.has(k) ? this.#map.get(k) + ", " + v : v);
    }
    set(k, v) {
        [k, v] = [Headers.#name(k), Headers.#value(v)];
        this.#check();
        this.#map.set(k, v);
    }
    delete(k) { k = Headers.#name(k); this.#check(); this.#map.delete(k); }
    get(k) { return this.#map.get(Headers.#name(k)) ?? null; }
    has(k) { return this.#map.has(Headers.#name(k)); }
    getSetCookie() { return []; }
    #all() { return [...this.#map].sort((a, b) => a[0] < b[0] ? -1 : 1); }
    forEach(f, t) { for (const [k, v] of this.#all()) f.call(t, v, k, this); }
    keys() { return this.#all().map((p) => p[0]).values(); }
    values() { return this.#all().map((p) => p[1]).values(); }
    entries() { return this.#all().values(); }
    [Symbol.iterator]() { return this.entries(); }
}
const fix = Headers.fix;
delete Headers.fix;
tag(Headers.prototype, "Headers");
hide(g, "Headers", Headers);

// ---- bodies ----

// What a request or an answer brings, which can be read once: bytes, or a stream of them.
class Body {
    #taken = false;
    constructor(from) {
        const flows = from instanceof ReadableStream;
        this.bytes = flows ? null : from;
        this.flow = flows ? from : null;
    }
    get none() { return this.bytes === null && this.flow === null; }
    get used() { return this.#taken || (this.flow !== null && h.streamUsed(this.flow)); }
    get free() { return !this.used && !this.flow?.locked; }
    get stream() {
        // All of it comes in one piece.
        this.flow ??= new ReadableStream({
            pull: (c) => {
                if (!this.#taken && this.bytes.length) c.enqueue(this.bytes);
                c.close();
            },
        }, { highWaterMark: 0 });
        return this.flow;
    }
    take() {
        if (!this.free) throw new TypeError("the body was read already");
        this.#taken = !this.none;
        return this.bytes ?? EMPTY;
    }
    async all() {
        const { bytes, flow } = this;
        const b = this.take();
        if (bytes !== null || flow === null) return b;
        const parts = [];
        for await (const p of flow) {
            if (!(p instanceof Uint8Array)) throw new TypeError("a body is made of pieces of type Uint8Array");
            parts.push(p);
        }
        return parts.length ? join(parts) : EMPTY;
    }
    // One more with the same in it.
    twin() {
        if (!this.free) throw new TypeError("the body was read already");
        if (this.bytes !== null || this.flow === null) return new Body(this.bytes);
        const [a, b] = this.flow.tee();
        this.flow = a;
        return new Body(b);
    }
}
const bodies = new WeakMap();
const readers = {
    get bodyUsed() { return bodies.get(this).used; },
    get body() {
        const b = bodies.get(this);
        return b.none ? null : b.stream;
    },
    async arrayBuffer() { return (await bodies.get(this).all()).slice().buffer; },
    async bytes() { return (await bodies.get(this).all()).slice(); },
    async text() { return h.fromUtf8(await bodies.get(this).all(), false).replace(/^\ufeff/, ""); },
    async json() { return JSON.parse(await this.text()); },
    async blob() { return new Blob([await bodies.get(this).all()], { type: this.headers.get("content-type") ?? "" }); },
    async formData() {
        const type = this.headers.get("content-type") ?? "", text = await this.text(), f = new FormData();
        if (/^application\/x-www-form-urlencoded/i.test(type)) {
            for (const [k, v] of new URLSearchParams(text)) f.append(k, v);
            return f;
        }
        const mark = /boundary="?([^";]+)/i.exec(type)?.[1];
        if (!mark) throw new TypeError("the body is not a form");
        for (const p of text.split("--" + mark).slice(1, -1)) {
            const i = p.indexOf("\r\n\r\n"), head = p.slice(0, i), v = p.slice(i + 4, -2);
            const name = /[;\s]name="([^"]*)"/i.exec(head)?.[1], file = /filename="([^"]*)"/i.exec(head)?.[1];
            if (name !== undefined) f.append(name, file === undefined ? v : new File([v], file));
        }
        return f;
    },
};

const oneOf = (v, list, what) => {
    if (!list.includes(v = str(v))) throw new TypeError(`'${v}' is not a valid ${what}`);
    return v;
};
class Request {
    constructor(input, init) {
        const old = input instanceof Request ? input : null, o = init ?? {};
        if (old) {
            this.url = old.url;
        } else {
            const u = h.url(str(input), h.base());
            if (!u) throw new TypeError(`Failed to parse URL from ${input}`);
            if (u[2] || u[3]) throw new TypeError("the address must not contain a password");
            this.url = u[0];
        }
        const m = str(o.method ?? old?.method ?? "GET");
        if (!token.test(m) || /^(connect|trace|track)$/i.test(m)) throw new TypeError(`'${m}' is not a valid HTTP method`);
        this.method = /^(delete|get|head|options|post|put)$/i.test(m) ? m.toUpperCase() : m;
        this.mode = o.mode === "navigate" ? oneOf("navigate", [], "mode") : oneOf(o.mode ?? old?.mode ?? "cors", ["cors", "same-origin", "no-cors", "navigate"], "mode");
        this.credentials = oneOf(o.credentials ?? old?.credentials ?? "same-origin", ["omit", "same-origin", "include"], "credentials mode");
        this.cache = oneOf(o.cache ?? old?.cache ?? "default", ["default", "no-store", "reload", "no-cache", "force-cache", "only-if-cached"], "cache mode");
        this.redirect = oneOf(o.redirect ?? old?.redirect ?? "follow", ["follow", "error", "manual"], "redirect mode");
        this.referrer = "about:client";
        this.referrerPolicy = str(o.referrerPolicy ?? "");
        this.integrity = str(o.integrity ?? old?.integrity ?? "");
        this.keepalive = !!o.keepalive;
        this.destination = "";
        this.signal = o.signal ?? old?.signal ?? new AbortController().signal;
        if (!(this.signal instanceof AbortSignal)) throw new TypeError("the signal is not an AbortSignal");
        this.headers = new Headers(o.headers ?? old?.headers);
        if (o.body != null && /^(GET|HEAD)$/.test(this.method)) throw new TypeError("a request with GET or HEAD cannot have a body");
        let bytes = null;
        if (o.body != null) {
            const [b, type] = pack(o.body);
            bytes = b;
            if (type && !this.headers.has("content-type")) this.headers.set("content-type", type);
        } else if (old && bodies.get(old).bytes) {
            bytes = bodies.get(old).take();
        }
        bodies.set(this, new Body(bytes));
    }
    clone() {
        const b = bodies.get(this).twin();
        const c = new Request(this.url, { ...this });
        bodies.set(c, b);
        return c;
    }
}
h.add(Request.prototype, readers);
tag(Request.prototype, "Request");
hide(g, "Request", Request);

class Response {
    constructor(body = null, init) {
        const o = init ?? {}, status = o.status ?? 200;
        if (!(status >= 200 && status <= 599)) throw new RangeError("the status must be from 200 to 599");
        const flows = body instanceof ReadableStream;
        if (flows && (body.locked || h.streamUsed(body))) throw new TypeError("the stream was read already");
        const [bytes, type] = flows ? [body, null] : pack(body);
        if (bytes && [204, 205, 304].includes(status)) throw new TypeError("an answer with this status cannot have a body");
        const headers = new Headers(o.headers);
        if (type && !headers.has("content-type")) headers.set("content-type", type);
        fill(this, { type: "default", url: "", redirected: false, status: Math.trunc(status), statusText: str(o.statusText ?? ""), headers }, bytes);
    }
    static fill(r, of, bytes) {
        for (const [k, v] of Object.entries(of)) Object.defineProperty(r, k, { value: v, enumerable: true });
        bodies.set(r, bytes instanceof Body ? bytes : new Body(bytes));
        return r;
    }
    get ok() { return this.status >= 200 && this.status < 300; }
    clone() {
        const b = bodies.get(this).twin();
        const { type, url, redirected, status, statusText } = this;
        return fill(Object.create(Response.prototype), { type, url, redirected, status, statusText, headers: new Headers(this.headers) }, b);
    }
    static error() { return fill(Object.create(Response.prototype), { type: "error", url: "", redirected: false, status: 0, statusText: "", headers: fix(new Headers()) }, null); }
    static json(v, o = {}) {
        const headers = new Headers(o.headers);
        if (!headers.has("content-type")) headers.set("content-type", "application/json");
        return new Response(JSON.stringify(v), { ...o, headers });
    }
    static redirect(url, status = 302) {
        if (![301, 302, 303, 307, 308].includes(status)) throw new RangeError("not a status of a redirect");
        return new Response(null, { status, headers: { location: new URL(url, h.base()).href } });
    }
}
const fill = Response.fill;
delete Response.fill;
h.add(Response.prototype, readers);
tag(Response.prototype, "Response");
hide(g, "Response", Response);

// ---- messages within the page ----

class MessagePort extends EventTarget {
    #other = null;
    #open = true;
    static join(a, b) {
        a.#other = b;
        b.#other = a;
    }
    postMessage(data) {
        const to = this.#other;
        data = structuredClone(data);
        setTimeout(() => to.#open && to.dispatchEvent(new MessageEvent("message", { data })), 0);
    }
    start() {}
    close() { this.#open = this.#other.#open = false; }
}
const { join: entangle } = MessagePort;
delete MessagePort.join;
tag(MessagePort.prototype, "MessagePort");
hide(g, "MessagePort", MessagePort);
hide(g, "MessageChannel", class MessageChannel {
    constructor() {
        this.port1 = new MessagePort();
        this.port2 = new MessagePort();
        entangle(this.port1, this.port2);
    }
});

// ---- requests ----

// Who waits for which answer.
const waiting = new Map();
const LIMIT = 200;
function send(q, done) {
    if (waiting.size >= LIMIT) {
        setTimeout(() => done("too many requests at once"), 0);
        return 0;
    }
    if (q.url.startsWith("blob:")) {
        const b = kept.get(q.url);
        setTimeout(() => b ? done(null, "basic", q.url, false, 200, "OK", [["content-type", b.type], ["content-length", str(b.size)]], bytesOf(b)) : done("there is no such Blob"), 0);
        return 0;
    }
    const id = h.request(q.method, q.url, q.headers, q.body, q.mode, q.credentials, q.redirect, q.cache);
    waiting.set(id, done);
    return id;
}
function answer(id, ...how) {
    const done = waiting.get(id);
    waiting.delete(id);
    done?.(...how);
}
function drop(id) {
    if (waiting.delete(id)) h.abort(id);
}

hide(g, "fetch", function fetch(input, init) {
    return new Promise((resolve, reject) => {
        const r = new Request(input, init), { signal } = r;
        if (signal.aborted) throw signal.reason;
        const q = { method: r.method, url: r.url, headers: [...r.headers], body: bodies.get(r).bytes, mode: r.mode, credentials: r.credentials, redirect: r.redirect, cache: r.cache };
        const ends = () => {
            drop(id);
            reject(signal.reason);
        };
        const id = send(q, (error, type, url, redirected, status, statusText, headers, bytes) => {
            signal.removeEventListener("abort", ends);
            if (error !== null) {
                console.error(`fetch of ${r.url.split(/[?#]/)[0]} failed: ${error}`);
                return reject(new TypeError("Failed to fetch"));
            }
            const none = status === 0 || r.method === "HEAD" || [204, 205, 304].includes(status);
            resolve(fill(Object.create(Response.prototype), { type, url, redirected, status, statusText, headers: fix(new Headers(headers)) }, none ? null : bytes));
        });
        signal.addEventListener("abort", ends, { once: true });
    });
});
h.add(Object.getPrototypeOf(navigator) === Object.prototype ? navigator : Object.getPrototypeOf(navigator), {
    sendBeacon(url, data = null) {
        fetch(url, { method: "POST", body: data, mode: "no-cors", credentials: "include", keepalive: true }).catch(() => {});
        return true;
    },
});

const ProgressEvent = h.event("ProgressEvent", Event, { lengthComputable: false, loaded: 0, total: 0 });
class XMLHttpRequestEventTarget extends EventTarget {
    constructor() {
        super();
        for (const k of ["loadstart", "progress", "abort", "error", "load", "timeout", "loadend"]) this["on" + k] = null;
    }
}
hide(g, "XMLHttpRequestEventTarget", XMLHttpRequestEventTarget);
const STATES = ["UNSENT", "OPENED", "HEADERS_RECEIVED", "LOADING", "DONE"];
class XMLHttpRequest extends XMLHttpRequestEventTarget {
    #state = 0;
    #q = null;
    #id = 0;
    #sent = false;
    #got = null;
    #type = "";
    #mime = null;
    #body = undefined;
    #timer = 0;
    #upload = new XMLHttpRequestEventTarget();
    constructor() {
        super();
        this.onreadystatechange = null;
        this.timeout = 0;
        this.withCredentials = false;
    }
    get upload() { return this.#upload; }
    get readyState() { return this.#state; }
    get status() { return this.#got?.status ?? 0; }
    get statusText() { return this.#got?.reason ?? ""; }
    get responseURL() { return this.#got?.url ?? ""; }
    get responseType() { return this.#type; }
    set responseType(v) {
        if (this.#state >= 3) throw new DOMException("the answer is there already", "InvalidStateError");
        if (["", "text", "json", "arraybuffer", "blob", "document"].includes(v)) this.#type = v;
    }
    #to(state) {
        this.#state = state;
        this.dispatchEvent(new Event("readystatechange"));
    }
    #tell(kind, n = this.#got?.bytes.length ?? 0) { this.dispatchEvent(new ProgressEvent(kind, { loaded: n, total: n, lengthComputable: n > 0 })); }
    open(method, url, later = true) {
        if (!later) throw new DOMException("requests that stop the page are not supported", "InvalidAccessError");
        const r = new Request(url, { method });
        drop(this.#id);
        this.#q = { method: r.method, url: r.url, headers: new Headers() };
        this.#sent = false;
        this.#got = null;
        this.#body = undefined;
        this.#to(1);
    }
    setRequestHeader(k, v) {
        if (this.#state !== 1 || this.#sent) throw new DOMException("the request is not open", "InvalidStateError");
        this.#q.headers.append(k, v);
    }
    overrideMimeType(t) { this.#mime = str(t); }
    send(body = null) {
        if (this.#state !== 1 || this.#sent) throw new DOMException("the request is not open", "InvalidStateError");
        const q = this.#q, has = !/^(GET|HEAD)$/.test(q.method);
        const [bytes, type] = has ? pack(body instanceof g.Document ? body.documentElement.outerHTML : body) : [null, null];
        if (type && !q.headers.has("content-type")) q.headers.set("content-type", type);
        if (!q.headers.has("accept")) q.headers.set("accept", "*/*");
        this.#sent = true;
        this.#tell("loadstart", 0);
        if (!this.#sent) return;
        if (this.timeout > 0) this.#timer = setTimeout(() => this.#end("timeout"), this.timeout);
        this.#id = send({ ...q, headers: [...q.headers], body: bytes, mode: "cors", credentials: this.withCredentials ? "include" : "same-origin", redirect: "follow", cache: "default" },
            (error, _type, url, _redirected, status, reason, headers, bytes) => {
                if (error !== null) {
                    console.error(`request for ${q.url.split(/[?#]/)[0]} failed: ${error}`);
                    return this.#end("error");
                }
                this.#got = { url, status, reason, headers: new Headers(headers), bytes };
                this.#to(2);
                if (this.#state === 2) this.#to(3);
                if (this.#state !== 3) return;
                this.#tell("progress");
                this.#finish("load");
            });
    }
    #finish(kind) {
        clearTimeout(this.#timer);
        this.#sent = false;
        this.#to(4);
        this.#tell(kind);
        this.#tell("loadend");
    }
    #end(kind) {
        drop(this.#id);
        this.#got = null;
        this.#finish(kind);
    }
    abort() {
        if (this.#sent) this.#end("abort");
        if (this.#state === 4) this.#state = 0;
        this.#got = null;
    }
    getResponseHeader(k) { return this.#got?.headers.get(k) ?? null; }
    getAllResponseHeaders() { return [...this.#got?.headers ?? []].map(([k, v]) => `${k}: ${v}\r\n`).join(""); }
    #text() { return h.fromUtf8(this.#got.bytes, false).replace(/^\ufeff/, ""); }
    get responseText() {
        if (this.#type !== "" && this.#type !== "text") throw new DOMException("the answer is not text", "InvalidStateError");
        return this.#got && this.#state >= 3 ? this.#text() : "";
    }
    get responseXML() { return this.#type === "document" ? this.response : null; }
    get response() {
        if (this.#type === "" || this.#type === "text") return this.responseText;
        if (this.#state !== 4 || !this.#got) return null;
        if (this.#body === undefined) {
            const type = this.#mime ?? this.#got.headers.get("content-type") ?? "";
            this.#body = null;
            if (this.#type === "json") try { this.#body = JSON.parse(this.#text()); } catch { /* null, as in other browsers */ }
            else if (this.#type === "arraybuffer") this.#body = this.#got.bytes.slice().buffer;
            else if (this.#type === "blob") this.#body = new Blob([this.#got.bytes], { type });
            else this.#body = new DOMParser().parseFromString(this.#text(), "text/html");
        }
        return this.#body;
    }
}
STATES.forEach((k, i) => {
    for (const o of [XMLHttpRequest, XMLHttpRequest.prototype]) Object.defineProperty(o, k, { value: i, enumerable: true });
});
tag(XMLHttpRequest.prototype, "XMLHttpRequest");
hide(g, "XMLHttpRequest", XMLHttpRequest);

return { answer };
})
