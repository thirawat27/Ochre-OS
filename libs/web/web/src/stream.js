// Streams: `ReadableStream`, `WritableStream`, `TransformStream` and what turns text into bytes
// and back on the way. `net.js` makes the bodies of answers from them.
//
// Not there: readers that bring their own buffer (`mode: "byob"`).
(function (h) {
"use strict";
const g = globalThis;
const { hide, tag } = h;
const later = () => {
    const p = {};
    p.promise = new Promise((yes, no) => { p.resolve = yes; p.reject = no; });
    // Who does not look at it is not told of an error.
    p.promise.catch(() => {});
    return p;
};
const need = (o, name) => {
    const f = o?.[name];
    if (f !== undefined && typeof f !== "function") throw new TypeError(`'${name}' must be a function`);
    return f;
};
// How much a stream keeps before it asks for no more, and how a piece is counted.
function plan(o, usual) {
    const high = o?.highWaterMark === undefined ? usual : Number(o.highWaterMark);
    if (Number.isNaN(high) || high < 0) throw new RangeError("the highWaterMark must be a number from 0");
    const size = need(o, "size");
    return { high, size: size ? (v) => size.call(undefined, v) : () => 1 };
}
class Queue {
    constructor(p) {
        Object.assign(this, p);
        this.list = [];
        this.total = 0;
    }
    put(v) {
        const n = Number(this.size(v));
        if (!(n >= 0 && n < Infinity)) throw new RangeError("the size of a piece must be a number from 0");
        this.list.push([v, n]);
        this.total += n;
    }
    take() {
        const [v, n] = this.list.shift();
        this.total = this.list.length ? this.total - n : 0;
        return v;
    }
    clear() { this.list = []; this.total = 0; }
    get room() { return this.high - this.total; }
}

// ---- reading ----

// What a ReadableStream does, which scripts do not see.
class Source {
    constructor(from, p) {
        this.from = from ?? {};
        this.queue = new Queue(p);
        this.state = "readable";
        this.waiting = [];
        this.reader = null;
        this.started = this.closing = this.pulling = this.again = this.used = false;
        this.pull = need(from, "pull");
        this.stop = need(from, "cancel");
    }
    start(controller) {
        this.controller = controller;
        const start = need(this.from, "start");
        const first = start?.call(this.from, controller);
        Promise.resolve(first).then(() => { this.started = true; this.ask(); }, (e) => this.fail(e));
    }
    ask() {
        if (!this.started || this.closing || this.state !== "readable" || !this.pull) return;
        if (!this.waiting.length && this.queue.room <= 0) return;
        if (this.pulling) {
            this.again = true;
            return;
        }
        this.pulling = true;
        new Promise((yes) => yes(this.pull.call(this.from, this.controller))).then(() => {
            this.pulling = false;
            if (this.again) {
                this.again = false;
                this.ask();
            }
        }, (e) => this.fail(e));
    }
    put(v) {
        if (this.closing || this.state !== "readable") throw new TypeError("the stream is closed");
        if (this.waiting.length) this.waiting.shift().resolve({ value: v, done: false });
        else {
            try { this.queue.put(v); } catch (e) { this.fail(e); throw e; }
        }
        this.ask();
    }
    close() {
        if (this.closing || this.state !== "readable") throw new TypeError("the stream is closed");
        this.closing = true;
        if (!this.queue.list.length) this.end();
    }
    end() {
        this.state = "closed";
        for (const w of this.waiting.splice(0)) w.resolve({ value: undefined, done: true });
        this.reader?.closed.resolve();
    }
    fail(e) {
        if (this.state !== "readable") return;
        this.state = "errored";
        this.error = e;
        this.queue.clear();
        for (const w of this.waiting.splice(0)) w.reject(e);
        this.reader?.closed.reject(e);
    }
    read() {
        this.used = true;
        if (this.state === "errored") return Promise.reject(this.error);
        if (this.queue.list.length) {
            const value = this.queue.take();
            if (this.closing && !this.queue.list.length) this.end();
            else this.ask();
            return Promise.resolve({ value, done: false });
        }
        if (this.state === "closed") return Promise.resolve({ value: undefined, done: true });
        const w = later();
        this.waiting.push(w);
        this.ask();
        return w.promise;
    }
    async cancel(why) {
        this.used = true;
        if (this.state === "errored") throw this.error;
        if (this.state === "closed") return;
        this.queue.clear();
        this.end();
        await this.stop?.call(this.from, why);
    }
}
const key = {};
const own = (k) => { if (k !== key) throw new TypeError("Illegal constructor"); };
class ReadableStreamDefaultController {
    #s;
    constructor(s, k) { own(k); this.#s = s; }
    get desiredSize() { return this.#s.state === "errored" ? null : this.#s.state === "closed" ? 0 : this.#s.queue.room; }
    enqueue(v) { this.#s.put(v); }
    close() { this.#s.close(); }
    error(e) { this.#s.fail(e); }
}
tag(ReadableStreamDefaultController.prototype, "ReadableStreamDefaultController");
hide(g, "ReadableStreamDefaultController", ReadableStreamDefaultController);
class ReadableByteStreamController {
    #s;
    constructor(s, k) { own(k); this.#s = s; }
    get byobRequest() { return null; }
    get desiredSize() { return this.#s.state === "errored" ? null : this.#s.state === "closed" ? 0 : this.#s.queue.room; }
    enqueue(v) {
        if (!ArrayBuffer.isView(v) || !v.byteLength) throw new TypeError("a view with bytes in it is needed");
        this.#s.put(new Uint8Array(v.buffer, v.byteOffset, v.byteLength));
    }
    close() { this.#s.close(); }
    error(e) { this.#s.fail(e); }
}
tag(ReadableByteStreamController.prototype, "ReadableByteStreamController");
hide(g, "ReadableByteStreamController", ReadableByteStreamController);

class ReadableStreamDefaultReader {
    #s;
    #closed = later();
    constructor(stream) {
        const s = sourceOf(stream);
        if (s.reader) throw new TypeError("the stream is being read already");
        this.#s = s;
        s.reader = { closed: this.#closed };
        if (s.state === "closed") this.#closed.resolve();
        else if (s.state === "errored") this.#closed.reject(s.error);
    }
    get closed() { return this.#closed.promise; }
    read() { return this.#s ? this.#s.read() : Promise.reject(new TypeError("the reader was let go")); }
    cancel(why) { return this.#s ? this.#s.cancel(why) : Promise.reject(new TypeError("the reader was let go")); }
    releaseLock() {
        const s = this.#s;
        if (!s) return;
        const e = new TypeError("the reader was let go");
        for (const w of s.waiting.splice(0)) w.reject(e);
        if (s.state !== "readable") this.#closed = later();
        this.#closed.reject(e);
        s.reader = this.#s = null;
    }
}
tag(ReadableStreamDefaultReader.prototype, "ReadableStreamDefaultReader");
hide(g, "ReadableStreamDefaultReader", ReadableStreamDefaultReader);

class ReadableStream {
    #s;
    constructor(from, o) {
        if (from === null) throw new TypeError("the source must be an object");
        const bytes = from?.type !== undefined;
        if (bytes && String(from.type) !== "bytes") throw new TypeError(`'${from.type}' is not a type of stream`);
        const p = plan(o, bytes ? 0 : 1);
        if (bytes) p.size = (v) => v.byteLength;
        this.#s = new Source(from, p);
        this.#s.start(bytes ? new ReadableByteStreamController(this.#s, key) : new ReadableStreamDefaultController(this.#s, key));
    }
    static source(x) {
        if (typeof x !== "object" || x === null || !(#s in x)) throw new TypeError("a ReadableStream is needed");
        return x.#s;
    }
    static from(list) {
        const make = list?.[Symbol.asyncIterator] ?? list?.[Symbol.iterator];
        if (typeof make !== "function") throw new TypeError("the value cannot be gone through");
        const it = make.call(list);
        return new ReadableStream({
            async pull(c) {
                const x = await it.next();
                if (x.done) c.close();
                else c.enqueue(await x.value);
            },
            async cancel(why) { await it.return?.(why); },
        }, { highWaterMark: 0 });
    }
    get locked() { return this.#s.reader !== null; }
    getReader(o) {
        if (o?.mode !== undefined) throw new TypeError("readers with their own buffer are not supported");
        return new ReadableStreamDefaultReader(this);
    }
    cancel(why) { return this.locked ? Promise.reject(new TypeError("the stream is being read")) : this.#s.cancel(why); }
    tee() {
        const r = this.getReader(), ends = [], gone = [false, false], why = [];
        const all = later();
        let busy = false, more = false;
        const pull = async () => {
            if (busy) {
                more = true;
                return;
            }
            busy = true;
            do {
                more = false;
                let x;
                try { x = await r.read(); } catch (e) {
                    ends.forEach((c) => c.error(e));
                    all.resolve();
                    return;
                }
                ends.forEach((c, i) => { if (!gone[i]) x.done ? c.close() : c.enqueue(x.value); });
                if (x.done) {
                    all.resolve();
                    return;
                }
            } while (more);
            busy = false;
        };
        const half = (i) => new ReadableStream({
            start(c) { ends[i] = c; },
            pull,
            cancel(e) {
                gone[i] = true;
                why[i] = e;
                if (gone[0] && gone[1]) all.resolve(r.cancel(why));
                return all.promise;
            },
        });
        return [half(0), half(1)];
    }
    async pipeTo(to, { preventClose = false, preventAbort = false, preventCancel = false, signal } = {}) {
        const s = sinkOf(to);
        if (this.locked || s.writer) throw new TypeError("a stream is in use already");
        const r = this.getReader(), w = to.getWriter();
        this.#s.used = true;
        const stopped = later();
        const stop = () => stopped.reject(signal.reason);
        if (signal?.aborted) stop();
        else signal?.addEventListener("abort", stop);
        // Which side an error came from tells which one is left to be stopped.
        const side = (p, name) => p.catch((e) => { throw { e, name }; });
        try {
            for (;;) {
                await Promise.race([side(w.ready, "to"), side(stopped.promise, "signal")]);
                const x = await Promise.race([side(r.read(), "from"), side(stopped.promise, "signal"), side(w.closed.then(() => { throw new TypeError("the stream is closed"); }), "to")]);
                if (x.done) break;
                w.write(x.value).catch(() => {});
            }
            if (!preventClose) await side(w.close(), "to");
        } catch ({ e, name }) {
            if (name !== "to" && !preventAbort) await w.abort(e).catch(() => {});
            if (name !== "from" && !preventCancel) await r.cancel(e).catch(() => {});
            throw e;
        } finally {
            signal?.removeEventListener("abort", stop);
            r.releaseLock();
            w.releaseLock();
        }
    }
    pipeThrough(t, o) {
        const { readable, writable } = t;
        sourceOf(readable);
        sinkOf(writable);
        if (this.locked || writable.locked) throw new TypeError("a stream is in use already");
        this.pipeTo(writable, o).catch(() => {});
        return readable;
    }
    async *values({ preventCancel = false } = {}) {
        const r = this.getReader();
        let done = false;
        try {
            for (;;) {
                const x = await r.read().catch((e) => { done = true; throw e; });
                if (x.done) {
                    done = true;
                    return;
                }
                yield x.value;
            }
        } finally {
            if (!done && !preventCancel) await r.cancel();
            r.releaseLock();
        }
    }
}
const sourceOf = ReadableStream.source;
delete ReadableStream.source;
hide(ReadableStream.prototype, Symbol.asyncIterator, ReadableStream.prototype.values);
tag(ReadableStream.prototype, "ReadableStream");
hide(g, "ReadableStream", ReadableStream);

// ---- writing ----

class Sink {
    constructor(to, p) {
        this.to = to ?? {};
        this.queue = new Queue(p);
        this.state = "writable";
        this.writer = null;
        this.started = this.busy = false;
        this.closing = null;
        this.write = need(to, "write");
        this.finish = need(to, "close");
        this.stop = need(to, "abort");
        this.ready = later();
        this.closed = later();
        if (this.queue.room > 0) this.ready.resolve();
    }
    start(controller) {
        this.controller = controller;
        const first = need(this.to, "start")?.call(this.to, controller);
        Promise.resolve(first).then(() => { this.started = true; this.next(); }, (e) => this.fail(e));
    }
    next() {
        if (!this.started || this.busy || this.state !== "writable") return;
        const run = (f, done) => {
            this.busy = true;
            new Promise((yes) => yes(f())).then(() => { this.busy = false; done(); }, (e) => { this.busy = false; this.fail(e, true); });
        };
        if (this.queue.list.length) {
            const [item] = this.queue.list[0];
            run(() => this.write?.call(this.to, item.v, this.controller), () => {
                if (this.queue.list[0]?.[0] === item) this.queue.take();
                item.resolve();
                if (this.state === "writable" && !this.closing && this.queue.room > 0) this.ready.resolve();
                this.next();
            });
        } else if (this.closing) {
            run(() => this.finish?.call(this.to), () => {
                if (this.state !== "writable") return;
                this.state = "closed";
                this.closing.resolve();
                this.closed.resolve();
            });
        }
    }
    put(v) {
        if (this.state === "errored") return Promise.reject(this.error);
        if (this.closing || this.state === "closed") return Promise.reject(new TypeError("the stream is closed"));
        const item = later();
        item.v = v;
        const size = this.queue.size;
        try {
            const n = size(v);
            this.queue.size = () => n;
            this.queue.put(item);
        } catch (e) {
            this.fail(e);
            return Promise.reject(e);
        } finally {
            this.queue.size = size;
        }
        if (this.queue.room <= 0) {
            // What was fulfilled already is followed by a new one.
            this.ready.resolve();
            this.ready = later();
        }
        this.next();
        return item.promise;
    }
    close() {
        if (this.state === "errored") return Promise.reject(this.error);
        if (this.closing || this.state === "closed") return Promise.reject(new TypeError("the stream is closed"));
        this.closing = later();
        this.ready.resolve();
        this.next();
        return this.closing.promise;
    }
    fail(e) {
        if (this.state !== "writable") return;
        this.state = "errored";
        this.error = e;
        for (const [item] of this.queue.list) item.reject(e);
        this.queue.clear();
        this.ready.resolve();
        this.ready = later();
        this.ready.reject(e);
        this.closing?.reject(e);
        this.closed.reject(e);
    }
    async abort(why) {
        if (this.state !== "writable") return;
        this.fail(why);
        this.signal?.abort(why);
        await this.stop?.call(this.to, why);
    }
}
class WritableStreamDefaultController {
    #s;
    constructor(s, k) { own(k); this.#s = s; }
    get signal() { return (this.#s.signal ??= new AbortController()).signal; }
    error(e) { this.#s.fail(e); }
}
tag(WritableStreamDefaultController.prototype, "WritableStreamDefaultController");
hide(g, "WritableStreamDefaultController", WritableStreamDefaultController);
class WritableStreamDefaultWriter {
    #s;
    constructor(stream) {
        const s = sinkOf(stream);
        if (s.writer) throw new TypeError("the stream is being written already");
        this.#s = s;
        s.writer = this;
    }
    #get() {
        if (!this.#s) throw new TypeError("the writer was let go");
        return this.#s;
    }
    get closed() { return this.#s ? this.#s.closed.promise : Promise.reject(new TypeError("the writer was let go")); }
    get ready() { return this.#s ? this.#s.ready.promise : Promise.reject(new TypeError("the writer was let go")); }
    get desiredSize() {
        const s = this.#get();
        return s.state === "errored" ? null : s.state === "closed" ? 0 : s.queue.room;
    }
    async write(v) { return this.#get().put(v); }
    async close() { return this.#get().close(); }
    async abort(why) { return this.#get().abort(why); }
    releaseLock() {
        if (this.#s) this.#s.writer = null;
        this.#s = null;
    }
}
tag(WritableStreamDefaultWriter.prototype, "WritableStreamDefaultWriter");
hide(g, "WritableStreamDefaultWriter", WritableStreamDefaultWriter);
class WritableStream {
    #s;
    constructor(to, o) {
        if (to === null) throw new TypeError("the sink must be an object");
        if (to?.type !== undefined) throw new RangeError("the sink must not have a type");
        this.#s = new Sink(to, plan(o, 1));
        this.#s.start(new WritableStreamDefaultController(this.#s, key));
    }
    static sink(x) {
        if (typeof x !== "object" || x === null || !(#s in x)) throw new TypeError("a WritableStream is needed");
        return x.#s;
    }
    get locked() { return this.#s.writer !== null; }
    getWriter() { return new WritableStreamDefaultWriter(this); }
    async close() {
        if (this.locked) throw new TypeError("the stream is being written");
        return this.#s.close();
    }
    async abort(why) {
        if (this.locked) throw new TypeError("the stream is being written");
        return this.#s.abort(why);
    }
}
const sinkOf = WritableStream.sink;
delete WritableStream.sink;
tag(WritableStream.prototype, "WritableStream");
hide(g, "WritableStream", WritableStream);

// ---- on the way ----

class TransformStreamDefaultController {
    #out;
    #end;
    constructor(out, end, k) { own(k); this.#out = out; this.#end = end; }
    get desiredSize() { return this.#out.desiredSize; }
    enqueue(v) { this.#out.enqueue(v); }
    error(e) { this.#end(e); }
    terminate() {
        this.#out.close();
        this.#end(new TypeError("the stream was ended"), true);
    }
}
tag(TransformStreamDefaultController.prototype, "TransformStreamDefaultController");
hide(g, "TransformStreamDefaultController", TransformStreamDefaultController);
class TransformStream {
    #readable;
    #writable;
    constructor(t, into, from) {
        t ??= {};
        const [change, flush, cancel] = ["transform", "flush", "cancel"].map((n) => need(t, n));
        let out, c, wanted = later(), closed = false;
        this.#readable = new ReadableStream({
            start(x) { out = x; },
            pull() { wanted.resolve(); },
            cancel(why) { closed = true; sinkOf(writable).fail(why); wanted.resolve(); return cancel?.call(t, why); },
        }, { highWaterMark: 0, ...from });
        const source = sourceOf(this.#readable);
        const end = (e, quiet) => {
            if (!quiet) source.fail(e);
            sinkOf(writable).fail(e);
            wanted.resolve();
        };
        let begun;
        const writable = this.#writable = new WritableStream({
            start: () => begun,
            async write(v) {
                // It waits until somebody reads.
                while (!closed && !source.waiting.length && source.queue.room <= 0) {
                    wanted = later();
                    await wanted.promise;
                }
                if (closed || source.state !== "readable") return;
                try {
                    if (change) await change.call(t, v, c);
                    else c.enqueue(v);
                } catch (e) {
                    source.fail(e);
                    throw e;
                }
            },
            async close() {
                try {
                    await flush?.call(t, c);
                    if (source.state === "readable" && !source.closing) out.close();
                } catch (e) {
                    source.fail(e);
                    throw e;
                }
            },
            abort(why) { source.fail(why); return cancel?.call(t, why); },
        }, into);
        c = new TransformStreamDefaultController(out, end, key);
        begun = need(t, "start")?.call(t, c);
        if (begun?.then) {
            const s = sinkOf(writable);
            s.started = false;
            Promise.resolve(begun).then(() => { s.started = true; s.next(); }, (e) => end(e));
        }
    }
    get readable() { return this.#readable; }
    get writable() { return this.#writable; }
}
tag(TransformStream.prototype, "TransformStream");
hide(g, "TransformStream", TransformStream);

// A TransformStream with some more to tell.
function through(name, make) {
    const C = { [name]: class {
        #t;
        constructor(...a) {
            const [t, more] = make(...a);
            this.#t = new TransformStream(t);
            h.add(this, more);
        }
        get readable() { return this.#t.readable; }
        get writable() { return this.#t.writable; }
    } }[name];
    tag(C.prototype, name);
    hide(g, name, C);
}
through("TextDecoderStream", (label, o) => {
    const d = new TextDecoder(label, o);
    const send = (s, c) => { if (s) c.enqueue(s); };
    return [
        { transform(v, c) { send(d.decode(v, { stream: true }), c); }, flush(c) { send(d.decode(), c); } },
        { encoding: d.encoding, fatal: d.fatal, ignoreBOM: d.ignoreBOM },
    ];
});
through("TextEncoderStream", () => {
    // The first half of a character whose second half is in the next piece.
    let half = "";
    return [
        {
            transform(v, c) {
                let s = half + String(v);
                half = /[\ud800-\udbff]$/.test(s) ? s.slice(-1) : "";
                if (half) s = s.slice(0, -1);
                if (s) c.enqueue(h.utf8(s));
            },
            flush(c) { if (half) c.enqueue(new Uint8Array([0xef, 0xbf, 0xbd])); },
        },
        { encoding: "utf-8" },
    ];
});
for (const [name, size] of [["CountQueuingStrategy", () => 1], ["ByteLengthQueuingStrategy", (v) => v.byteLength]]) {
    const C = { [name]: class {
        #high;
        constructor(o) {
            if (o?.highWaterMark === undefined) throw new TypeError("the highWaterMark is missing");
            this.#high = Number(o.highWaterMark);
        }
        get highWaterMark() { return this.#high; }
        get size() { return size; }
    } }[name];
    tag(C.prototype, name);
    hide(g, name, C);
}

h.streamUsed = (s) => sourceOf(s).used;
h.useStream = (s) => { sourceOf(s).used = true; };
})
