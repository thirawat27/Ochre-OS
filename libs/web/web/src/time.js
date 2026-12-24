// What pages measure, and work that they put off: `performance`, idle callbacks and `scheduler`.
(function (h) {
"use strict";
const g = globalThis;
const str = String;
const { hide, tag, add, face } = h;

// ---- performance ----

class PerformanceEntry {
    constructor(key, name, entryType, startTime, duration) {
        if (key !== h) throw new TypeError("Illegal constructor");
        Object.assign(this, { name: str(name), entryType, startTime, duration });
    }
    toJSON() { return { ...this }; }
}
class PerformanceMark extends PerformanceEntry {
    constructor(name, o = {}) {
        super(h, name, "mark", o?.startTime ?? h.elapsed(), 0);
        this.detail = o?.detail ?? null;
    }
}
class PerformanceMeasure extends PerformanceEntry {}
class PerformanceResourceTiming extends PerformanceEntry {}
class PerformanceNavigationTiming extends PerformanceResourceTiming {}
const observers = new Set();
// The oldest go when there are too many.
let list = [];
function note(e) {
    if (list.length >= 5000) list = list.slice(1000);
    list.push(e);
    for (const o of observers) hear(o, e);
    return e;
}
const PHASES = ["domInteractive", "domContentLoadedEventStart", "domContentLoadedEventEnd", "domComplete", "loadEventStart", "loadEventEnd"];
// The page is here when its scripts begin: what was before that is not measured.
const BEFORE = ["redirectStart", "redirectEnd", "unloadEventStart", "unloadEventEnd", "secureConnectionStart", "workerStart"];
const SENT = ["fetchStart", "domainLookupStart", "domainLookupEnd", "connectStart", "connectEnd", "requestStart", "responseStart", "responseEnd"];
const document0 = new PerformanceNavigationTiming(h, h.address(), "navigation", 0, 0);
function navigation() {
    const at = h.phases();
    for (const k of [...BEFORE, ...SENT]) document0[k] = 0;
    PHASES.forEach((k, i) => { document0[k] = at[i]; });
    return Object.assign(document0, { duration: at[5], initiatorType: "navigation", nextHopProtocol: "", type: "navigate", redirectCount: 0, transferSize: 0, encodedBodySize: 0, decodedBodySize: 0, activationStart: 0, serverTiming: [] });
}
const all = () => [navigation(), ...list].sort((a, b) => a.startTime - b.startTime);
class PerformanceTiming {
    toJSON() { return Object.fromEntries([...BEFORE.slice(0, 5), ...SENT, ...PHASES, "navigationStart", "domLoading"].map((k) => [k, this[k]])); }
}
add(PerformanceTiming.prototype, { get navigationStart() { return h.began(); }, get domLoading() { return h.began(); } });
BEFORE.slice(0, 5).forEach((k) => hide(PerformanceTiming.prototype, k, 0));
SENT.forEach((k) => hide(PerformanceTiming.prototype, k, h.began()));
PHASES.forEach((k, i) => add(PerformanceTiming.prototype, { get [k]() { const t = h.phases()[i]; return t && Math.round(h.began() + t); } }));
class PerformanceNavigation {}
add(PerformanceNavigation.prototype, { type: 0, redirectCount: 0, TYPE_NAVIGATE: 0, TYPE_RELOAD: 1, TYPE_BACK_FORWARD: 2, TYPE_RESERVED: 255 });
const timing = new PerformanceTiming(), way = new PerformanceNavigation();
class Performance extends EventTarget {
    constructor(key) {
        if (key !== h) throw new TypeError("Illegal constructor");
        super();
    }
    now() { return h.elapsed(); }
    get timeOrigin() { return h.began(); }
    get timing() { return timing; }
    get navigation() { return way; }
    mark(name, o) { return note(new PerformanceMark(name, o)); }
    measure(name, from, to) {
        const o = typeof from === "object" && from !== null ? from : { start: from, end: to };
        const at = (x, other) => {
            if (x == null) return other;
            if (typeof x === "number") return x;
            const m = list.findLast((e) => e.entryType === "mark" && e.name === str(x));
            if (m) return m.startTime;
            if (x in timing) return timing[x] && timing[x] - h.began();
            throw new DOMException(`the mark '${x}' does not exist`, "SyntaxError");
        };
        let end = at(o.end, undefined), start = at(o.start, undefined);
        if (end === undefined) end = o.duration != null && start !== undefined ? start + o.duration : h.elapsed();
        if (start === undefined) start = o.duration != null ? end - o.duration : 0;
        return note(Object.assign(new PerformanceMeasure(h, name, "measure", start, end - start), { detail: o.detail ?? null }));
    }
    clearMarks(name) { list = list.filter((e) => e.entryType !== "mark" || name !== undefined && e.name !== str(name)); }
    clearMeasures(name) { list = list.filter((e) => e.entryType !== "measure" || name !== undefined && e.name !== str(name)); }
    clearResourceTimings() { list = list.filter((e) => e.entryType !== "resource"); }
    setResourceTimingBufferSize() {}
    getEntries() { return all(); }
    getEntriesByType(type) { return all().filter((e) => e.entryType === str(type)); }
    getEntriesByName(name, type) { return all().filter((e) => e.name === str(name) && (type === undefined || e.entryType === type)); }
    toJSON() { return { timeOrigin: this.timeOrigin, timing: timing.toJSON() }; }
}
class PerformanceObserverEntryList {
    #all;
    constructor(all) { this.#all = all; }
    getEntries() { return this.#all; }
    getEntriesByType(type) { return this.#all.filter((e) => e.entryType === type); }
    getEntriesByName(name) { return this.#all.filter((e) => e.name === name); }
}
const TYPES = Object.freeze(["mark", "measure", "navigation", "resource"]);
class PerformanceObserver {
    #f;
    #types = new Set();
    #waiting = [];
    constructor(f) {
        if (typeof f !== "function") throw new TypeError("parameter 1 is not of type 'Function'");
        this.#f = f;
    }
    static get supportedEntryTypes() { return TYPES; }
    observe(o = {}) {
        if (!o.type && !o.entryTypes) throw new TypeError("type or entryTypes is needed");
        for (const t of o.entryTypes ?? [o.type]) this.#types.add(t);
        observers.add(this);
        if (o.buffered) all().filter((e) => e.entryType === o.type && (e.entryType !== "navigation" || e.duration > 0)).forEach((e) => hear(this, e));
    }
    disconnect() {
        observers.delete(this);
        this.#types.clear();
        this.#waiting = [];
    }
    takeRecords() { return this.#waiting.splice(0); }
    static hear(o, e) {
        if (!o.#types.has(e.entryType) || o.#waiting.length >= 5000) return;
        if (o.#waiting.push(e) === 1) {
            setTimeout(() => {
                const got = o.takeRecords();
                if (got.length) o.#f.call(o, new PerformanceObserverEntryList(got), o);
            }, 0);
        }
    }
}
const { hear } = PerformanceObserver;
delete PerformanceObserver.hear;
for (const C of [Performance, PerformanceEntry, PerformanceMark, PerformanceMeasure, PerformanceResourceTiming, PerformanceNavigationTiming, PerformanceTiming, PerformanceNavigation,
    PerformanceObserver, PerformanceObserverEntryList]) {
    tag(C.prototype, C.name);
    hide(g, C.name, C);
}
hide(g, "performance", new Performance(h));
// `net.js` tells of every request.
h.fetched = (name, initiatorType, startTime, size) => {
    const end = h.elapsed();
    note(Object.assign(new PerformanceResourceTiming(h, name, "resource", startTime, end - startTime), Object.fromEntries([...BEFORE, ...SENT].map((k) => [k, 0])),
        { fetchStart: startTime, responseEnd: end, initiatorType, nextHopProtocol: "", transferSize: 0, encodedBodySize: size, decodedBodySize: size, serverTiming: [] }));
};

// ---- work for later ----

class IdleDeadline {
    #end;
    constructor(end, didTimeout) { this.#end = end; this.didTimeout = didTimeout; }
    timeRemaining() { return Math.max(0, this.#end - h.elapsed()); }
}
tag(IdleDeadline.prototype, "IdleDeadline");
hide(g, "IdleDeadline", IdleDeadline);
hide(g, "requestIdleCallback", function requestIdleCallback(f) {
    if (typeof f !== "function") throw new TypeError("parameter 1 is not of type 'Function'");
    return setTimeout(() => f(new IdleDeadline(h.elapsed() + 50, false)), 1);
});

const PRIORITIES = ["user-blocking", "user-visible", "background"];
const queues = [[], [], []];
function next() {
    const task = queues.find((q) => q.length)?.shift();
    if (queues.some((q) => q.length)) setTimeout(next, 0);
    task?.();
}
function queue(priority, task) {
    const i = PRIORITIES.indexOf(priority);
    if (i < 0) throw new TypeError(`'${priority}' is not a priority`);
    if (queues[i].length >= 10000) throw new RangeError("too many tasks");
    if (!queues.some((q) => q.length)) setTimeout(next, 0);
    queues[i].push(task);
}
class Scheduler {
    postTask(f, o = {}) {
        return new Promise((resolve, reject) => {
            if (typeof f !== "function") throw new TypeError("parameter 1 is not of type 'Function'");
            const { signal } = o;
            if (signal?.aborted) throw signal.reason;
            let on = true;
            signal?.addEventListener("abort", () => { on = false; reject(signal.reason); }, { once: true });
            const run = () => { if (on) try { resolve(f()); } catch (x) { reject(x); } };
            const add = () => queue(o.priority ?? signal?.priority ?? "user-visible", run);
            if (o.delay > 0) setTimeout(add, o.delay);
            else add();
        });
    }
    yield() { return new Promise((resolve) => queue("user-blocking", resolve)); }
}
tag(Scheduler.prototype, "Scheduler");
hide(g, "Scheduler", Scheduler);
hide(g, "scheduler", new Scheduler());
})
