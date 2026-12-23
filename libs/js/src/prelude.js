// The part of the library that calls functions of scripts. It is compiled
// like a script, but `%name(...)` calls into the machine (see `vm.rs`), and
// its functions do not show in stack traces.
(function (h) {
"use strict";
const def = h.def;
const { min, max } = Math;
const iterator = Symbol.iterator;

function fn(f, what) {
    if (!%isCallable(f)) %typeError(what + ": callback is not a function");
}
function getter(on, k, get, set) {
    Object.defineProperty(on, k, { get, set, enumerable: false, configurable: true });
}

// ---- arrays ----

def(Array.prototype, {
    forEach(f, t) {
        const o = %toObject(this), n = %toLength(o.length);
        fn(f, "forEach");
        for (let i = 0; i < n; i++) if (i in o) %call(f, t, o[i], i, o);
    },
    map(f, t) {
        const o = %toObject(this), n = %toLength(o.length);
        fn(f, "map");
        const r = %species(o, n);
        for (let i = 0; i < n; i++) if (i in o) %put(r, i, %call(f, t, o[i], i, o));
        if (r.length !== n) r.length = n;
        return r;
    },
    filter(f, t) {
        const o = %toObject(this), n = %toLength(o.length);
        fn(f, "filter");
        const r = %species(o, 0);
        let k = 0;
        for (let i = 0; i < n; i++) {
            if (i in o) {
                const v = o[i];
                if (%call(f, t, v, i, o)) %put(r, k++, v);
            }
        }
        return r;
    },
    some(f, t) {
        const o = %toObject(this), n = %toLength(o.length);
        fn(f, "some");
        for (let i = 0; i < n; i++) if (i in o && %call(f, t, o[i], i, o)) return true;
        return false;
    },
    every(f, t) {
        const o = %toObject(this), n = %toLength(o.length);
        fn(f, "every");
        for (let i = 0; i < n; i++) if (i in o && !%call(f, t, o[i], i, o)) return false;
        return true;
    },
    find(f, t) {
        const o = %toObject(this), n = %toLength(o.length);
        fn(f, "find");
        for (let i = 0; i < n; i++) {
            const v = o[i];
            if (%call(f, t, v, i, o)) return v;
        }
    },
    findIndex(f, t) {
        const o = %toObject(this), n = %toLength(o.length);
        fn(f, "findIndex");
        for (let i = 0; i < n; i++) if (%call(f, t, o[i], i, o)) return i;
        return -1;
    },
    findLast(f, t) {
        const o = %toObject(this);
        let i = %toLength(o.length);
        fn(f, "findLast");
        while (i-- > 0) {
            const v = o[i];
            if (%call(f, t, v, i, o)) return v;
        }
    },
    findLastIndex(f, t) {
        const o = %toObject(this);
        let i = %toLength(o.length);
        fn(f, "findLastIndex");
        while (i-- > 0) if (%call(f, t, o[i], i, o)) return i;
        return -1;
    },
    reduce(f, start) {
        const o = %toObject(this), n = %toLength(o.length);
        fn(f, "reduce");
        let i = 0, r = start;
        if (arguments.length < 2) {
            while (i < n && !(i in o)) i++;
            if (i >= n) %typeError("reduce of empty array with no initial value");
            r = o[i++];
        }
        for (; i < n; i++) if (i in o) r = f(r, o[i], i, o);
        return r;
    },
    reduceRight(f, start) {
        const o = %toObject(this);
        let i = %toLength(o.length) - 1, r = start;
        fn(f, "reduceRight");
        if (arguments.length < 2) {
            while (i >= 0 && !(i in o)) i--;
            if (i < 0) %typeError("reduce of empty array with no initial value");
            r = o[i--];
        }
        for (; i >= 0; i--) if (i in o) r = f(r, o[i], i, o);
        return r;
    },
    flat(depth) {
        const o = %toObject(this), r = %species(o, 0);
        flatten(r, o, depth === undefined ? 1 : %toInt(depth), 0);
        return r;
    },
    flatMap(f, t) {
        const o = %toObject(this), n = %toLength(o.length);
        fn(f, "flatMap");
        const r = %species(o, 0);
        let k = 0;
        for (let i = 0; i < n; i++) {
            if (!(i in o)) continue;
            const v = %call(f, t, o[i], i, o);
            if (Array.isArray(v)) k = flatten(r, v, 0, k);
            else %put(r, k++, v);
        }
        return r;
    },
    sort(f) {
        if (f !== undefined) fn(f, "sort");
        const o = %toObject(this), n = %toLength(o.length);
        const v = [];
        for (let i = 0; i < n; i++) if (i in o) v.push(o[i]);
        const s = sorted(v, f, byText);
        for (let i = 0; i < s.length; i++) o[i] = s[i];
        for (let i = s.length; i < n; i++) delete o[i];
        return o;
    },
    toSorted(f) {
        if (f !== undefined) fn(f, "toSorted");
        return sorted(Array.from(%toObject(this)), f, byText);
    },
    toReversed() {
        return Array.from(%toObject(this)).reverse();
    },
    toSpliced(...a) {
        const v = Array.from(%toObject(this));
        v.splice(...a);
        return v;
    },
    with(i, x) {
        const v = Array.from(%toObject(this));
        let k = %toInt(i);
        if (k < 0) k += v.length;
        if (k < 0 || k >= v.length) %rangeError("invalid index");
        v[k] = x;
        return v;
    },
});
Object.defineProperty(Array.prototype, Symbol.unscopables, {
    value: { __proto__: null, at: true, copyWithin: true, entries: true, fill: true, find: true, findIndex: true, findLast: true, findLastIndex: true, flat: true, flatMap: true, includes: true, keys: true, toReversed: true, toSorted: true, toSpliced: true, values: true },
    configurable: true,
});

function flatten(r, o, depth, k) {
    const n = %toLength(o.length);
    for (let i = 0; i < n; i++) {
        if (!(i in o)) continue;
        const v = o[i];
        if (depth > 0 && Array.isArray(v)) k = flatten(r, v, depth - 1, k);
        else %put(r, k++, v);
    }
    return k;
}

function byText(v) {
    // Texts are made once, then compared as they are.
    const s = v.map((x) => [`${typeof x === "symbol" ? %typeError("cannot convert a symbol to a string") : x}`, x]);
    return merge(s, (a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)).map((x) => x[1]);
}
/// The values in order, undefined ones last.
function sorted(v, f, plain) {
    const all = v.length;
    v = v.filter((x) => x !== undefined);
    const s = f === undefined ? plain(v) : merge(v, f);
    while (s.length < all) s.push(undefined);
    return s;
}
/// Stable merge sort: runs of 8 by insertion, then doubled.
function merge(v, f) {
    const n = v.length;
    for (let s = 0; s < n; s += 8) {
        const e = min(s + 8, n);
        for (let i = s + 1; i < e; i++) {
            const x = v[i];
            let j = i;
            while (j > s && f(v[j - 1], x) > 0) {
                v[j] = v[j - 1];
                j--;
            }
            v[j] = x;
        }
    }
    let to = v.slice();
    for (let w = 8; w < n; w *= 2) {
        for (let s = 0; s < n; s += 2 * w) {
            const m = min(s + w, n), e = min(s + 2 * w, n);
            let a = s, b = m, k = s;
            while (a < m && b < e) to[k++] = f(v[a], v[b]) > 0 ? v[b++] : v[a++];
            while (a < m) to[k++] = v[a++];
            while (b < e) to[k++] = v[b++];
        }
        [v, to] = [to, v];
    }
    return v;
}

def(Array, {
    from(src, f, t) {
        if (f !== undefined) fn(f, "Array.from");
        if (src === undefined || src === null) %typeError("Array.from: undefined or null is not iterable");
        const own = this === Array || !%isCtor(this);
        const next = src[iterator];
        let k = 0;
        if (next !== undefined && next !== null) {
            const r = own ? [] : new this();
            for (const v of src) {
                %put(r, k, f === undefined ? v : %call(f, t, v, k));
                k++;
            }
            if (!own) r.length = k;
            return r;
        }
        const o = %toObject(src), n = %toLength(o.length);
        const r = own ? [] : new this(n);
        for (; k < n; k++) %put(r, k, f === undefined ? o[k] : %call(f, t, o[k], k));
        if (!own || r.length !== n) r.length = n;
        return r;
    },
    async fromAsync(src, f, t) {
        const r = [];
        if (src[Symbol.asyncIterator] || src[iterator]) for await (const v of src) r.push(f ? await %call(f, t, v, r.length) : v);
        else for (let i = 0; i < src.length; i++) r.push(f ? await %call(f, t, await src[i], i) : await src[i]);
        return r;
    },
});

// ---- typed arrays ----

const typedProto = h.typed;
const typedLength = Object.getOwnPropertyDescriptor(typedProto, "length").get;
const array = Array.prototype;
for (const k of ["forEach", "some", "every", "find", "findIndex", "findLast", "findLastIndex", "reduce", "reduceRight"]) {
    Object.defineProperty(typedProto, k, { value: array[k], writable: true, configurable: true });
}
const like = (o, a) => new (o.constructor ?? Object.getPrototypeOf(o).constructor)(a);
const byNumber = (a, b) => (a < b ? -1 : a > b ? 1 : a !== a ? (b !== b ? 0 : 1) : b !== b ? -1 : a === 0 && b === 0 ? (Object.is(a, b) ? 0 : Object.is(a, -0) ? -1 : 1) : 0);
def(typedProto, {
    map(f, t) {
        const n = %call(typedLength, this);
        fn(f, "map");
        const r = like(this, n);
        for (let i = 0; i < n; i++) r[i] = %call(f, t, this[i], i, this);
        return r;
    },
    filter(f, t) {
        fn(f, "filter");
        return like(this, %call(array.filter, Array.from(this), (v, i) => %call(f, t, v, i, this)));
    },
    sort(f) {
        if (f !== undefined) fn(f, "sort");
        this.set(merge(Array.from(this), f ?? byNumber));
        return this;
    },
    toSorted(f) {
        return like(this, this).sort(f);
    },
    toReversed() {
        return like(this, this).reverse();
    },
    with(i, v) {
        const r = like(this, this);
        let k = %toInt(i);
        if (k < 0) k += r.length;
        if (k < 0 || k >= r.length) %rangeError("invalid index");
        r[k] = v;
        return r;
    },
});
def(Object.getPrototypeOf(Int8Array), {
    from(src, f, t) {
        if (!%isCtor(this)) %typeError("not a constructor");
        return new this(Array.from(src, f, t));
    },
    of(...v) {
        if (!%isCtor(this)) %typeError("not a constructor");
        return new this(v);
    },
});

// ---- iterators ----

const next = {
    next() {
        return h.iterNext(this);
    },
}.next;
def(h.iter, {
    next,
    [iterator]() {
        return this;
    },
});
for (const [p, n] of [["arrayIter", "Array Iterator"], ["stringIter", "String Iterator"], ["mapIter", "Map Iterator"], ["setIter", "Set Iterator"], ["generator", "Generator"], ["asyncGenerator", "AsyncGenerator"]]) {
    Object.defineProperty(h[p], Symbol.toStringTag, { value: n, configurable: true });
}
Object.setPrototypeOf(h.generator, h.iter);
const gen = {
    next(v) {
        return %resume(this, 0, v);
    },
    return(v) {
        return %resume(this, 2, v);
    },
    throw(v) {
        return %resume(this, 1, v);
    },
};
def(h.generator, gen);
const asyncIter = {};
def(asyncIter, {
    [Symbol.asyncIterator]() {
        return this;
    },
});
Object.setPrototypeOf(h.asyncGenerator, asyncIter);
def(h.asyncGenerator, {
    next(v) {
        return h.agen(this, 0, v);
    },
    throw(v) {
        return h.agen(this, 1, v);
    },
    return(v) {
        return h.agen(this, 2, v);
    },
});
// The prototypes of generator functions hold those of their objects.
for (const [f, p] of [[h.generatorFunction, h.generator], [h.asyncGeneratorFunction, h.asyncGenerator]]) {
    Object.defineProperty(f, "prototype", { value: p, configurable: true });
    Object.defineProperty(p, "constructor", { value: f, configurable: true });
}

function asyncFromSync(it) {
    const step = it.next;
    const wrap = (r, close) => {
        if (!%isObject(r)) %typeError("iterator result is not an object");
        const { done, value } = r;
        return Promise.resolve(value).then(
            (value) => ({ value, done: !!done }),
            (e) => {
                if (!done && close) it.return?.();
                throw e;
            },
        );
    };
    return {
        async next(v) {
            return wrap(%call(step, it, v), true);
        },
        async return(v) {
            const f = it.return;
            return f === undefined || f === null ? { value: v, done: true } : wrap(%call(f, it, v), false);
        },
        async throw(v) {
            const f = it.throw;
            if (f !== undefined && f !== null) return wrap(%call(f, it, v), true);
            it.return?.();
            %typeError("the iterator does not provide a 'throw' method");
        },
    };
}

/// Drive any iterator with a `next` method.
function* pull(o) {
    const step = o.next;
    let done = false;
    try {
        for (;;) {
            const r = %call(step, o);
            if (!%isObject(r)) %typeError("iterator result is not an object");
            if (r.done) {
                done = true;
                return;
            }
            yield r.value;
        }
    } catch (e) {
        done = true;
        throw e;
    } finally {
        if (!done) o.return?.();
    }
}
function self(o) {
    if (!%isObject(o)) %typeError("Iterator.prototype method called on a value that is not an object");
    return o;
}
function count(n) {
    const v = +n;
    if (v !== v || v < 0) %rangeError(`${n} must be positive`);
    return %toInt(v);
}
const lazy = {
    *map(o, f) {
        let i = 0;
        for (const v of pull(o)) yield f(v, i++);
    },
    *filter(o, f) {
        let i = 0;
        for (const v of pull(o)) if (f(v, i++)) yield v;
    },
    *take(o, n) {
        if (n === 0) return void o.return?.();
        for (const v of pull(o)) {
            yield v;
            if (--n <= 0) return;
        }
    },
    *drop(o, n) {
        for (const v of pull(o)) if (n > 0) n--; else yield v;
    },
    *flatMap(o, f) {
        let i = 0;
        for (const v of pull(o)) {
            const r = f(v, i++);
            if (!%isObject(r)) %typeError("flatMap: the result is not iterable");
            yield* %isCallable(r[iterator]) ? r : pull(r);
        }
    },
};
def(h.iter, {
    map(f) {
        fn(f, "map");
        return lazy.map(self(this), f);
    },
    filter(f) {
        fn(f, "filter");
        return lazy.filter(self(this), f);
    },
    take(n) {
        return lazy.take(self(this), count(n));
    },
    drop(n) {
        return lazy.drop(self(this), count(n));
    },
    flatMap(f) {
        fn(f, "flatMap");
        return lazy.flatMap(self(this), f);
    },
    reduce(f, start) {
        fn(f, "reduce");
        let some = arguments.length > 1, r = start, i = 0;
        for (const v of pull(self(this))) {
            r = some ? f(r, v, i) : v;
            some = true;
            i++;
        }
        if (!some) %typeError("reduce of empty iterator with no initial value");
        return r;
    },
    toArray() {
        return [...pull(self(this))];
    },
    forEach(f) {
        fn(f, "forEach");
        let i = 0;
        for (const v of pull(self(this))) f(v, i++);
    },
    some(f) {
        fn(f, "some");
        let i = 0;
        for (const v of pull(self(this))) if (f(v, i++)) return true;
        return false;
    },
    every(f) {
        fn(f, "every");
        let i = 0;
        for (const v of pull(self(this))) if (!f(v, i++)) return false;
        return true;
    },
    find(f) {
        fn(f, "find");
        let i = 0;
        for (const v of pull(self(this))) if (f(v, i++)) return v;
    },
});
function Iterator() {
    if (new.target === undefined || new.target === Iterator) %typeError("abstract class Iterator is not directly constructable");
}
Object.defineProperty(Iterator, "prototype", { value: h.iter, writable: false });
def(h.iter, { constructor: Iterator });
Object.defineProperty(h.iter, Symbol.toStringTag, { value: "Iterator", configurable: true, writable: true });
def(Iterator, {
    from(o) {
        const f = o[iterator];
        const it = f === undefined || f === null ? o : %call(f, o);
        return self(it) instanceof Iterator ? it : pull(it);
    },
});
def(globalThis, { Iterator });

// ---- Object, Map, Set ----

def(Object, {
    groupBy(items, f) {
        fn(f, "groupBy");
        const r = { __proto__: null };
        let i = 0;
        for (const v of items) {
            let k = f(v, i++);
            if (typeof k !== "symbol") k = `${k}`;
            if (k in r) r[k].push(v);
            else r[k] = [v];
        }
        return r;
    },
});
const mapEntries = Map.prototype.entries, setValues = Set.prototype.values;
def(Map, {
    groupBy(items, f) {
        fn(f, "groupBy");
        const r = new Map();
        let i = 0;
        for (const v of items) {
            const k = f(v, i++), l = r.get(k);
            if (l) l.push(v);
            else r.set(k, [v]);
        }
        return r;
    },
});
def(Map.prototype, {
    forEach(f, t) {
        const it = %call(mapEntries, this);
        fn(f, "Map.forEach");
        for (const e of it) %call(f, t, e[1], e[0], this);
    },
});
/// The parts of a set-like argument.
function setLike(o) {
    if (!%isObject(o)) %typeError("the argument is not a set");
    const size = +o.size;
    if (size !== size) %typeError("the size of the argument is not a number");
    fn(o.has, "Set");
    fn(o.keys, "Set");
    return { size, has: (v) => o.has(v), keys: () => pull(o.keys()) };
}
def(Set.prototype, {
    forEach(f, t) {
        const it = %call(setValues, this);
        fn(f, "Set.forEach");
        for (const v of it) %call(f, t, v, v, this);
    },
    union(o) {
        const r = new Set(%call(setValues, this));
        for (const v of setLike(o).keys()) r.add(v);
        return r;
    },
    intersection(o) {
        const r = new Set(), s = setLike(o);
        if (this.size <= s.size) for (const v of %call(setValues, this)) s.has(v) && r.add(v);
        else for (const v of s.keys()) this.has(v) && r.add(v);
        return r;
    },
    difference(o) {
        const r = new Set(%call(setValues, this)), s = setLike(o);
        if (this.size <= s.size) for (const v of %call(setValues, this)) s.has(v) && r.delete(v);
        else for (const v of s.keys()) r.delete(v);
        return r;
    },
    symmetricDifference(o) {
        const r = new Set(%call(setValues, this));
        for (const v of setLike(o).keys()) this.has(v) ? r.delete(v) : r.add(v);
        return r;
    },
    isSubsetOf(o) {
        const s = setLike(o);
        if (this.size > s.size) return false;
        for (const v of %call(setValues, this)) if (!s.has(v)) return false;
        return true;
    },
    isSupersetOf(o) {
        const s = setLike(o);
        if (this.size < s.size) return false;
        for (const v of s.keys()) if (!this.has(v)) return false;
        return true;
    },
    isDisjointFrom(o) {
        const s = setLike(o);
        for (const v of %call(setValues, this)) if (s.has(v)) return false;
        return true;
    },
});

// ---- promises ----

function capability(C) {
    if (!%isCtor(C)) %typeError("not a constructor");
    let resolve, reject;
    const promise = new C((a, b) => {
        if (resolve !== undefined || reject !== undefined) %typeError("promise executor has already been invoked");
        resolve = a;
        reject = b;
    });
    fn(resolve, "Promise");
    fn(reject, "Promise");
    return { promise, resolve, reject };
}
/// `each(p, i, cap)` for all promises of a list; `end(count, cap)` afterwards.
function combine(C, list, each, end) {
    const cap = capability(C);
    try {
        const { resolve } = C;
        fn(resolve, "Promise.resolve");
        let i = 0;
        for (const v of list) each(%call(resolve, C, v), i++, cap);
        end(i, cap);
    } catch (e) {
        cap.reject(e);
    }
    return cap.promise;
}
/// Collect one value per promise; settles when all are there.
function gather(C, list, watch) {
    const out = [];
    let left = 1;
    const settle = (cap) => {
        if (--left === 0) cap.resolve(out);
    };
    return combine(C, list, (p, i, cap) => {
        let called = false;
        out[i] = undefined;
        left++;
        const put = (make) => (v) => {
            if (called) return;
            called = true;
            out[i] = make(v);
            settle(cap);
        };
        watch(p, put, cap);
    }, (n, cap) => settle(cap));
}
def(Promise, {
    resolve(v) {
        if (!%isObject(this)) %typeError("Promise.resolve called on a value that is not an object");
        if (v instanceof Promise && v.constructor === this) return v;
        const cap = capability(this);
        %call(cap.resolve, undefined, v);
        return cap.promise;
    },
    reject(e) {
        const cap = capability(this);
        %call(cap.reject, undefined, e);
        return cap.promise;
    },
    all(list) {
        return gather(this, list, (p, put, cap) => p.then(put((v) => v), cap.reject));
    },
    allSettled(list) {
        return gather(this, list, (p, put) => p.then(put((value) => ({ status: "fulfilled", value })), put((reason) => ({ status: "rejected", reason }))));
    },
    race(list) {
        return combine(this, list, (p, i, cap) => p.then(cap.resolve, cap.reject), () => {});
    },
    any(list) {
        const errors = [];
        let left = 1;
        const settle = (cap) => {
            if (--left === 0) cap.reject(new AggregateError(errors, "all promises were rejected"));
        };
        return combine(this, list, (p, i, cap) => {
            left++;
            errors[i] = undefined;
            p.then(cap.resolve, (e) => {
                errors[i] = e;
                settle(cap);
            });
        }, (n, cap) => settle(cap));
    },
    withResolvers() {
        return capability(this);
    },
    try(f, ...a) {
        const cap = capability(this);
        try {
            cap.resolve(f(...a));
        } catch (e) {
            cap.reject(e);
        }
        return cap.promise;
    },
});
def(Promise.prototype, {
    catch(f) {
        return this.then(undefined, f);
    },
    finally(f) {
        if (!%isObject(this)) %typeError("Promise.prototype.finally called on a value that is not an object");
        if (!%isCallable(f)) return this.then(f, f);
        const C = this.constructor?.[Symbol.species] ?? Promise;
        return this.then(
            (v) => C.resolve(f()).then(() => v),
            (e) => C.resolve(f()).then(() => { throw e; }),
        );
    },
});

return { next, genNext: gen.next, asyncFromSync };
})
