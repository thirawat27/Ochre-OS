// `Intl` for English and Thai (other languages get English texts with their
// usual order of numeric dates), written against what Chrome shows.
(function (h) {
"use strict";
const NB = "\u00a0";
const en = {
    months: "January February March April May June July August September October November December".split(" "),
    short: "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(" "),
    days: "Sunday Monday Tuesday Wednesday Thursday Friday Saturday".split(" "),
    ago: (n, u) => `${n} ago`,
    ahead: (n, u) => `in ${n}`,
    units: { second: "second", minute: "minute", hour: "hour", day: "day", week: "week", month: "month", quarter: "quarter", year: "year" },
    near: { second: { 0: "now" }, minute: { 0: "this minute" }, hour: { 0: "this hour" }, day: { "-1": "yesterday", 0: "today", 1: "tomorrow" }, week: { "-1": "last week", 0: "this week", 1: "next week" }, month: { "-1": "last month", 0: "this month", 1: "next month" }, quarter: { "-1": "last quarter", 0: "this quarter", 1: "next quarter" }, year: { "-1": "last year", 0: "this year", 1: "next year" } },
    scale: [" trillion", " billion", " million", " thousand"],
};
const th = {
    months: "มกราคม กุมภาพันธ์ มีนาคม เมษายน พฤษภาคม มิถุนายน กรกฎาคม สิงหาคม กันยายน ตุลาคม พฤศจิกายน ธันวาคม".split(" "),
    short: "ม.ค. ก.พ. มี.ค. เม.ย. พ.ค. มิ.ย. ก.ค. ส.ค. ก.ย. ต.ค. พ.ย. ธ.ค.".split(" "),
    days: "อาทิตย์ จันทร์ อังคาร พุธ พฤหัสบดี ศุกร์ เสาร์".split(" "),
    ago: (n, u) => n + (u === "quarter" || u === "year" ? "ที่แล้ว" : "ที่ผ่านมา"),
    ahead: (n) => `ในอีก ${n}`,
    units: { second: "วินาที", minute: "นาที", hour: "ชั่วโมง", day: "วัน", week: "สัปดาห์", month: "เดือน", quarter: "ไตรมาส", year: "ปี" },
    near: { second: { 0: "ขณะนี้" }, minute: { 0: "นาทีนี้" }, hour: { 0: "ชั่วโมงนี้" }, day: { "-2": "เมื่อวานซืน", "-1": "เมื่อวาน", 0: "วันนี้", 1: "พรุ่งนี้", 2: "มะรืนนี้" }, week: { "-1": "สัปดาห์ที่แล้ว", 0: "สัปดาห์นี้", 1: "สัปดาห์หน้า" }, month: { "-1": "เดือนที่แล้ว", 0: "เดือนนี้", 1: "เดือนหน้า" }, quarter: { "-1": "ไตรมาสที่แล้ว", 0: "ไตรมาสนี้", 1: "ไตรมาสหน้า" }, year: { "-1": "ปีที่แล้ว", 0: "ปีนี้", 1: "ปีหน้า" } },
    scale: [" ล้านล้าน", " พันล้าน", " ล้าน", " พัน"],
};

function tags(l) {
    if (l === undefined) return [];
    const list = typeof l === "string" ? [l] : Array.isArray(l) ? l : [String(l)];
    return list.map((t) => {
        if (typeof t !== "string" && !%isObject(t)) %typeError("incorrect locale information provided");
        t = String(t);
        if (!/^[a-z]{2,8}(-[a-z0-9]{1,8})*$/i.test(t)) %rangeError(`incorrect locale information provided: ${t}`);
        const [first, ...rest] = t.split("-");
        let ext = false;
        return [first.toLowerCase(), ...rest.map((p) => {
            ext ||= p.length === 1;
            return ext ? p.toLowerCase() : p.length === 2 ? p.toUpperCase() : p.length === 4 ? p[0].toUpperCase() + p.slice(1).toLowerCase() : p.toLowerCase();
        })].join("-");
    });
}
/// What a locale means here: its texts, the order of dates, separators.
function locale(l) {
    const tag = tags(l)[0] ?? "en-US";
    const base = tag.split("-u-")[0], ext = (tag.split("-u-")[1] ?? "").split("-");
    const key = (k) => {
        const i = ext.indexOf(k);
        return i < 0 ? undefined : ext[i + 1];
    };
    const lang = base.split("-")[0];
    const isTh = lang === "th";
    const order = isTh ? "th" : /^(sv|lt)|^en-CA|^fr-CA/.test(base) ? "iso" : base === "en" || base === "en-US" ? "us" : "gb";
    const comma = /^(de|es|it|nl|pt|id|tr|da|el|vi)$/.test(lang);
    return { tag, base, lang, t: isTh ? th : en, isTh, order, group: comma ? "." : lang === "fr" ? "\u202f" : ",", point: comma || lang === "fr" ? "," : ".", ca: key("ca") ?? (isTh ? "buddhist" : "gregory"), nu: key("nu") ?? "latn", hc: key("hc") };
}
const digits = (s, nu) => (nu === "thai" ? s.replace(/[0-9]/g, (d) => String.fromCharCode(0xe50 + +d)) : s);
function options(o) {
    if (o === null) %typeError("cannot convert undefined or null to object");
    return o === undefined ? {} : %toObject(o);
}
function supported(l) {
    return tags(l);
}
function choice(o, k, list, d) {
    const v = o[k];
    if (v === undefined) return d;
    const s = String(v);
    if (!list.includes(s)) %rangeError(`value ${s} out of range for Intl options property ${k}`);
    return s;
}
function whole(o, k, low, high, d) {
    const v = o[k];
    if (v === undefined) return d;
    const n = Number(v);
    if (!(n >= low && n <= high)) %rangeError(`${k} value is out of range`);
    return Math.floor(n);
}

// ---- numbers ----

const SIGNS = { USD: "$", THB: "THB", EUR: "€", GBP: "£", JPY: "¥", CNY: "CN¥", KRW: "₩", INR: "₹", VND: "₫", AUD: "A$", CAD: "CA$", HKD: "HK$", TWD: "NT$", NZD: "NZ$", BRL: "R$", MXN: "MX$", PHP: "₱", ILS: "₪" };
const NARROW = { THB: "฿", CNY: "¥", AUD: "$", CAD: "$", HKD: "$", TWD: "$", NZD: "$", MXN: "$", RUB: "₽", LAK: "₭", KHR: "៛", TRY: "₺", UAH: "₴" };
const NAMES = {
    en: { THB: "Thai baht", USD: "US dollars", EUR: "euros", GBP: "British pounds", JPY: "Japanese yen", CNY: "Chinese yuan" },
    th: { THB: "บาทไทย", USD: "ดอลลาร์สหรัฐ", EUR: "ยูโร", GBP: "ปอนด์สเตอร์ลิง (สหราชอาณาจักร)", JPY: "เยนญี่ปุ่น", CNY: "หยวนจีน" },
};
const UNITS = { kilometer: ["km", "กม."], meter: ["m", "ม."], centimeter: ["cm", "ซม."], millimeter: ["mm", "มม."], kilogram: ["kg", "กก."], gram: ["g", "ก."], liter: ["L", "ล."], celsius: ["°C", "°C"], percent: ["%", "%"], byte: ["byte", "ไบต์"], kilobyte: ["kB", "กิโลไบต์"], megabyte: ["MB", "เมกะไบต์"], gigabyte: ["GB", "กิกะไบต์"], second: ["sec", "วิ"], minute: ["min", "นาที"], hour: ["hr", "ชม."], day: ["day", "วัน"], "kilometer-per-hour": ["km/h", "กม./ชม."] };

class NumberFormat {
    #l;
    #o;
    #format;
    constructor(l, opt) {
        const loc = (this.#l = locale(l));
        const o = options(opt);
        const style = choice(o, "style", ["decimal", "percent", "currency", "unit"], "decimal");
        const cur = o.currency === undefined ? undefined : String(o.currency).toUpperCase();
        if (style === "currency" && cur === undefined) %typeError("currency code is required with currency style");
        if (cur !== undefined && !/^[A-Z]{3}$/.test(cur)) %rangeError(`invalid currency code: ${o.currency}`);
        if (style === "unit" && o.unit === undefined) %typeError("unit is required with unit style");
        const notation = choice(o, "notation", ["standard", "scientific", "engineering", "compact"], "standard");
        const whole2 = ["JPY", "KRW", "VND"].includes(cur) ? 0 : 2;
        const [lo, hi] = style === "currency" ? [whole2, whole2] : style === "percent" || notation === "compact" ? [0, 0] : [0, 3];
        let least = whole(o, "minimumFractionDigits", 0, 100, undefined);
        let most = whole(o, "maximumFractionDigits", 0, 100, undefined);
        if (least !== undefined && most !== undefined && least > most) %rangeError("maximumFractionDigits value is out of range");
        this.#o = {
            style, notation,
            currency: cur,
            unit: o.unit,
            currencyDisplay: choice(o, "currencyDisplay", ["symbol", "narrowSymbol", "code", "name"], "symbol"),
            compactDisplay: choice(o, "compactDisplay", ["short", "long"], "short"),
            signDisplay: choice(o, "signDisplay", ["auto", "always", "never", "exceptZero", "negative"], "auto"),
            grouping: o.useGrouping === undefined ? true : o.useGrouping !== false && o.useGrouping !== "false",
            whole: whole(o, "minimumIntegerDigits", 1, 21, 1),
            least: least ?? Math.min(lo, most ?? lo),
            most: most ?? Math.max(hi, least ?? hi),
            auto: notation === "compact" && least === undefined && most === undefined,
            leastSig: whole(o, "minimumSignificantDigits", 1, 21, o.maximumSignificantDigits === undefined ? undefined : 1),
            mostSig: whole(o, "maximumSignificantDigits", 1, 21, o.minimumSignificantDigits === undefined ? undefined : 21),
        };
    }
    get format() {
        return (this.#format ??= (v) => this.#parts(v).map((p) => p.value).join(""));
    }
    formatToParts(v) {
        return this.#parts(v);
    }
    formatRange(a, b) {
        return `${this.format(a)} – ${this.format(b)}`;
    }
    resolvedOptions() {
        const o = this.#o;
        const r = { locale: this.#l.tag, numberingSystem: this.#l.nu, style: o.style };
        if (o.style === "currency") r.currency = o.currency;
        r.minimumIntegerDigits = o.whole;
        if (o.mostSig === undefined) [r.minimumFractionDigits, r.maximumFractionDigits] = [o.least, o.most];
        else [r.minimumSignificantDigits, r.maximumSignificantDigits] = [o.leastSig, o.mostSig];
        r.useGrouping = o.grouping ? "auto" : false;
        r.notation = o.notation;
        r.signDisplay = o.signDisplay;
        return r;
    }
    /// The digits of a positive number, zeros after the point cut where allowed.
    #text(v) {
        const o = this.#o;
        if (typeof v === "bigint") return v.toString() + (o.least ? "." + "0".repeat(o.least) : "");
        const sig = o.mostSig ?? (o.auto && v < 100 ? 2 : undefined);
        let s = h.fixed(v, o.most, sig);
        let keep = o.least;
        if (o.leastSig !== undefined) {
            const used = s.replace(/^0\.0*|\./g, "").length;
            keep = 0;
            if (used < o.leastSig) return s + (s.includes(".") ? "" : ".") + "0".repeat(o.leastSig - used);
            keep = Math.max(0, o.leastSig - s.split(".")[0].length);
        }
        if (s.includes(".")) {
            const point = s.indexOf(".");
            let end = s.length;
            while (end > point + 1 + keep && s[end - 1] === "0") end--;
            s = s.slice(0, end === point + 1 ? point : end);
        }
        return s;
    }
    #parts(x) {
        const o = this.#o, l = this.#l;
        let v = typeof x === "bigint" ? x : Number(x);
        const minus = v < 0 || Object.is(v, -0);
        if (minus) v = -v;
        const zero = v == 0;
        if (o.style === "percent") v = typeof v === "bigint" ? v * 100n : Number((v * 100).toPrecision(15));
        let after = "", exp;
        if (o.notation === "compact" && v >= 1000) {
            v = Number(v);
            let i = v >= 1e12 ? 0 : v >= 1e9 ? 1 : v >= 1e6 ? 2 : 3;
            let q = v / 10 ** (12 - 3 * i);
            if (i > 0 && +this.#text(q) >= 1000) q = v / 10 ** (12 - 3 * --i);
            v = q;
            after = o.compactDisplay === "long" ? l.t.scale[i] : "TBMK"[i];
        } else if ((o.notation === "scientific" || o.notation === "engineering") && v > 0 && v < Infinity) {
            exp = Math.floor(Math.log10(v));
            if (o.notation === "engineering") exp = Math.floor(exp / 3) * 3;
            v /= 10 ** exp;
        } else if (o.notation === "scientific") exp = 0;
        const out = [];
        const put = (type, value) => value !== "" && out.push({ type, value });
        const text = v !== v ? "NaN" : v === Infinity ? "∞" : this.#text(v);
        const none = !/[1-9∞]/.test(text);
        const sign = o.signDisplay;
        if (minus && sign !== "never" && v === v && !(none && (sign === "exceptZero" || sign === "negative")) && !(sign === "auto" && zero && !minus)) put("minusSign", "-");
        else if (!minus && (sign === "always" || (sign === "exceptZero" && !none && v === v))) put("plusSign", "+");
        let money;
        if (o.style === "currency") {
            const c = o.currency;
            money = o.currencyDisplay === "code" ? c : o.currencyDisplay === "narrowSymbol" ? (NARROW[c] ?? SIGNS[c] ?? c) : l.isTh && c === "THB" ? "฿" : l.isTh && c === "USD" ? "US$" : (SIGNS[c] ?? c);
            if (l.point === "," && o.currencyDisplay !== "name") money = l.lang === "de" && o.currencyDisplay === "symbol" ? (NARROW[c] ?? SIGNS[c] ?? c) : money;
            else if (o.currencyDisplay !== "name") {
                put("currency", money);
                if (/[A-Z]$/.test(money)) put("literal", NB);
                money = undefined;
            }
        }
        if (v !== v) put("nan", text);
        else if (v === Infinity) put("infinity", text);
        else {
            let [int, frac] = text.split(".");
            int = int.padStart(o.whole, "0");
            const groups = [];
            // Compact numbers and four digits in Spanish are not grouped.
            if (o.grouping && int.length > (o.notation === "compact" || l.lang === "es" ? 4 : 3)) {
                while (int.length > 3) {
                    groups.unshift(int.slice(-3));
                    int = int.slice(0, -3);
                }
            }
            put("integer", digits(int, l.nu));
            for (const g of groups) {
                put("group", l.group);
                put("integer", digits(g, l.nu));
            }
            if (frac) {
                put("decimal", l.point);
                put("fraction", digits(frac, l.nu));
            }
        }
        if (exp !== undefined) {
            put("exponentSeparator", "E");
            if (exp < 0) put("exponentMinusSign", "-");
            put("exponentInteger", String(Math.abs(exp)));
        }
        put("compact", after);
        if (o.style === "percent") {
            if (l.lang === "de" || l.lang === "fr") put("literal", NB);
            put("percentSign", "%");
        }
        if (o.style === "unit") {
            const u = UNITS[o.unit] ?? [o.unit, o.unit];
            const t = u[l.isTh ? 1 : 0];
            if (!/^[%°]/.test(t)) put("literal", " ");
            put("unit", t);
        }
        if (o.style === "currency" && money !== undefined) {
            put("literal", o.currencyDisplay === "name" ? " " : NB);
            put("currency", o.currencyDisplay === "name" ? (NAMES[l.isTh ? "th" : "en"][o.currency] ?? o.currency) : money);
        }
        return out;
    }
    static supportedLocalesOf(l) {
        return supported(l);
    }
}

// ---- dates ----

// Zones without summer time, in minutes; others are refused.
const ZONES = { UTC: 0, GMT: 0, "Etc/UTC": 0, "Etc/GMT": 0, "Asia/Bangkok": 420, "Asia/Ho_Chi_Minh": 420, "Asia/Jakarta": 420, "Asia/Vientiane": 420, "Asia/Phnom_Penh": 420, "Asia/Yangon": 390, "Asia/Singapore": 480, "Asia/Kuala_Lumpur": 480, "Asia/Shanghai": 480, "Asia/Hong_Kong": 480, "Asia/Taipei": 480, "Asia/Manila": 480, "Asia/Tokyo": 540, "Asia/Seoul": 540, "Asia/Kolkata": 330, "Asia/Calcutta": 330, "Asia/Dubai": 240, "Asia/Dhaka": 360, "Asia/Karachi": 300, "Asia/Kathmandu": 345, "Australia/Brisbane": 600, "Europe/Moscow": 180, "Africa/Nairobi": 180, "Africa/Lagos": 60, "America/Sao_Paulo": -180, "America/Phoenix": -420, "Pacific/Honolulu": -600 };
const ZONE_NAMES = { 0: ["Coordinated Universal Time", "เวลาสากลเชิงพิกัด"], 420: ["Indochina Time", "เวลาอินโดจีน"], 540: ["Japan Standard Time", "เวลามาตรฐานญี่ปุ่น"] };
function zone(z) {
    if (z === undefined) return undefined;
    z = String(z);
    const m = /^([+-])(\d\d):?(\d\d)$/.exec(z);
    if (m) return [z, (m[1] === "-" ? -1 : 1) * (m[2] * 60 + +m[3])];
    const k = Object.keys(ZONES).find((k) => k.toLowerCase() === z.toLowerCase());
    if (k === undefined) %rangeError(`invalid time zone specified: ${z}`);
    return [k, ZONES[k]];
}
function localZone() {
    const m = h.zone();
    return m === 0 ? "UTC" : m === 420 ? "Asia/Bangkok" : (Object.keys(ZONES).find((k) => ZONES[k] === m) ?? offset(m).slice(3));
}
const two = (n) => String(n).padStart(2, "0");
const offset = (m) => (m === 0 ? "GMT" : `GMT${m < 0 ? "-" : "+"}${two(Math.floor(Math.abs(m) / 60))}:${two(Math.abs(m) % 60)}`);
const shortOffset = (m) => (m === 0 ? "GMT" : `GMT${m < 0 ? "-" : "+"}${Math.floor(Math.abs(m) / 60)}${m % 60 ? ":" + two(Math.abs(m) % 60) : ""}`);
const DATE_KEYS = ["weekday", "year", "month", "day"], TIME_KEYS = ["dayPeriod", "hour", "minute", "second", "fractionalSecondDigits"];

class DateTimeFormat {
    #l;
    #o;
    #zone;
    #format;
    constructor(l, opt, need = "any", fill = "date") {
        const loc = (this.#l = locale(l));
        const src = options(opt);
        const o = { dateStyle: choice(src, "dateStyle", ["full", "long", "medium", "short"]), timeStyle: choice(src, "timeStyle", ["full", "long", "medium", "short"]) };
        for (const k of ["weekday", "era"]) o[k] = choice(src, k, ["narrow", "short", "long"]);
        o.year = choice(src, "year", ["2-digit", "numeric"]);
        o.month = choice(src, "month", ["2-digit", "numeric", "narrow", "short", "long"]);
        for (const k of ["day", "hour", "minute", "second"]) o[k] = choice(src, k, ["2-digit", "numeric"]);
        o.fractionalSecondDigits = whole(src, "fractionalSecondDigits", 1, 3);
        o.dayPeriod = choice(src, "dayPeriod", ["narrow", "short", "long"]);
        o.timeZoneName = choice(src, "timeZoneName", ["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"]);
        const calendar = src.calendar === undefined ? loc.ca : String(src.calendar);
        o.calendar = calendar === "gregorian" || calendar === "iso8601" ? "gregory" : calendar;
        loc.nu = src.numberingSystem ?? loc.nu;
        this.#zone = zone(src.timeZone);
        const style = o.dateStyle || o.timeStyle;
        const has = (keys) => keys.some((k) => o[k] !== undefined);
        if (style && (has(DATE_KEYS) || has(TIME_KEYS))) %typeError("can't set option when dateStyle or timeStyle is used");
        if (!style) {
            const asked = (need !== "time" && has(DATE_KEYS)) || (need !== "date" && has(TIME_KEYS));
            if (!asked && fill !== "time") o.year = o.month = o.day = "numeric";
            if (!asked && fill !== "date") o.hour = o.minute = o.second = "numeric";
        }
        const { dateStyle: d, timeStyle: t } = o;
        if (d) {
            if (d === "full") o.weekday = "long";
            // Thai full dates name the era; the short form has two digits of the year.
            o.era = undefined;
            o.eraWord = loc.isTh && (d === "full" || (d === "long" && o.calendar === "gregory"));
            o.year = d === "short" && loc.order !== "gb" && loc.order !== "iso" ? "2-digit" : "numeric";
            o.month = d === "short" ? "numeric" : d === "medium" ? "short" : "long";
            o.day = "numeric";
        }
        if (t) {
            o.hour = "numeric";
            o.minute = "2-digit";
            if (t !== "short") o.second = "2-digit";
            if (t === "full") o.timeZoneName = "long";
            if (t === "long") o.timeZoneName = "short";
        }
        const hc = src.hourCycle ?? loc.hc;
        o.h12 = src.hour12 !== undefined ? !!src.hour12 : hc !== undefined ? hc === "h12" || hc === "h11" : loc.order === "us";
        o.forced = src.hour12 !== undefined || hc !== undefined;
        this.#o = o;
    }
    get format() {
        return (this.#format ??= (d) => this.#parts(d).map((p) => p.value).join(""));
    }
    formatToParts(d) {
        return this.#parts(d);
    }
    formatRange(a, b) {
        const [x, y] = [this.format(a), this.format(b)];
        return x === y ? x : `${x} – ${y}`;
    }
    resolvedOptions() {
        const o = this.#o;
        const r = { locale: this.#l.tag, calendar: o.calendar, numberingSystem: this.#l.nu, timeZone: this.#zone?.[0] ?? localZone() };
        if (o.hour) {
            r.hourCycle = o.h12 ? "h12" : "h23";
            r.hour12 = o.h12;
        }
        for (const k of [...DATE_KEYS, ...TIME_KEYS, "timeZoneName", "dateStyle", "timeStyle"]) if (o[k] !== undefined) r[k] = o[k];
        return r;
    }
    #parts(d) {
        const o = this.#o, l = this.#l;
        const time = d === undefined ? Date.now() : Number(d);
        if (!(Math.abs(time) <= 8.64e15)) %rangeError("invalid time value");
        const minutes = this.#zone?.[1] ?? h.zone();
        const [y, mo, da, hr, mi, se, ms, wd] = h.parts(time, minutes);
        const out = [];
        const put = (type, value) => {
            const last = out[out.length - 1];
            if (type === "literal" && last?.type === "literal") last.value += value;
            else if (value !== "") out.push({ type, value: type === "literal" ? value : digits(String(value), l.nu) });
        };
        const num = (style, v) => (style === "2-digit" ? two(v % 100) : String(v));

        const named = o.month === "long" || o.month === "short" || o.month === "narrow";
        const date = [];
        const add = (type, value) => date.push([type, value]);
        const buddhist = o.calendar === "buddhist";
        const yv = o.year && num(o.year, buddhist ? y + 543 : y);
        const era = buddhist ? (l.isTh ? "พ.ศ." : "BE") : l.isTh ? "ค.ศ." : "AD";
        const month = o.month && (named ? (o.month === "long" ? l.t.months[mo] : o.month === "short" ? l.t.short[mo] : l.isTh ? l.t.short[mo] : l.t.months[mo][0]) : num(o.month, mo + 1));
        const day = o.day && num(o.day, da);
        const wday = o.weekday && (l.isTh ? (o.weekday === "long" ? "วัน" : "") + l.t.days[wd] : o.weekday === "long" ? l.t.days[wd] : l.t.days[wd].slice(0, o.weekday === "short" ? 3 : 1));
        const full = day && month && yv;
        if (wday) add("weekday", wday);
        if (l.order === "us" && !(buddhist && named)) {
            if (named) {
                if (wday) add("literal", day || month ? ", " : "");
                if (month) add("month", month);
                if (day) add("literal", " "), add("day", day);
                if (yv) add("literal", day ? ", " : " "), add("year", yv);
            } else {
                if (wday && (month || day || yv)) add("literal", month || yv ? ", " : " ");
                [["month", month], ["day", day], ["year", yv]].filter((p) => p[1]).forEach((p, i) => {
                    if (i) add("literal", "/");
                    add(...p);
                });
            }
        } else if (named) {
            const gb = l.order === "gb";
            if (wday) add("literal", l.isTh ? (o.weekday === "long" && day ? "ที่ " : " ") : gb && yv ? ", " : " ");
            if (day) add("day", day), add("literal", " ");
            if (month) add("month", month);
            if (yv) {
                add("literal", " ");
                if (o.eraWord) add("era", era), add("literal", " ");
                add("year", yv);
            }
        } else {
            if (wday && (month || day || yv)) add("literal", l.isTh ? " " : ", ");
            const iso = l.order === "iso" && yv;
            const pad = (v) => (v && ((iso || (l.order === "gb" && (full || (month && (day || yv))))) && v.length < 2) ? "0" + v : v);
            const list = iso ? [["year", yv], ["month", pad(month)], ["day", pad(day)]] : [["day", pad(day)], ["month", pad(month)], ["year", yv]];
            const sep = iso ? "-" : l.lang === "de" || l.lang === "ru" ? "." : "/";
            list.filter((p) => p[1]).forEach((p, i) => {
                if (i) add("literal", sep);
                if (p[0] === "year" && !i && l.isTh && buddhist) add("era", era), add("literal", " ");
                add(...p);
            });
        }
        if (o.era && yv) add("literal", " "), add("era", era);
        // German dates have no leading zeros.
        for (const [t, v] of date) put(t, l.lang === "de" && !named && (t === "day" || t === "month") && o[t] === "numeric" ? String(+v) : v);

        if (!o.hour && !o.minute && !o.second && !o.fractionalSecondDigits && !o.timeZoneName) return out;
        if (date.length) {
            const only = date.length === 1 && wday;
            const wordy = o.dateStyle ? o.dateStyle === "full" || o.dateStyle === "long" : o.month === "long";
            const join = only ? " " : wordy && !only ? (l.isTh ? " เวลา " : l.lang === "sv" ? " kl. " : l.t === en && l.order !== "iso" ? " at " : " ") : l.isTh || l.order === "iso" ? " " : ", ";
            put("literal", o.hour || o.minute || o.second ? join : l.isTh ? " " : ", ");
        }
        const words = l.isTh && o.hour && o.minute && o.second && (o.timeZoneName || o.timeStyle === "full" || o.timeStyle === "long");
        const items = [];
        if (o.hour) {
            const hv = o.h12 ? hr % 12 || 12 : hr;
            // Without a choice of cycle, 24 hour clocks show two digits.
            const pad = o.hour === "2-digit" || (!o.h12 && !words && (!o.forced || l.order === "us") && !(l.order === "gb" && o.timeZoneName && !o.timeStyle));
            items.push(["hour", pad ? two(hv) : String(hv)]);
        }
        if (o.minute) items.push(["minute", o.hour || o.second || o.minute === "2-digit" ? two(mi) : String(mi)]);
        if (o.second) items.push(["second", o.minute || o.second === "2-digit" ? two(se) : String(se)]);
        const W = { hour: " นาฬิกา ", minute: " นาที ", second: " วินาที" };
        items.forEach(([t, v], i) => {
            if (i && !words) put("literal", ":");
            put(t, v);
            if (t === "second" && o.fractionalSecondDigits) put("literal", "."), put("fractionalSecond", String(ms).padStart(3, "0").slice(0, o.fractionalSecondDigits));
            if (words) put("literal", W[t]);
        });
        if (o.hour && o.h12) put("literal", " "), put("dayPeriod", l.isTh ? (hr < 12 ? "ก่อนเที่ยง" : "หลังเที่ยง") : l.order === "gb" ? (hr < 12 ? "am" : "pm") : hr < 12 ? "AM" : "PM");
        if (o.timeZoneName) {
            if (items.length || date.length) put("literal", items.length ? " " : "");
            const n = o.timeZoneName, utc = minutes === 0;
            put("timeZoneName", n === "longOffset" ? offset(minutes) : n.startsWith("long") ? (ZONE_NAMES[minutes]?.[l.isTh ? 1 : 0] ?? offset(minutes)) : n === "shortOffset" ? shortOffset(minutes) : utc ? "UTC" : shortOffset(minutes));
        }
        return out;
    }
    static supportedLocalesOf(l) {
        return supported(l);
    }
}

// ---- the rest ----

class PluralRules {
    #l;
    #ordinal;
    constructor(l, o) {
        this.#l = locale(l);
        this.#ordinal = choice(options(o), "type", ["cardinal", "ordinal"], "cardinal") === "ordinal";
    }
    select(n) {
        n = Number(n);
        if (["th", "ja", "zh", "ko", "vi", "lo", "my", "id"].includes(this.#l.lang)) return "other";
        if (!this.#ordinal) return Math.abs(n) === 1 ? "one" : "other";
        const a = n % 10, b = n % 100;
        return a === 1 && b !== 11 ? "one" : a === 2 && b !== 12 ? "two" : a === 3 && b !== 13 ? "few" : "other";
    }
    resolvedOptions() {
        return { locale: this.#l.tag, type: this.#ordinal ? "ordinal" : "cardinal" };
    }
    static supportedLocalesOf(l) {
        return supported(l);
    }
}

class RelativeTimeFormat {
    #l;
    #auto;
    #n;
    constructor(l, o) {
        this.#l = locale(l);
        this.#auto = choice(options(o), "numeric", ["always", "auto"], "always") === "auto";
        this.#n = new NumberFormat(l);
    }
    format(v, unit) {
        const u = String(unit).replace(/s$/, ""), t = this.#l.t, n = Number(v);
        if (!(u in t.units)) %rangeError(`invalid unit argument for format() '${unit}'`);
        if (!Number.isFinite(n)) %rangeError("value need to be finite number for Intl.RelativeTimeFormat.prototype.format()");
        const near = this.#auto && t.near[u][n];
        if (near) return near;
        const a = Math.abs(n);
        const s = `${this.#n.format(a)} ${t.units[u]}${t === en && a !== 1 ? "s" : ""}`;
        return n < 0 || Object.is(n, -0) ? t.ago(s, u) : t.ahead(s, u);
    }
    formatToParts(v, unit) {
        return [{ type: "literal", value: this.format(v, unit) }];
    }
    resolvedOptions() {
        return { locale: this.#l.tag, style: "long", numeric: this.#auto ? "auto" : "always", numberingSystem: this.#l.nu };
    }
    static supportedLocalesOf(l) {
        return supported(l);
    }
}

class ListFormat {
    #l;
    #type;
    constructor(l, o) {
        this.#l = locale(l);
        this.#type = choice(options(o), "type", ["conjunction", "disjunction", "unit"], "conjunction");
    }
    format(list) {
        const v = [...list].map((s) => (typeof s === "string" ? s : %typeError("iterable yielded a value which is not a string")));
        const n = v.length, t = this.#type;
        if (n < 2) return v[0] ?? "";
        const head = v.slice(0, -1), last = v[n - 1];
        if (this.#l.isTh) {
            if (t === "disjunction") return `${head.join(", ")} หรือ ${last}`;
            return `${head.join(" ")}${t === "conjunction" && n === 2 ? "" : " "}และ${t === "unit" ? " " : ""}${last}`;
        }
        if (t === "unit") return v.join(", ");
        return `${head.join(", ")}${n > 2 ? "," : ""} ${t === "disjunction" ? "or" : "and"} ${last}`;
    }
    formatToParts(list) {
        return [{ type: "literal", value: this.format(list) }];
    }
    static supportedLocalesOf(l) {
        return supported(l);
    }
}

class Collator {
    #l;
    #numeric;
    #base;
    #compare;
    constructor(l, o) {
        o = options(o);
        this.#l = locale(l);
        this.#numeric = !!o.numeric;
        this.#base = o.sensitivity === "base" || o.sensitivity === "accent";
    }
    get compare() {
        return (this.#compare ??= (a, b) => {
            a = String(a);
            b = String(b);
            if (this.#base) [a, b] = [a.toLowerCase(), b.toLowerCase()];
            if (!this.#numeric) return h.compare(a, b);
            // The case of letters only matters between texts equal otherwise.
            const cut = (s) => s.toLowerCase().split(/(\d+)/);
            const x = cut(a), y = cut(b);
            for (let i = 0; i < Math.min(x.length, y.length); i++) {
                const c = i % 2 ? Math.sign(x[i] - y[i]) : h.compare(x[i], y[i]);
                if (c) return c;
            }
            return Math.sign(x.length - y.length) || h.compare(a, b);
        });
    }
    resolvedOptions() {
        return { locale: this.#l.tag, usage: "sort", sensitivity: this.#base ? "base" : "variant", numeric: this.#numeric, collation: "default" };
    }
    static supportedLocalesOf(l) {
        return supported(l);
    }
}

const Intl = {};
const list = { Collator, DateTimeFormat, ListFormat, NumberFormat, PluralRules, RelativeTimeFormat };
for (const [n, C] of Object.entries(list)) {
    // These may be called without `new`, too.
    const f = n === "NumberFormat" || n === "DateTimeFormat" || n === "Collator" ? new Proxy(C, { apply: (c, t, a) => new C(a[0], a[1]) }) : C;
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: `Intl.${n}`, configurable: true });
    Object.defineProperty(C.prototype, "constructor", { value: f, writable: true, configurable: true });
    Object.defineProperty(Intl, n, { value: f, writable: true, configurable: true });
}
Object.defineProperty(Intl, "getCanonicalLocales", { value: (l) => [...new Set(tags(l))], writable: true, configurable: true });
Object.defineProperty(Intl, Symbol.toStringTag, { value: "Intl", configurable: true });

const date = (need, fill) => (v, l, o) => (v === v ? new DateTimeFormat(l, o, need, fill).format(v) : "Invalid Date");
return { Intl, date: date("any", "all"), day: date("date", "date"), time: date("time", "time"), number: (v, l, o) => new NumberFormat(l, o).format(v) };
})
