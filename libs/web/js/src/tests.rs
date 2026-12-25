//! Language and library tests, and the limits that keep hostile scripts in check.

use std::rc::Rc;
use std::string::String;
use std::vec::Vec;

use crate::*;

/// Run `src` and give the result as `String(result)`, or "!" and the error.
fn run(src: &str) -> String {
    let mut it = Interp::new();
    it.now_ms = 1_700_000_000_000.0;
    match it.run(src) {
        Ok(v) => it.to_display_string(&v),
        Err(e) => format!("!{}", it.describe_error(&e)),
    }
}

fn check(cases: &[(&str, &str)]) {
    let mut bad = Vec::new();
    for (src, want) in cases {
        let got = run(src);
        if got != *want {
            bad.push(format!("{src}\n    got  {got}\n    want {want}"));
        }
    }
    assert!(bad.is_empty(), "{} failures:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn expressions_and_operators() {
    check(&[
        ("1 + 2 * 3", "7"),
        ("(1 + 2) * 3", "9"),
        ("2 ** 3 ** 2", "512"),
        ("7 % 3 + -7 % 3", "0"),
        ("'a' + 1 + 2", "a12"),
        ("1 + 2 + 'a'", "3a"),
        ("'3' * '4'", "12"),
        ("1 / 0", "Infinity"),
        ("0 / 0", "NaN"),
        ("0.1 + 0.2", "0.30000000000000004"),
        ("5 & 3 | 8 ^ 1", "9"),
        ("-1 >>> 28", "15"),
        ("1 << 31", "-2147483648"),
        ("~5", "-6"),
        ("null == undefined", "true"),
        ("null === undefined", "false"),
        ("'1' == 1", "true"),
        ("0 == ''", "true"),
        ("NaN == NaN", "false"),
        ("[1] == 1", "true"),
        ("'b' > 'a'", "true"),
        ("'10' < '9'", "true"),
        ("10 < 9", "false"),
        ("typeof null + typeof 1 + typeof '' + typeof {} + typeof function(){} + typeof undefinedName", "objectnumberstringobjectfunctionundefined"),
        ("void 0", "undefined"),
        ("null ?? 'd'", "d"),
        ("0 ?? 'd'", "0"),
        ("0 || 'd'", "d"),
        ("1 && 2", "2"),
        ("let a = {b: null}; a?.b?.c", "undefined"),
        ("let a; a?.b.c.d", "undefined"),
        ("let o = {f() { return 4 }}; o.f?.() + (o.g?.() ?? 1)", "5"),
        ("let x = 1; x += 2; x *= 3; x **= 2; x", "81"),
        ("let x = null; x ??= 5; x ||= 7; x &&= 9; x", "9"),
        ("let i = 0; [i++, i++, ++i, i--, i]", "0,1,3,3,2"),
        ("let o = {n: 1}; o.n++; o['n'] += 10; o.n", "12"),
        ("1, 2, 3", "3"),
        ("true ? 'y' : 'n'", "y"),
        ("'x' in {x: 1}", "true"),
        ("[] instanceof Array && !({} instanceof Array)", "true"),
        ("delete ({a: 1}).a", "true"),
    ]);
}

#[test]
fn statements_and_scope() {
    check(&[
        ("var s = 0; for (var i = 0; i < 10; i++) { if (i == 5) continue; if (i == 8) break; s += i } s", "23"),
        ("let n = 0; while (n < 5) n++; n", "5"),
        ("let n = 0; do { n += 2 } while (n < 7); n", "8"),
        ("let r = []; for (const k in {a: 1, b: 2}) r.push(k); r.join()", "a,b"),
        ("let r = 0; for (const v of [1, 2, 3]) r += v; r", "6"),
        ("let r = ''; for (const c of 'ไทย') r = c + r; r", "ยทไ"),
        ("outer: for (let i = 0; i < 3; i++) { for (let j = 0; j < 3; j++) { if (j == 1) continue outer; if (i == 2) break outer; } } 'ok'", "ok"),
        ("let fs = []; for (let i = 0; i < 3; i++) fs.push(() => i); fs.map(f => f()).join()", "0,1,2"),
        ("let fs = []; for (var i = 0; i < 3; i++) fs.push(() => i); fs.map(f => f()).join()", "3,3,3"),
        (
            "function f(x) { switch (x) { case 1: return 'one'; case 2: case 3: return 'few'; default: return 'many' } } [f(1), f(3), f(9)].join()",
            "one,few,many",
        ),
        ("let s = ''; switch (2) { case 1: s += 'a'; case 2: s += 'b'; case 3: s += 'c'; break; case 4: s += 'd' } s", "bc"),
        ("let x = 1; { let x = 2; } x", "1"),
        ("function f() { return v; var v = 3; } f()", "undefined"),
        ("f(); function f() { return 'hoisted' } f()", "hoisted"),
        ("try { x } catch (e) { e.name }", "ReferenceError"),
        ("try { let y = y + 1 } catch (e) { e.name }", "ReferenceError"),
        ("const c = 1; try { c = 2 } catch (e) { e.message }", "assignment to constant variable 'c'"),
        ("let log = []; try { try { throw 1 } finally { log.push('f') } } catch (e) { log.push(e) } log.join()", "f,1"),
        ("function f() { try { return 'try' } finally { 'cleanup' } } f()", "try"),
        ("function f() { try { throw 1 } catch { return 'caught' } } f()", "caught"),
        ("undeclared = 5; globalThis.undeclared", "5"),
        ("var g = 1; window.g", "1"),
    ]);
}

#[test]
fn functions_closures_this() {
    check(&[
        ("function add(a, b = 10, ...rest) { return a + b + rest.length } [add(1), add(1, 2), add(1, 2, 3, 4)].join()", "11,3,5"),
        ("const counter = (() => { let c = 0; return () => ++c })(); counter(); counter(); counter()", "3"),
        ("function f() { return arguments.length + arguments[0] } f(5, 6)", "7"),
        ("const o = { v: 7, get() { return this.v }, arrow: () => typeof this }; [o.get(), o.arrow()].join()", "7,object"),
        ("function F(x) { this.x = x } F.prototype.dbl = function () { return this.x * 2 }; new F(21).dbl()", "42"),
        ("function f() { return this } f() === globalThis", "true"),
        ("function f() { 'use strict'; return this } f() === undefined", "true"),
        ("const o = {x: 3}; function f(a) { return this.x + a } [f.call(o, 1), f.apply(o, [2]), f.bind(o, 3)()].join()", "4,5,6"),
        ("const fact = n => n <= 1 ? 1 : n * fact(n - 1); fact(10)", "3628800"),
        ("(function named() { return typeof named })()", "function"),
        ("const f = function () {}; f.name", "f"),
        ("const o = { m() {} }; o.m.name", "m"),
        ("function f(a, b) {} f.length", "2"),
        ("let f = (x, y) => ({x, y}); f(1, 2).y", "2"),
        ("[1, 2, 3].map(x => x * 2).filter(x => x > 2).reduce((a, b) => a + b, 0)", "10"),
    ]);
}

#[test]
fn classes() {
    check(&[
        ("class A { constructor(x) { this.x = x } get double() { return this.x * 2 } static make() { return new A(5) } } A.make().double", "10"),
        ("class A { hi() { return 'A' } } class B extends A { hi() { return 'B' + super.hi() } } new B().hi()", "BA"),
        ("class A { constructor(n) { this.n = n } } class B extends A { constructor() { super(3); this.m = this.n + 1 } } new B().m", "4"),
        ("class A { constructor(n) { this.n = n } } class B extends A {} new B(9).n", "9"),
        ("class P { x = 1; y = this.x + 1; static s = 'st' } [new P().y, P.s].join()", "2,st"),
        ("class A { f = 'a' } class B extends A { g = this.f + 'b' } new B().g", "ab"),
        ("class A {} try { A() } catch (e) { e.name }", "TypeError"),
        ("class B extends Object { constructor() { this.x = 1 } } try { new B() } catch (e) { e.name }", "ReferenceError"),
        (
            "class MyErr extends Error { constructor(m) { super(m); this.name = 'MyErr' } } try { throw new MyErr('boom') } catch (e) { [e instanceof MyErr, e instanceof Error, e.message, String(e)].join() }",
            "true,true,boom,MyErr: boom",
        ),
        ("class C { set v(x) { this._v = x * 10 } get v() { return this._v } } const c = new C(); c.v = 2; c.v", "20"),
        ("class A { static who() { return 'A' } } class B extends A {} B.who()", "A"),
        ("class Point { constructor(x, y) { Object.assign(this, {x, y}) } toString() { return `(${this.x}, ${this.y})` } } `${new Point(1, 2)}`", "(1, 2)"),
    ]);
}

#[test]
fn destructuring_spread_templates() {
    check(&[
        ("const [a, , b = 5, ...r] = [1, 2, undefined, 4, 5]; [a, b, r].join('|')", "1|5|4,5"),
        ("const {x, y: {z = 3} = {}, ...rest} = {x: 1, p: 2, q: 3}; [x, z, Object.keys(rest)].join('|')", "1|3|p,q"),
        ("let a = 1, b = 2; [a, b] = [b, a]; [a, b].join()", "2,1"),
        ("function f({name, age = 30} = {}) { return name + age } [f({name: 'n'}), f()].join()", "n30,NaN"),
        ("const o = {...{a: 1, b: 2}, b: 3}; JSON.stringify(o)", "{\"a\":1,\"b\":3}"),
        ("Math.max(...[1, 9, 3])", "9"),
        ("[...'ab', ...[1, 2]].length", "4"),
        ("`a${1 + 1}b${`n${'x'}`}c`", "a2bnxc"),
        ("`line1\nline2`.split('\\n').length", "2"),
        ("for (const [k, v] of Object.entries({a: 1})) k + v", "a1"),
        ("for (const [k, v] of new Map([['m', 2]])) k + v", "m2"),
    ]);
}

#[test]
fn strings() {
    check(&[
        ("'Hello'.toUpperCase() + 'ABC'.toLowerCase()", "HELLOabc"),
        ("'abcdef'.slice(1, -2) + '|' + 'abcdef'.substring(4, 1) + '|' + 'abcdef'.substr(-3, 2)", "bcd|bcd|de"),
        ("'  pad  '.trim() + '|' + 'x'.padStart(3, '-') + '|' + 'x'.padEnd(4, 'ab')", "pad|--x|xaba"),
        ("'a,b,,c'.split(',').length + ' ' + 'abc'.split('').join('-')", "4 a-b-c"),
        ("'a1b22c333'.split(/\\d+/).join('|')", "a|b|c|"),
        ("'hello world'.replace('o', '0') + '|' + 'hello world'.replaceAll('o', '0')", "hell0 world|hell0 w0rld"),
        ("'John Smith'.replace(/(\\w+)\\s(\\w+)/, '$2, $1')", "Smith, John"),
        ("'aaa'.replace(/a/g, (m, i) => i)", "012"),
        ("'2024-05-06'.replace(/(?<y>\\d+)-(?<m>\\d+)-(?<d>\\d+)/, '$<d>/$<m>/$<y>')", "06/05/2024"),
        ("'x'.repeat(3) + 'abc'.at(-1) + 'abc'.charAt(1) + 'abc'.charCodeAt(0)", "xxxcb97"),
        ("'abcabc'.indexOf('c') + ',' + 'abcabc'.lastIndexOf('c') + ',' + 'abc'.indexOf('z')", "2,5,-1"),
        ("'Hello'.includes('ell') && 'Hello'.startsWith('He') && 'Hello'.endsWith('lo')", "true"),
        ("'😀a'.length + ',' + [...'😀a'].length + ',' + '😀'.codePointAt(0)", "3,2,128512"),
        ("String.fromCharCode(72, 105) + String.fromCodePoint(0x0e01)", "Hiก"),
        ("'The Quick fox'.match(/[A-Z]/g).join()", "T,Q"),
        ("'abc'.match(/b(c)/).index + ',' + 'abc'.match(/b(c)/)[1]", "1,c"),
        ("'abc'.match(/z/)", "null"),
        ("'a-b_c'.search(/[_-]/)", "1"),
        ("'b'.localeCompare('a')", "1"),
        ("'ภาษาไทย'.length", "7"),
    ]);
}

#[test]
fn numbers_math() {
    check(&[
        ("(1234.5678).toFixed(2) + ' ' + (0.000001234).toPrecision(2) + ' ' + (255).toString(16) + ' ' + (255).toString(2)", "1234.57 0.0000012 ff 11111111"),
        ("(1234567.891).toLocaleString()", "1,234,567.891"),
        ("parseInt('42px') + parseInt('0x1F') + parseInt('101', 2) + parseFloat('3.5e1abc')", "113"),
        ("[parseInt('abc'), parseFloat('.'), Number(''), Number('12px'), Number(' 12 '), Number(null), Number(undefined)].join()", "NaN,NaN,0,NaN,12,0,NaN"),
        ("Number.isInteger(5.0) && !Number.isInteger(5.5) && Number.isSafeInteger(2 ** 53 - 1) && !Number.isSafeInteger(2 ** 53)", "true"),
        ("[Math.floor(-1.5), Math.ceil(1.2), Math.round(2.5), Math.round(-2.5), Math.trunc(-1.7), Math.sign(-3)].join()", "-2,2,3,-2,-1,-1"),
        ("[Math.max(), Math.min(), Math.max(1, NaN)].join()", "-Infinity,Infinity,NaN"),
        ("Math.abs(Math.sin(Math.PI)) < 1e-15 && Math.abs(Math.sqrt(2) - Math.SQRT2) < 1e-15", "true"),
        ("Math.hypot(3, 4) + Math.cbrt(27) + Math.log2(8) + Math.pow(2, 10)", "1035"),
        ("let r = Math.random(); r >= 0 && r < 1", "true"),
        ("1e21 + ' ' + 1e-7 + ' ' + 123e-20 + ' ' + -0", "1e+21 1e-7 1.23e-18 0"),
        ("0.1 * 3", "0.30000000000000004"),
        ("Math.imul(0xffffffff, 5)", "-5"),
    ]);
}

#[test]
fn arrays_objects_json() {
    check(&[
        ("const a = [3, 1, 10, 2]; a.sort(); a.join()", "1,10,2,3"),
        ("[3, 1, 10, 2].sort((x, y) => x - y).join()", "1,2,3,10"),
        ("[{n: 'b', k: 1}, {n: 'a', k: 1}, {n: 'c', k: 0}].sort((x, y) => x.k - y.k).map(o => o.n).join('')", "cba"),
        ("const a = [1, 2, 3, 4, 5]; const r = a.splice(1, 2, 'x'); a.join() + '|' + r.join()", "1,x,4,5|2,3"),
        ("[1, [2, [3, [4]]]].flat(2).join()", "1,2,3,4"),
        ("[1, 2, 3].includes(2) && [NaN].includes(NaN) && [NaN].indexOf(NaN) == -1", "true"),
        ("Array.from({length: 3}, (_, i) => i * i).join()", "0,1,4"),
        ("Array.from('abc').reverse().join('')", "cba"),
        ("Array(3).fill(7).join()", "7,7,7"),
        ("const a = []; a[5] = 1; a.length", "6"),
        ("const a = [1, 2, 3]; a.length = 1; a.join()", "1"),
        ("[1, 2, 3].findLast(x => x < 3) + [1, 2, 3].findIndex(x => x == 3)", "4"),
        ("[[1, 'a'], [2, 'b']].map(([n, s]) => s + n).join()", "a1,b2"),
        ("Object.entries({a: 1, b: 2}).map(e => e.join('=')).join('&')", "a=1&b=2"),
        ("Object.keys({b: 1, 2: 0, a: 1, 1: 0}).join()", "1,2,b,a"),
        ("const o = Object.freeze({x: 1}); o.x = 2; o.y = 3; JSON.stringify(o)", "{\"x\":1}"),
        ("const o = {}; Object.defineProperty(o, 'v', {get() { return 42 }}); o.v", "42"),
        ("const o = Object.create({inherited: 1}); o.own = 2; [o.inherited, o.hasOwnProperty('inherited'), Object.keys(o)].join()", "1,false,own"),
        ("JSON.stringify({a: [1, 'two', true, null, undefined], b: {c: 1.5}, f() {}, u: undefined})", "{\"a\":[1,\"two\",true,null,null],\"b\":{\"c\":1.5}}"),
        ("JSON.stringify({a: 1, b: [1, 2]}, null, 2)", "{\n  \"a\": 1,\n  \"b\": [\n    1,\n    2\n  ]\n}"),
        ("JSON.stringify('ไทย\\n\"')", "\"ไทย\\n\\\"\""),
        (
            "const v = JSON.parse('{\"a\": [1, 2.5, -3e2, \"x\\\\u0041\", true, null], \"b\": {}}'); [v.a.join(), typeof v.b].join('|')",
            "1,2.5,-300,xA,true,|object",
        ),
        ("JSON.stringify(JSON.parse('\"\\\\ud83d\\\\ude00\"'))", "\"😀\""),
        ("const m = new Map(); m.set('a', 1).set(NaN, 2); [m.get('a'), m.get(NaN), m.size, m.has('z')].join()", "1,2,2,false"),
        ("const s = new Set([1, 2, 2, 3]); s.add(1); [s.size, [...s].join('')].join()", "3,123"),
        ("Object.prototype.toString.call([]) + Object.prototype.toString.call(null)", "[object Array][object Null]"),
        ("String([1, [2, 3]]) + String({})", "1,2,3[object Object]"),
        ("({ valueOf() { return 5 } }) * 2", "10"),
    ]);
}

#[test]
fn dates_regexps_promises() {
    check(&[
        ("new Date(0).toISOString()", "1970-01-01T00:00:00.000Z"),
        ("new Date(Date.UTC(2024, 1, 29, 12, 30)).toISOString()", "2024-02-29T12:30:00.000Z"),
        ("const d = new Date('2023-07-04T10:20:30Z'); [d.getFullYear(), d.getMonth(), d.getDate(), d.getDay(), d.getHours()].join()", "2023,6,4,2,10"),
        ("Date.parse('2000-01-01') === 946684800000 && isNaN(Date.parse('not a date'))", "true"),
        ("Date.now() === 1700000000000", "true"),
        ("new Date(NaN).getTime()", "NaN"),
        ("JSON.stringify({d: new Date(0)})", "{\"d\":\"1970-01-01T00:00:00.000Z\"}"),
        (
            "const re = /(\\d+)/g; const s = 'a1b22'; const out = []; let m; while ((m = re.exec(s)) !== null) out.push(m[1] + '@' + m.index); out.join()",
            "1@1,22@3",
        ),
        ("/^[\\w.]+@\\w+\\.\\w+$/.test('a.b@c.de') && !/^\\d+$/.test('12a')", "true"),
        ("new RegExp('a+', 'i').test('xAAy') + ',' + /x/gi.flags + ',' + String(/a\\/b/)", "true,gi,/a\\/b/"),
        ("let log = []; Promise.resolve(1).then(v => log.push('then' + v)); log.push('sync'); log.join()", "sync"),
        ("var out = []; Promise.resolve(2).then(v => v * 2).then(v => out.push(v)); 0", "0"),
        ("var r; new Promise((res, rej) => rej(new Error('no'))).catch(e => r = e.message); 'x'", "x"),
        ("async function f() { return 5 } typeof f", "function"),
    ]);
    // Reactions run after the script (microtasks).
    let mut it = Interp::new();
    it.run("var out = []; Promise.resolve(2).then(v => v * 2).then(v => out.push(v)); Promise.all([1, Promise.resolve(2)]).then(a => out.push(a.join('+'))); Promise.reject(new Error('e')).finally(() => out.push('fin')).catch(e => out.push(e.message))").unwrap();
    let v = it.run("out.join()").unwrap();
    // As in browsers: the finally callback runs on the first tick, before the
    // reactions the first tick queues.
    assert_eq!(it.to_display_string(&v), "fin,4,1+2,e");
}

#[test]
fn timers_console_and_host_calls() {
    let mut it = Interp::new();
    it.now_ms = 1000.0;
    it.run("var seen = []; setTimeout((x) => seen.push('t' + x), 50, 'a'); const iv = setInterval(() => { seen.push('i'); if (seen.length > 3) clearInterval(iv) }, 10); const gone = setTimeout(() => seen.push('never'), 5); clearTimeout(gone); console.log('hi', {a: 1}, [1, 'x'])").unwrap();
    assert_eq!(it.console, ["hi { a: 1 } [ 1, \"x\" ]"]);
    for t in (1010..=1100).step_by(10) {
        it.run_timers(t as f64, 10);
    }
    let v = it.run("seen.join()").unwrap();
    assert_eq!(it.to_display_string(&v), "i,i,i,i,ta");
    assert!(it.timers.is_empty(), "{} timers left", it.timers.len());
    // An error in a timer goes to the console; others still run.
    it.run("setTimeout(() => { throw new TypeError('bad') }, 0); setTimeout(() => console.log('after'), 0)").unwrap();
    it.run_timers(2000.0, 10);
    assert!(it.console.iter().any(|l| l.contains("TypeError: bad")), "{:?}", it.console);
    assert!(it.console.iter().any(|l| l == "after"));
    // Strings are not run as code.
    assert!(it.run("setTimeout('alert(1)', 0)").is_err());
}

#[test]
fn syntax_and_runtime_errors() {
    check(&[
        ("let x =", "!SyntaxError: unexpected end of input"),
        ("1 +", "!SyntaxError: unexpected end of input"),
        ("let x = ;", "!SyntaxError: unexpected ';' at 8"),
        ("return 1", "!SyntaxError: return outside a function"),
        ("const z;", "!SyntaxError: const without a value"),
        ("a b", "!SyntaxError: unexpected 'b' at 2"),
        ("null.x", "!TypeError: cannot read properties of null (reading 'x')"),
        ("undefined.x = 1", "!TypeError: cannot set properties of undefined (setting 'x')"),
        ("let o = {}; o.f()", "!TypeError: o.f is not a function"),
        ("nope()", "!ReferenceError: nope is not defined"),
        ("new (() => 1)()", "!TypeError: not a constructor"),
        ("[].reduce((a, b) => a)", "!TypeError: reduce of empty array with no initial value"),
        ("JSON.parse('{bad}')", "!SyntaxError: unexpected token in JSON at position 1"),
        ("JSON.parse('[1,]')", "!SyntaxError: unexpected token in JSON at position 3"),
        ("const a = {}; a.self = a; JSON.stringify(a)", "!TypeError: converting circular structure to JSON"),
        ("new Array(-1)", "!RangeError: invalid array length"),
        ("'x'.repeat(-1)", "!RangeError: invalid count value"),
        ("(1).toFixed(101)", "!RangeError: toFixed() digits argument must be between 0 and 100"),
        ("new RegExp('(')", "!SyntaxError: invalid regular expression /(/: unterminated group"),
        ("throw 'plain'", "!plain"),
        ("decodeURIComponent('%E0%A4%A')", "!URIError: URI malformed"),
        ("Object.setPrototypeOf(Object.prototype, {})", "!TypeError: cyclic prototype chain"),
        ("const p = {}; const c = Object.create(p); try { Object.setPrototypeOf(p, c) } catch (e) { e.message }", "cyclic prototype chain"),
    ]);
}

#[test]
fn automatic_semicolons() {
    check(&[
        ("let a = 1\nlet b = 2\na + b", "3"),
        ("function f() { return\n 5 } f()", "undefined"),
        ("let i = 1\ni\n++\ni\ni", "2"),
        ("let x = 1\n;[1, 2].length", "2"),
        ("let s = 'a'\n// comment\n/* block\n */ s", "a"),
    ]);
}

#[test]
fn a_search_goes_on_from_its_place() {
    check(&[
        (
            "const a = new Uint8Array([1, 2, 1, 255]); [a.indexOf(1), a.indexOf(1, 1), a.indexOf(1, -3), a.indexOf(1, 3), a.indexOf(-1), a.indexOf(1.5), a.indexOf('1'), a.indexOf(255), a.includes(2), a.includes(2, 2)].join()",
            "0,2,2,-1,-1,-1,-1,3,true,false",
        ),
        ("const a = new Uint8Array([9, 9, 1, 9]).subarray(1, 3); [a.indexOf(9), a.indexOf(9, 1), a.indexOf(1), a.includes(9, 9)].join()", "0,-1,1,false"),
        (
            "const a = new Float32Array([NaN, 0.5, 0]); [a.indexOf(NaN), a.includes(NaN), a.indexOf(0.5), a.indexOf(-0), new BigInt64Array([1n, 2n]).indexOf(2n)].join()",
            "-1,true,1,2,1",
        ),
        (
            "const a = [1, , 2, 1]; [a.indexOf(1, 1), a.indexOf(undefined), a.indexOf(2, -2), a.indexOf(1, 9), a.indexOf(1, { valueOf() { a.length = 0; return 0 } })].join()",
            "3,-1,2,-1,-1",
        ),
    ]);
    // Many short lines in a large piece, as a stream brings them.
    for make in ["new Uint8Array(400000)", "Array(400000).fill(0)"] {
        let mut it = Interp::new();
        it.step_limit = 5_000_000;
        let r = it.run(&alloc::format!(
            "const a = {make}; for (let i = 19; i < a.length; i += 20) a[i] = 10; let n = 0; for (let i = -1; (i = a.indexOf(10, i + 1)) >= 0;) n++; n"
        ));
        assert_eq!(r.ok().map(|v| it.to_display_string(&v)).as_deref(), Some("20000"), "{make}");
    }
}

#[test]
fn hostile_scripts_are_stopped() {
    // Infinite loop: stopped by the step budget, not catchable.
    let mut it = Interp::new();
    it.step_limit = 2_000_000;
    let t = std::time::Instant::now();
    let r = it.run("try { while (true) {} } catch (e) { 'caught' }");
    assert!(matches!(&r, Err(Value::Str(s)) if &**s == "script took too long"), "{r:?}");
    assert!(t.elapsed().as_secs() < 30);
    // The interpreter is usable afterwards.
    it.steps = 0;
    assert_eq!(it.run("1 + 1").ok().map(|v| it.to_display_string(&v)), Some(String::from("2")));

    // Runaway recursion: a catchable RangeError, within an 8 MiB stack (Ochre's main thread).
    let h = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| {
            let mut it = Interp::new();
            let r = it.run("function f(n) { return f(n + 1) + 1 } try { f(0) } catch (e) { e.name + ': ' + e.message }");
            r.ok().map(|v| it.to_display_string(&v))
        })
        .unwrap();
    assert_eq!(h.join().unwrap(), Some(String::from("RangeError: maximum call stack size exceeded")));
    // Deep recursion through methods, getters, constructors and callbacks also stays in the stack.
    let h = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| {
            let mut it = Interp::new();
            let srcs = [
                "const o = { get x() { return this.x } }; try { o.x } catch (e) { e.name }",
                "class A { constructor() { new A() } } try { new A() } catch (e) { e.name }",
                "function g(n) { return [n].map(x => g(x + 1)) } try { g(0) } catch (e) { e.name }",
                "const o = { toString() { return '' + this } }; try { '' + o } catch (e) { e.name }",
                "function h(n) { return JSON.parse('1', () => h(n + 1)) } try { h(0) } catch (e) { e.name }",
            ];
            srcs.iter().map(|s| it.run(s).map(|v| it.to_display_string(&v)).unwrap_or_else(|e| it.describe_error(&e))).collect::<Vec<_>>()
        })
        .unwrap();
    let got = h.join().unwrap();
    assert!(got.iter().all(|g| g == "RangeError" || g == "1" || g.starts_with("RangeError")), "{got:?}");

    // Deeply nested source is refused by the parser, not overflowing the stack.
    let h = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| {
            let mut it = Interp::new();
            let a = it.run(&format!("{}1{}", "(".repeat(5000), ")".repeat(5000))).is_err();
            let b = it.run(&format!("{}{}", "[".repeat(5000), "]".repeat(5000))).is_err();
            let c = it.run(&format!("{}x{}", "{".repeat(5000), "}".repeat(5000))).is_err();
            let d = it.run(&format!("x = {}1", "-".repeat(5000))).is_err();
            let e = it.run(&"`${".repeat(500).to_string()).is_err();
            let f = it.run(&format!("1{}", " + 1".repeat(20_000))).is_ok();
            (a, b, c, d, e, f)
        })
        .unwrap();
    assert_eq!(h.join().unwrap(), (true, true, true, true, true, true));

    // Memory: huge strings and arrays are refused.
    check(&[
        ("let s = 'x'; try { while (true) s += s } catch (e) { e.name }", "RangeError"),
        ("try { new Array(1e9) } catch (e) { e.name }", "RangeError"),
        // As in browsers an array inside itself is empty text.
        ("let a = [1]; a.push(a); String(a)", "1,"),
        ("const a = []; a[7e6] = 1; a[1e10] = 2; [a.length, a[7e6], a[1e10]].join()", "7000001,1,2"),
        ("try { 'ab'.padStart(1e9) } catch (e) { e.name }", "RangeError"),
    ]);
    let mut it = Interp::new();
    it.step_limit = 50_000_000;
    let r = it.run("const keep = []; while (true) keep.push({})");
    assert!(matches!(&r, Err(Value::Str(s)) if s.contains("too many objects") || s.contains("too long")), "{r:?}");

    // Catastrophic regular expressions give up instead of hanging.
    let mut it = Interp::new();
    let t = std::time::Instant::now();
    let r = it.run("/(a+)+$/.test('a'.repeat(30) + 'b')");
    assert!(r.is_ok());
    assert!(t.elapsed().as_secs() < 20);

    // Too many timers and promise reactions are bounded.
    check(&[("try { for (;;) setTimeout(() => 0, 1000) } catch (e) { e.name }", "RangeError")]);
    let mut it = Interp::new();
    it.run("function loop() { Promise.resolve().then(loop) } loop()").unwrap();
    assert!(it.console.iter().any(|l| l.contains("too many promise reactions")));
}

#[test]
fn garbage_is_collected() {
    let mut it = Interp::new();
    let base = it.live_objects();
    it.run("for (let i = 0; i < 20000; i++) { const tmp = {a: [i], b: {c: i}} } var kept = {v: [1, 2, 3]}").unwrap();
    assert!(it.live_objects() > base + 20_000);
    it.collect();
    assert!(it.live_objects() < base + 200, "{} live after collection (started with {base})", it.live_objects());
    // What is reachable survives and still works.
    let v = it.run("kept.v.join() + typeof Math.max + [1, 2].map(x => x + 1)").unwrap();
    assert_eq!(it.to_display_string(&v), "1,2,3function2,3");
    // Roots held by the embedding program survive too.
    let f = it.run("(() => { const secret = {n: 7}; return () => secret.n })()").unwrap();
    it.roots.push(f.clone());
    it.collect();
    let r = it.call_from_host(&f, Value::Undefined, std::vec::Vec::new()).unwrap();
    assert_eq!(it.to_display_string(&r), "7");
}

#[test]
fn realistic_page_script() {
    // The kind of code pages run: a tiny model/view with string building.
    let src = r#"
        const todos = [{title: 'ซื้อนม', done: false}, {title: 'Write tests', done: true}];
        class View {
            #unused = 0;
            constructor(items) { this.items = items }
            render() {
                return '<ul>' + this.items.map(({title, done}, i) =>
                    `<li class="${done ? 'done' : ''}" data-i="${i}">${title.replace(/</g, '&lt;')}</li>`).join('') + '</ul>';
            }
            get remaining() { return this.items.filter(t => !t.done).length }
        }
        const v = new View(todos);
        const counts = todos.reduce((acc, t) => ({...acc, [t.done ? 'done' : 'open']: (acc[t.done ? 'done' : 'open'] ?? 0) + 1}), {});
        `${v.render()}|${v.remaining}|${JSON.stringify(counts)}`
    "#;
    assert_eq!(run(src), "<ul><li class=\"\" data-i=\"0\">ซื้อนม</li><li class=\"done\" data-i=\"1\">Write tests</li></ul>|1|{\"open\":1,\"done\":1}");
}

// Results of the following tables were compared with those of V8.

#[test]
fn generators_and_iterators() {
    check(&[
        ("function* g(){yield 1; yield 2} [...g()].join()", "1,2"),
        ("async function f(){return await 1} f() instanceof Promise", "true"),
        ("async function f(){for await (const x of [1]) x} typeof f", "function"),
        ("[...{*[Symbol.iterator](){yield 7}}].join()", "7"),
        (
            "function* g(){try{yield 1;yield 2}finally{yield 9}} const i=g(); i.next(); JSON.stringify([i.return(5),i.next(),i.next()])",
            r#"[{"value":9,"done":false},{"value":5,"done":true},{"done":true}]"#,
        ),
        (
            "function* g(){try{yield 1}catch(e){yield 'c'+e}} const i=g(); i.next(); JSON.stringify([i.throw('x'),i.next()])",
            r#"[{"value":"cx","done":false},{"done":true}]"#,
        ),
        ("function* a(){const r=yield* b(); yield r} function* b(){yield 1; return 2} [...a()].join()", "1,2"),
        ("function* g(){const x=1+(yield 'a')*2; yield x} const i=g(); i.next(); i.next(5).value", "11"),
        ("function* g({a,b=2},...r){yield a+b+r.length} g({a:1},1,1).next().value", "5"),
        ("var f=[];for(let i=0;i<3;i++)f.push(()=>i);f.map(g=>g()).join()", "0,1,2"),
        ("var f=[];for(let i=0;i<3;i++){f.push(()=>i);i+=0}f.map(g=>g()).join()", "0,1,2"),
        ("let c=0;const o={[Symbol.iterator](){return{next(){return{value:1,done:false}},return(){c++;return{}}}}};for(const x of o)break;const [q]=o;c", "2"),
        ("[1,2,3,4].values().filter(x=>x%2).map(x=>x*10).toArray().join()+[1,2,3].values().drop(1).take(1).toArray().join()", "10,302"),
        ("const f=async x=>x;const g=async(a,b)=>a;typeof f(1).then+typeof g().then", "functionfunction"),
    ]);
}

#[test]
fn destructuring_scope_and_control_flow() {
    check(&[
        ("eval('1+1')", "2"),
        ("new Function('a','return a+1')(1)", "2"),
        ("a:{ break a }1", "1"),
        ("let o={set x(v){this.y=v}};o.x=3;o.y", "3"),
        ("(function(){return Array.prototype.slice.call(arguments,1).join()})(1,2,3)", "2,3"),
        ("(({a:{b=2}={}}={})=>b)()", "2"),
        ("const {a=1,b:{c=2}={},...r}={d:4,e:5};[a,c,JSON.stringify(r)].join()", r#"1,2,{"d":4,"e":5}"#),
        ("let a=1,b=2;[a,b]=[b,a];a+','+b", "2,1"),
        ("const o={};({x:o.a,y:[o.b]}={x:1,y:[2]});JSON.stringify(o)", r#"{"a":1,"b":2}"#),
        ("const k='z';JSON.stringify({[k+1]:1,get [k](){return 2}})", r#"{"z1":1,"z":2}"#),
        ("try{x;let x=1}catch(e){e.name}", "ReferenceError"),
        ("function f(){return y}let r;try{f()}catch(e){r=e.name}let y=1;r+f()", "ReferenceError1"),
        ("typeof h+h();function h(){return 1}", "function1"),
        ("(function(){if(true){function q(){return 3}}return q()})()", "3"),
        ("const f=function g(n){return n?g(n-1)+1:0};f(5)", "5"),
        ("const f=()=>{};const o={g(){},h:function(){}};[f.name,o.g.name,o.h.name,(class{}).name].join()", "f,g,h,"),
        ("let x=1;function f(a=x,b=()=>a){let x=2;a=3;return b()+x}f()", "5"),
        ("(function(a){'use strict';arguments[0]=9;return a})(1)", "1"),
        ("(function(){return typeof this})()", "object"),
        ("(function(){'use strict';return typeof this})()", "undefined"),
        ("(function(){'use strict';try{undeclared1=1}catch(e){return e.name}})()", "ReferenceError"),
        (
            "const r=[];for(const x of [1,2,3,9])switch(x){case 1:r.push('a');case 2:r.push('b');break;default:r.push('d');case 3:r.push('c')}r.join('')",
            "abbcdc",
        ),
        ("let s='';a:for(let i=0;i<3;i++){for(let j=0;j<3;j++){if(j==1)continue a;s+=i+''+j+' '}}s", "00 10 20 "),
        ("(function(){try{return 1}finally{return 2}})()", "2"),
        ("let n=0;for(;;){try{break}finally{n=5}}n", "5"),
        ("const l=[];(function(){try{try{l.push(1);throw 2}finally{l.push(3)}}catch(e){l.push(e)}})();l.join()", "1,3,2"),
        ("try{throw {a:1,b:[2]}}catch({a,b:[c]}){a+c}", "3"),
        ("const o={a:{b(){return this.c},c:4}};[o?.a?.b(),o.x?.y.z.w,o.x?.(),o.a?.['c'],delete o?.a.c].join()", "4,,,4,true"),
        ("let a=null,b=0,c=1;a??=5;b||=6;c&&=7;[a,b,c].join()", "5,6,7"),
        ("(-2)**2+2**-1", "4.5"),
        ("`a${`b${1+1}`}c`", "ab2c"),
        ("var ge=5;(0,eval)('ge+1')+eval('var gz=3;gz*2')+gz", "15"),
        ("Function('a','b','return a+b')(1,2)+new Function('return this===globalThis')()", "4"),
        ("(function  a ( x ){ return x }).toString()+(x=>x+1)+String(class Q{ })", "function  a ( x ){ return x }x=>x+1class Q{ }"),
        ("((a,b=1,...c)=>{}).length+(function(a,b){}).length+Function.prototype.bind.call(function(a,b){},null,1).length", "4"),
        ("function F(a,b){this.s=a+b}const B=F.bind(null,1);new B(2).s+(new B(1) instanceof F)", "4"),
        ("let a=(1,2,3);a", "3"),
        ("typeof undeclaredX+void 0+typeof null+typeof class{}", "undefinedundefinedobjectfunction"),
        ("('x' in {x:1})+''+(0 in [1])+('length' in [])", "truetruetrue"),
        ("const o={a:1};delete o.a+''+('a' in o)+delete o.zzz", "truefalsetrue"),
        ("let a=1", "undefined"),
        (r#"var ก=5,\u0061b=2;ก+ab"#, "7"),
        ("1 <!-- x", "1"),
        ("let let1=1,async=2,of=3,get=4,set=5,static1=6;async+of+get+set", "14"),
        ("({class:1,if:2,new:3}).new+({default:4}).default", "7"),
    ]);
}

#[test]
fn classes_in_depth() {
    check(&[
        ("class A{#x=3; get(){return this.#x} static has(o){return #x in o}} new A().get()+String(A.has({}))", "3false"),
        ("class A{static x; static {this.x=5}} A.x", "5"),
        ("function F(){return new.target===F} String(new F() instanceof F)", "true"),
        ("({}) instanceof ({[Symbol.hasInstance](){return true}, __proto__:Function.prototype})", "true"),
        ("class A{static #n=0;#v=1;get v(){return this.#v}set v(x){this.#v=x;A.#n++}static n(){return A.#n}} const a=new A;a.v=5;a.v+=1;a.v+','+A.n()", "6,2"),
        ("class A{#m(){return 7}static s(a){return a.#m()}} A.s(new A)", "7"),
        ("class A{#x;static s(a){return a.#x}} try{A.s({})}catch(e){e.name}", "TypeError"),
        ("class A{f(){return 'A'}static s(){return 'S'}}class B extends A{f(){return super.f()+'B'}static s(){return super.s()+'B'}}new B().f()+B.s()", "ABSB"),
        ("const p={x(){return 1}};const o={__proto__:p,x(){return super.x()+1}};o.x()", "2"),
        (
            "class M extends Array{sum(){return this.reduce((a,b)=>a+b,0)}}const m=M.from([1,2,3]);m.push(4);[m.sum(),m.length,m instanceof M,m.map(x=>x*2) instanceof M].join()",
            "10,4,true,true",
        ),
        (
            "class E extends Error{constructor(m){super(m);this.name='E'}}try{throw new E('hi')}catch(e){[e+'',e instanceof E,e instanceof Error].join()}",
            "E: hi,true,true",
        ),
        ("class A extends null{static x=1};A.x", "1"),
        ("class A{constructor(){return {z:1}}}class B extends A{y=2}JSON.stringify(new B)", r#"{"z":1,"y":2}"#),
        ("const l=[];class A{[(l.push('k1'),'a')]=l.push('v1');static [(l.push('k2'),'b')]=l.push('v2')}new A;l.join()", "k1,k2,v2,v1"),
        ("class A{x=1;f=()=>this.x}const {f}=new A;f()", "1"),
        ("class A{constructor(){this.n=new.target.name}}class B extends A{}new B().n", "B"),
        ("class A{static get x(){return 1}static async *g(){yield 1}async m(){}*q(){yield 3}}A.x+typeof A.g+[...new A().q()].join()", "1function3"),
    ]);
}

#[test]
fn objects_proxies_symbols() {
    check(&[
        ("typeof Symbol.iterator", "symbol"),
        ("({get a(){return 1}}).a", "1"),
        ("new Proxy({}, {get:(t,k)=>k}).foo", "foo"),
        ("Reflect.ownKeys({a:1}).join()", "a"),
        ("structuredClone({a:[1]}).a[0]", "1"),
        ("new Error('x',{cause:1}).cause", "1"),
        ("typeof new Error('x').stack", "string"),
        ("typeof AggregateError", "function"),
        ("Symbol('x').toString()+Symbol('y').description+(Symbol.for('q')===Symbol.for('q'))+Symbol.keyFor(Symbol.for('q'))", "Symbol(x)ytrueq"),
        ("const o={[Symbol.toPrimitive](h){return h=='number'?1:h}};[+o,`${o}`,o+''].join()", "1,string,default"),
        (
            "String({get [Symbol.toStringTag](){return 'Q'}})+Object.prototype.toString.call(null)+Object.prototype.toString.call([])",
            "[object Q][object Null][object Array]",
        ),
        ("Object.keys({b:1,2:1,a:1,1:1}).join()", "1,2,b,a"),
        (
            "const o=Object.defineProperty({},'x',{value:1});let r;try{(function(){'use strict';o.x=2})()}catch(e){r=e.name}[o.x,r,Object.keys(o).length].join()",
            "1,TypeError,0",
        ),
        ("const o=Object.freeze({a:1,b:[1]});o.a=2;o.b.push(2);JSON.stringify(o)+Object.isFrozen(o)", r#"{"a":1,"b":[1,2]}true"#),
        ("const o=Object.create({get x(){return this.y}},{y:{value:3}});o.x", "3"),
        ("JSON.stringify(Object.entries({a:1,b:2}))+JSON.stringify(Object.fromEntries([['q',1]]))", r#"[["a",1],["b",2]]{"q":1}"#),
        ("JSON.stringify({...{a:1,b:2},...null,b:3,...'hi'})", r#"{"0":"h","1":"i","a":1,"b":3}"#),
        ("Math.max(...[1,5,3],...new Set([9]))", "9"),
        (
            "const l=[];const p=new Proxy({a:1},{get(t,k,r){l.push('g'+String(k));return Reflect.get(t,k,r)},set(t,k,v){l.push('s'+k);t[k]=v;return true},has(t,k){l.push('h'+k);return k in t},deleteProperty(t,k){l.push('d'+k);return delete t[k]},ownKeys(t){l.push('o');return Reflect.ownKeys(t)},getOwnPropertyDescriptor(t,k){l.push('w'+k);return Reflect.getOwnPropertyDescriptor(t,k)}});p.a;p.b=2;'a' in p;delete p.a;Object.keys(p);l.join()",
            "ga,sb,ha,da,o,wb",
        ),
        ("const p=new Proxy(function(){},{apply:(t,th,a)=>a.length,construct:(t,a)=>({n:a[0]})});p(1,2)+new p(5).n", "7"),
        ("const p=new Proxy([1,2],{});p.push(3);Array.isArray(p)+p.join()+JSON.stringify(p)", "true1,2,3[1,2,3]"),
        ("const {proxy,revoke}=Proxy.revocable({},{});revoke();try{proxy.a}catch(e){e.name}", "TypeError"),
        ("class A{constructor(){this.t=new.target.name}}class B{};Reflect.construct(A,[],B).t", "B"),
        (
            "const o={d:new Date(5),m:new Map([[1,{a:1}]]),s:new Set([1]),r:/x/g,u:new Uint8Array([1,2])};o.me=o;const c=structuredClone(o);[c.me===c,c.d.getTime(),c.m.get(1).a,c.s.has(1),c.r.flags,c.u.join(),c!==o].join()",
            "true,5,1,true,g,1,2,true",
        ),
        (
            "const e=new Error('m',{cause:5});[e.cause,'cause' in new Error('q'),Object.keys(e).length,e.message,new TypeError('t').name,Object.prototype.toString.call(e),typeof e.stack].join()",
            "5,false,0,m,TypeError,[object Error],string",
        ),
        ("const e=new AggregateError([1,2],'m');e.errors.length+e.message+e.name", "2mAggregateError"),
        ("const o={'a b':1,3:2,get 'q'(){return 5},async *'z'(){}};o['a b']+o[3]+o.q", "8"),
        ("Object.fromEntries([['a',1]]).a", "1"),
        ("typeof Object.groupBy", "function"),
        ("typeof Promise.any", "function"),
        ("typeof queueMicrotask", "function"),
        ("class A extends Array{} new A(1,2,3).length", "3"),
        ("undefined?.x()", "undefined"),
        ("let a;a??=1;a", "1"),
        ("(function f(n){return n?f(n-1):'ok'})(5000)", "ok"),
    ]);
}

#[test]
fn arrays_and_collections() {
    check(&[
        ("new WeakMap([[{},1]]) instanceof WeakMap", "true"),
        ("typeof WeakRef", "function"),
        ("typeof Map.groupBy", "function"),
        ("0 in [,1]", "false"),
        ("[3,1].toSorted().join()", "1,3"),
        ("[1,2].at(-1)", "2"),
        ("[,1,,2].map(x=>x*2).length+[,1].indexOf(undefined)+JSON.stringify([,1])+[1,,3].join('-')", "3[null,1]1--3"),
        ("[[1,'a'],[0,'b'],[1,'c'],[0,'d']].sort((x,y)=>x[0]-y[0]).map(x=>x[1]).join('')", "bdac"),
        ("[10,9,1,undefined,'b',null].sort().map(String).join()", "1,10,9,b,null,undefined"),
        ("Array.from({length:500},(_, i)=>(i*7919)%503).sort((a,b)=>a-b).every((v,i,a)=>!i||a[i-1]<=v)", "true"),
        ("JSON.stringify([1,[2,[3,[4]]]].flat(2))+[1,2].flatMap(x=>[x,[x]]).length", "[1,2,3,[4]]4"),
        ("const a=[1,2,3,4,5];const r=a.splice(1,2,'x');a.join()+'|'+r.join()+a.splice(-1).join()", "1,x,4,5|2,35"),
        ("const a=[1,2,3];a.length=1;a[3]=4;a.length+','+(2 in a)+a.join()", "4,false1,,,4"),
        ("[1,2,3,4,5].copyWithin(0,3).join()+[1,2,3].fill(0,1).join()", "4,5,3,4,51,0,0"),
        ("Array.from(new Map([[1,2]]),([k,v])=>k+v).join()+Array.from({length:2}).length+Array.of(7).length", "321"),
        ("[1,2,1].lastIndexOf(1)+[1,2,1].lastIndexOf(1,-2)+''+[NaN].includes(NaN)+[NaN].indexOf(NaN)", "2true-1"),
        ("[1,2,3].reduceRight((a,b)=>a+'-'+b)", "3-2-1"),
        ("const a=[1,2,3];a.toSpliced(0,1).join()+a.with(0,9).join()+a.toReversed().join()+a.findLast(x=>x<3)", "2,39,2,33,2,12"),
        ("JSON.stringify(Object.groupBy([1,2,3],x=>x%2?'o':'e'))", r#"{"o":[1,3],"e":[2]}"#),
        ("const m=new Map([[NaN,1],[0,2]]);m.set(-0,3);m.delete(NaN);m.set(NaN,4);JSON.stringify([...m])+m.size", "[[0,3],[null,4]]2"),
        ("const m=new Map([[1,1],[2,2]]);const r=[];for(const [k] of m){r.push(k);if(k<5)m.set(k+2,0);m.delete(k)}r.join()", "1,2,3,4,5,6"),
        (
            "[...new Set([1,2,3]).union(new Set([4]))].join()+[...new Set([1,2]).intersection(new Set([2,3]))].join()+new Set([1]).isSubsetOf(new Set([1,2]))",
            "1,2,3,42true",
        ),
        ("const w=new WeakMap,k={};w.set(k,1);w.get(k)+''+w.has({})+w.delete(k)+w.has(k)", "1falsetruefalse"),
    ]);
}

#[test]
fn text_and_patterns() {
    check(&[
        ("((s,...v)=>s.raw[0]+v[0])`a${1}b`", "a1"),
        (r#"/(?<=\$)\d+/.exec('$42')[0]"#, "42"),
        (r#"/(?<y>\d+)/.exec('2024').groups.y"#, "2024"),
        (r#"/\p{L}+/u.exec('--ไทย')[0].length"#, "3"),
        ("/a/y.test('ba')", "false"),
        (r#"[...'a1b2'.matchAll(/\d/g)].map(m=>m[0]).join()"#, "1,2"),
        (r#"String.raw`\n`"#, r#"\n"#),
        (r#"'e\u0301'.normalize('NFC').length"#, "1"),
        (r#"((s)=>s===s&&s.raw.join('|')+s.length)`a\n${1}\u0041`"#, r#"a\n|\u00412"#),
        (r#"'a-b-c'.replace(/-(\w)/g,(m,c,i)=>c.toUpperCase()+i)"#, "aB1C3"),
        (r#"'2024-05'.replace(/(?<y>\d+)-(?<m>\d+)/,'$<m>/$<y>$$')"#, "05/2024$"),
        (
            r#"JSON.stringify('a1b2c'.split(/(\d)/))+'abc'.split('').length+JSON.stringify('a,b,'.split(','))+JSON.stringify(''.split(','))+JSON.stringify(''.split(''))"#,
            r#"["a","1","b","2","c"]3["a","b",""][""][]"#,
        ),
        ("const r=/a/g;r.test('aa');const i=r.lastIndex;r.test('aa');r.test('aa');i+','+r.lastIndex", "1,0"),
        ("/a/gimsuy.flags+/a/.source+String(new RegExp('/','g'))+new RegExp(/x/g,'i').flags", r#"gimsuya/\//gi"#),
        (r#"/a.b/.test('a\nb')+''+/a.b/s.test('a\nb')"#, "falsetrue"),
        ("/a(b)/d.exec('xab').indices[1].join()", "2,3"),
        ("'aXbX'.match(/X/g).length+'abc'.match(/z/)+'abc'.search(/c/)+'x'.match(/(y)?/)[1]", "NaN"),
        (r#"/ÀÉ/i.test('àé')+''+/[a-z]+/i.exec('ABC')[0]+/\u{61}/u.test('a')"#, "trueABCtrue"),
        (
            "['abc'.at(-1),'abc'.padStart(5,'12'),'a'.padEnd(3)+'|',' x '.trim(),'abcabc'.lastIndexOf('c',4),'abc'.substring(2,0),'abc'.substr(-2,1),'abc'.slice(-2),'aXbX'.replaceAll('X','$&$&')].join()",
            "c,12abc,a  |,x,2,ab,b,bc,aXXbXX",
        ),
        ("'😀'.codePointAt(0)+[...'a😀'].length+String.fromCodePoint(128512)+'😀'.length", "128514😀2"),
        ("'straße'.toUpperCase()+'İ'.toLowerCase().length+'ΑΣ'.toLowerCase()", "STRASSE2ας"),
        ("['b','a','C','A'].sort((a,b)=>a.localeCompare(b)).join('')+['ไก่','กา','เก','ขา'].sort((a,b)=>a.localeCompare(b,'th')).join()", "aAbCกา,เก,ไก่,ขา"),
        ("String.raw({raw:['a','b']},1)+'x'.concat(1,null)+'abc'.includes('b',2)", "a1bx1nullfalse"),
        (
            "encodeURIComponent('ก &/é')+decodeURIComponent('%E0%B8%81')+encodeURI('a b?x=1&y=ก')+decodeURI('%26%20')+escape('ก é')+unescape('%u0E01%20')",
            "%E0%B8%81%20%26%2F%C3%A9กa%20b?x=1&y=%E0%B8%81%26 %u0E01%20%E9ก ",
        ),
        (r#"let g=2,i=1;4/g/i+[/\//.source].join()"#, r#"2\/"#),
    ]);
}

#[test]
fn numbers_dates_locales() {
    check(&[
        ("String(2n**70n)", "1180591620717411303424"),
        ("new Uint8Array([1,2,300]).join()", "1,2,44"),
        ("new DataView(new ArrayBuffer(8)).getInt16(0)", "0"),
        ("new Intl.NumberFormat('en-US').format(1234.5)", "1,234.5"),
        ("new Date(0).toLocaleDateString('th-TH')", "1/1/2513"),
        (r#"JSON.parse('{"a":1}',(k,v)=>typeof v=='number'?v+1:v).a"#, "2"),
        ("1_000", "1000"),
        (
            "[7n/2n,-7n%3n,2n**64n,1n<<65n,-5n>>1n,5n&3n,~5n,-(-3n),BigInt('0xff'),BigInt.asIntN(8,255n)].join()",
            "3,-1,18446744073709551616,36893488147419103232,-3,1,-6,3,255,-1",
        ),
        ("[1n==1,1n===1,2n>1,1n<1.5,typeof 1n,0n?1:2,[3n,1,2n].sort().join('')].join()", "true,false,true,true,bigint,2,123"),
        ("try{1n+1}catch(e){e.name+e.message.length*0}", "TypeError0"),
        (
            "JSON.stringify({a:[1,{b:2}],c:undefined,d:()=>1,e:null,f:NaN},null,2)",
            "{\n  \"a\": [\n    1,\n    {\n      \"b\": 2\n    }\n  ],\n  \"e\": null,\n  \"f\": null\n}",
        ),
        ("JSON.stringify({a:1,b:{a:2,c:3}},['a','b'])+JSON.stringify({a:1,b:2},(k,v)=>k=='a'?undefined:v)", r#"{"a":1,"b":{"a":2}}{"b":2}"#),
        ("JSON.stringify({d:new Date(0),x:{toJSON(k){return k+'!'}}})", r#"{"d":"1970-01-01T00:00:00.000Z","x":"x!"}"#),
        (r#"JSON.stringify(JSON.parse(' {"a":[1,2.5e3,-0,"\\u0041\\n"],"__proto__":1} '))"#, r#"{"a":[1,2500,0,"A\n"],"__proto__":1}"#),
        ("try{JSON.stringify(1n)}catch(e){e.name}", "TypeError"),
        (
            "[(1.005).toFixed(2),(2.5).toFixed(0),(-2.5).toFixed(0),(1e21).toFixed(2),(0.000001234).toPrecision(2),(123.456).toPrecision(4),(1234).toExponential(2),(0).toFixed(2),(1.45).toFixed(1),(25).toPrecision(1),(0.5).toFixed(0),(1.5).toFixed(0)].join()",
            "1.00,3,-3,1e+21,0.0000012,123.5,1.23e+3,0.00,1.4,3e+1,1,2",
        ),
        (
            "[(255).toString(16),(0.5).toString(2),(-255).toString(36),(3.14159).toString(8).slice(0,10),parseInt('0x1f'),parseInt('12px'),parseFloat('3.14abc'),Number('0b101'),Number(''),Number(' 12 '),Number('1_0')].join()",
            "ff,0.1,-73,3.11037476,31,12,3.14,5,0,12,NaN",
        ),
        (
            "[Number.MAX_SAFE_INTEGER,0.1+0.2,1/3,1e300*1e10,-0,Object.is(-0,0),5e-324,1.7976931348623157e308,123456789012345680000,1e-7].join()",
            "9007199254740991,0.30000000000000004,0.3333333333333333,Infinity,0,false,5e-324,1.7976931348623157e+308,123456789012345680000,1e-7",
        ),
        ("1_000_000+0b11+0o17+0xFF+.5", "1000273.5"),
        (
            "[Math.round(-0.5),Math.round(2.5),Math.round(-2.5),Math.sign(-3),Math.hypot(3,4),Math.cbrt(27),Math.trunc(-4.7),Math.clz32(1),Math.fround(5.5),Math.imul(0xffffffff,5),Math.max(),Math.min(),Math.atan2(1,1),Math.log2(8),Math.expm1(0)].join()",
            "0,3,-2,-1,5,3,-4,31,5.5,-5,-Infinity,Infinity,0.7853981633974483,3,0",
        ),
        ("[1<<31,1>>>0,-1>>>0,5^3,~~3.7,2**32|0,-5>>1,1<<33].join()", "-2147483648,1,4294967295,6,3,0,-3,2"),
        (
            "new Date(Date.UTC(2024,1,29,12,30,45,123)).toISOString()+new Date('2024-02-30').getTime()+new Date('2024-01-01').getTime()",
            "2024-02-29T12:30:45.123Z17092512000001704067200000",
        ),
        (
            "[Date.parse('2024-01-02T03:04:05Z'),Date.parse('2024-01-02T03:04:05+07:00'),Date.parse('Tue, 02 Jan 2024 03:04:05 GMT'),Date.parse('Jan 2, 2024 03:04:05 GMT+0700'),Date.parse('+002024-01-02T00:00:00.000Z'),Date.parse('garbage')].join()",
            "1704164645000,1704139445000,1704164645000,1704139445000,1704153600000,NaN",
        ),
        (
            "const d=new Date(Date.UTC(2024,0,31));d.setUTCMonth(1);const e=new Date(0);e.setUTCHours(25,61);d.toISOString()+e.toISOString()+new Date(NaN).getTime()",
            "2024-03-02T00:00:00.000Z1970-01-02T02:01:00.000ZNaN",
        ),
        ("JSON.stringify(new Date(NaN))+typeof Date.now()+new Date(2024,0).getMonth()+(new Date(5)-new Date(2))", "nullnumber03"),
        ("String(new Date('x'))+(()=>{try{new Date(NaN).toISOString()}catch(e){return e.name}})()", "Invalid DateRangeError"),
        (
            "const f=new Float32Array([1.1]);const u=new Uint8ClampedArray([300,-5,1.5,2.5]);const i=new Int16Array(new Uint8Array([1,2,3,4]).buffer);[f[0],u.join(),i.join(),new Uint8Array(3).fill(2).map(x=>x*200).join(),new Uint16Array([1,2,3]).subarray(1).length,Uint8Array.from([1,2]).length,i.byteLength].join()",
            "1.100000023841858,255,0,2,2,513,1027,144,144,144,2,2,4",
        ),
        (
            "const a=new Uint8Array([5,1,4]);a.sort();a.set([9],1);[a.join(),a.slice(1).join(),a.indexOf(9),[...a.entries()].length,Object.keys(a).join(),a[10],a.at(-1),String(a),Object.prototype.toString.call(a),a.toSorted().join()].join('|')",
            "1,9,5|9,5|1|3|0,1,2||5|1,9,5|[object Uint8Array]|1,5,9",
        ),
        ("const b=new BigInt64Array(1);b[0]=-1n;new BigUint64Array(b.buffer)[0]+''", "18446744073709551615"),
        (
            "const d=new DataView(new ArrayBuffer(16));d.setFloat64(0,Math.PI);d.setInt16(8,-2,true);d.setBigUint64(8,5n);[d.getFloat64(0),d.getUint8(15),d.getUint16(8,true),d.getInt32(12)].join()",
            "3.141592653589793,5,0,5",
        ),
        (
            "['a10','a2','A1'].sort(new Intl.Collator('en',{numeric:true}).compare).join()+new Intl.PluralRules('en',{type:'ordinal'}).select(22)",
            "A1,a2,a10two",
        ),
    ]);
}

#[test]
fn dates_in_english_and_thai() {
    let cases = [
        ("en-US", "{}", "1/2/2024"),
        ("en-US", r#"{"dateStyle":"full"}"#, "Tuesday, January 2, 2024"),
        ("en-US", r#"{"dateStyle":"long"}"#, "January 2, 2024"),
        ("en-US", r#"{"dateStyle":"medium"}"#, "Jan 2, 2024"),
        ("en-US", r#"{"dateStyle":"short"}"#, "1/2/24"),
        ("en-US", r#"{"timeStyle":"full"}"#, "3:04:05 AM Coordinated Universal Time"),
        ("en-US", r#"{"timeStyle":"long"}"#, "3:04:05 AM UTC"),
        ("en-US", r#"{"timeStyle":"medium"}"#, "3:04:05 AM"),
        ("en-US", r#"{"timeStyle":"short"}"#, "3:04 AM"),
        ("en-US", r#"{"dateStyle":"full","timeStyle":"short"}"#, "Tuesday, January 2, 2024 at 3:04 AM"),
        ("en-US", r#"{"dateStyle":"medium","timeStyle":"short"}"#, "Jan 2, 2024, 3:04 AM"),
        ("en-US", r#"{"dateStyle":"short","timeStyle":"medium"}"#, "1/2/24, 3:04:05 AM"),
        ("en-US", r#"{"weekday":"long","year":"numeric","month":"long","day":"numeric"}"#, "Tuesday, January 2, 2024"),
        ("en-US", r#"{"year":"numeric","month":"long","day":"numeric"}"#, "January 2, 2024"),
        ("en-US", r#"{"year":"numeric","month":"short","day":"numeric"}"#, "Jan 2, 2024"),
        ("en-US", r#"{"year":"numeric","month":"long"}"#, "January 2024"),
        ("en-US", r#"{"year":"numeric","month":"short"}"#, "Jan 2024"),
        ("en-US", r#"{"month":"long","day":"numeric"}"#, "January 2"),
        ("en-US", r#"{"month":"short","day":"numeric"}"#, "Jan 2"),
        ("en-US", r#"{"weekday":"short","day":"numeric","month":"short"}"#, "Tue, Jan 2"),
        ("en-US", r#"{"weekday":"long"}"#, "Tuesday"),
        ("en-US", r#"{"weekday":"short"}"#, "Tue"),
        ("en-US", r#"{"month":"long"}"#, "January"),
        ("en-US", r#"{"year":"numeric"}"#, "2024"),
        ("en-US", r#"{"year":"2-digit","month":"2-digit","day":"2-digit"}"#, "01/02/24"),
        ("en-US", r#"{"year":"numeric","month":"2-digit","day":"2-digit"}"#, "01/02/2024"),
        ("en-US", r#"{"hour":"2-digit","minute":"2-digit"}"#, "03:04 AM"),
        ("en-US", r#"{"hour":"numeric","minute":"2-digit","hour12":false}"#, "03:04"),
        ("en-US", r#"{"hour":"numeric"}"#, "3 AM"),
        ("en-US", r#"{"year":"numeric","month":"long","day":"numeric","hour":"2-digit","minute":"2-digit"}"#, "January 2, 2024 at 03:04 AM"),
        ("en-US", r#"{"year":"numeric","month":"numeric","day":"numeric","hour":"2-digit","minute":"2-digit"}"#, "1/2/2024, 03:04 AM"),
        ("en-US", r#"{"month":"numeric","day":"numeric"}"#, "1/2"),
        ("en-US", r#"{"year":"numeric","month":"numeric"}"#, "1/2024"),
        ("en-US", r#"{"day":"numeric"}"#, "2"),
        ("en-US", r#"{"weekday":"short","year":"numeric","month":"short","day":"numeric"}"#, "Tue, Jan 2, 2024"),
        ("en-US", r#"{"hour":"numeric","minute":"numeric","second":"numeric","timeZoneName":"short"}"#, "3:04:05 AM UTC"),
        ("en-US", r#"{"weekday":"long","day":"numeric","month":"long"}"#, "Tuesday, January 2"),
        ("en-US", r#"{"weekday":"long","hour":"numeric","minute":"numeric"}"#, "Tuesday 3:04 AM"),
        ("th-TH", "{}", "2/1/2567"),
        ("th-TH", r#"{"dateStyle":"full"}"#, "วันอังคารที่ 2 มกราคม พ.ศ. 2567"),
        ("th-TH", r#"{"dateStyle":"long"}"#, "2 มกราคม 2567"),
        ("th-TH", r#"{"dateStyle":"medium"}"#, "2 ม.ค. 2567"),
        ("th-TH", r#"{"dateStyle":"short"}"#, "2/1/67"),
        ("th-TH", r#"{"timeStyle":"full"}"#, "3 นาฬิกา 04 นาที 05 วินาที เวลาสากลเชิงพิกัด"),
        ("th-TH", r#"{"timeStyle":"long"}"#, "3 นาฬิกา 04 นาที 05 วินาที UTC"),
        ("th-TH", r#"{"timeStyle":"medium"}"#, "03:04:05"),
        ("th-TH", r#"{"timeStyle":"short"}"#, "03:04"),
        ("th-TH", r#"{"dateStyle":"full","timeStyle":"short"}"#, "วันอังคารที่ 2 มกราคม พ.ศ. 2567 เวลา 03:04"),
        ("th-TH", r#"{"dateStyle":"medium","timeStyle":"short"}"#, "2 ม.ค. 2567 03:04"),
        ("th-TH", r#"{"dateStyle":"short","timeStyle":"medium"}"#, "2/1/67 03:04:05"),
        ("th-TH", r#"{"weekday":"long","year":"numeric","month":"long","day":"numeric"}"#, "วันอังคารที่ 2 มกราคม 2567"),
        ("th-TH", r#"{"year":"numeric","month":"long","day":"numeric"}"#, "2 มกราคม 2567"),
        ("th-TH", r#"{"year":"numeric","month":"short","day":"numeric"}"#, "2 ม.ค. 2567"),
        ("th-TH", r#"{"year":"numeric","month":"long"}"#, "มกราคม 2567"),
        ("th-TH", r#"{"year":"numeric","month":"short"}"#, "ม.ค. 2567"),
        ("th-TH", r#"{"month":"long","day":"numeric"}"#, "2 มกราคม"),
        ("th-TH", r#"{"month":"short","day":"numeric"}"#, "2 ม.ค."),
        ("th-TH", r#"{"weekday":"short","day":"numeric","month":"short"}"#, "อังคาร 2 ม.ค."),
        ("th-TH", r#"{"weekday":"long"}"#, "วันอังคาร"),
        ("th-TH", r#"{"weekday":"short"}"#, "อังคาร"),
        ("th-TH", r#"{"month":"long"}"#, "มกราคม"),
        ("th-TH", r#"{"year":"numeric"}"#, "พ.ศ. 2567"),
        ("th-TH", r#"{"year":"2-digit","month":"2-digit","day":"2-digit"}"#, "02/01/67"),
        ("th-TH", r#"{"year":"numeric","month":"2-digit","day":"2-digit"}"#, "02/01/2567"),
        ("th-TH", r#"{"hour":"2-digit","minute":"2-digit"}"#, "03:04"),
        ("th-TH", r#"{"hour":"numeric","minute":"2-digit","hour12":false}"#, "3:04"),
        ("th-TH", r#"{"hour":"numeric"}"#, "03"),
        ("th-TH", r#"{"year":"numeric","month":"long","day":"numeric","hour":"2-digit","minute":"2-digit"}"#, "2 มกราคม 2567 เวลา 03:04"),
        ("th-TH", r#"{"year":"numeric","month":"numeric","day":"numeric","hour":"2-digit","minute":"2-digit"}"#, "2/1/2567 03:04"),
        ("th-TH", r#"{"month":"numeric","day":"numeric"}"#, "2/1"),
        ("th-TH", r#"{"year":"numeric","month":"numeric"}"#, "1/2567"),
        ("th-TH", r#"{"day":"numeric"}"#, "2"),
        ("th-TH", r#"{"weekday":"short","year":"numeric","month":"short","day":"numeric"}"#, "อังคาร 2 ม.ค. 2567"),
        ("th-TH", r#"{"hour":"numeric","minute":"numeric","second":"numeric","timeZoneName":"short"}"#, "3 นาฬิกา 04 นาที 05 วินาที UTC"),
        ("th-TH", r#"{"weekday":"long","day":"numeric","month":"long"}"#, "วันอังคารที่ 2 มกราคม"),
        ("th-TH", r#"{"weekday":"long","hour":"numeric","minute":"numeric"}"#, "วันอังคาร 03:04"),
        ("en-GB", "{}", "02/01/2024"),
        ("en-GB", r#"{"dateStyle":"full"}"#, "Tuesday, 2 January 2024"),
        ("en-GB", r#"{"dateStyle":"long"}"#, "2 January 2024"),
        ("en-GB", r#"{"dateStyle":"medium"}"#, "2 Jan 2024"),
        ("en-GB", r#"{"dateStyle":"short"}"#, "02/01/2024"),
        ("en-GB", r#"{"timeStyle":"full"}"#, "03:04:05 Coordinated Universal Time"),
        ("en-GB", r#"{"timeStyle":"long"}"#, "03:04:05 UTC"),
        ("en-GB", r#"{"timeStyle":"medium"}"#, "03:04:05"),
        ("en-GB", r#"{"timeStyle":"short"}"#, "03:04"),
        ("en-GB", r#"{"dateStyle":"full","timeStyle":"short"}"#, "Tuesday, 2 January 2024 at 03:04"),
        ("en-GB", r#"{"dateStyle":"medium","timeStyle":"short"}"#, "2 Jan 2024, 03:04"),
        ("en-GB", r#"{"dateStyle":"short","timeStyle":"medium"}"#, "02/01/2024, 03:04:05"),
        ("en-GB", r#"{"weekday":"long","year":"numeric","month":"long","day":"numeric"}"#, "Tuesday, 2 January 2024"),
        ("en-GB", r#"{"year":"numeric","month":"long","day":"numeric"}"#, "2 January 2024"),
        ("en-GB", r#"{"year":"numeric","month":"short","day":"numeric"}"#, "2 Jan 2024"),
        ("en-GB", r#"{"year":"numeric","month":"long"}"#, "January 2024"),
        ("en-GB", r#"{"year":"numeric","month":"short"}"#, "Jan 2024"),
        ("en-GB", r#"{"month":"long","day":"numeric"}"#, "2 January"),
        ("en-GB", r#"{"month":"short","day":"numeric"}"#, "2 Jan"),
        ("en-GB", r#"{"weekday":"short","day":"numeric","month":"short"}"#, "Tue 2 Jan"),
        ("en-GB", r#"{"weekday":"long"}"#, "Tuesday"),
        ("en-GB", r#"{"weekday":"short"}"#, "Tue"),
        ("en-GB", r#"{"month":"long"}"#, "January"),
        ("en-GB", r#"{"year":"numeric"}"#, "2024"),
        ("en-GB", r#"{"year":"2-digit","month":"2-digit","day":"2-digit"}"#, "02/01/24"),
        ("en-GB", r#"{"year":"numeric","month":"2-digit","day":"2-digit"}"#, "02/01/2024"),
        ("en-GB", r#"{"hour":"2-digit","minute":"2-digit"}"#, "03:04"),
        ("en-GB", r#"{"hour":"numeric","minute":"2-digit","hour12":false}"#, "3:04"),
        ("en-GB", r#"{"hour":"numeric"}"#, "03"),
        ("en-GB", r#"{"year":"numeric","month":"long","day":"numeric","hour":"2-digit","minute":"2-digit"}"#, "2 January 2024 at 03:04"),
        ("en-GB", r#"{"year":"numeric","month":"numeric","day":"numeric","hour":"2-digit","minute":"2-digit"}"#, "02/01/2024, 03:04"),
        ("en-GB", r#"{"month":"numeric","day":"numeric"}"#, "02/01"),
        ("en-GB", r#"{"year":"numeric","month":"numeric"}"#, "01/2024"),
        ("en-GB", r#"{"day":"numeric"}"#, "2"),
        ("en-GB", r#"{"weekday":"short","year":"numeric","month":"short","day":"numeric"}"#, "Tue, 2 Jan 2024"),
        ("en-GB", r#"{"hour":"numeric","minute":"numeric","second":"numeric","timeZoneName":"short"}"#, "3:04:05 UTC"),
        ("en-GB", r#"{"weekday":"long","day":"numeric","month":"long"}"#, "Tuesday 2 January"),
        ("en-GB", r#"{"weekday":"long","hour":"numeric","minute":"numeric"}"#, "Tuesday 03:04"),
        ("th-TH-u-ca-gregory", r#"{"dateStyle":"full"}"#, "วันอังคารที่ 2 มกราคม ค.ศ. 2024"),
        ("th-TH-u-ca-gregory", r#"{"dateStyle":"long"}"#, "2 มกราคม ค.ศ. 2024"),
        ("th-TH-u-ca-gregory", r#"{"dateStyle":"medium"}"#, "2 ม.ค. 2024"),
        ("th-TH-u-ca-gregory", r#"{"dateStyle":"short"}"#, "2/1/24"),
        ("th-TH-u-ca-gregory", r#"{"dateStyle":"full","timeStyle":"short"}"#, "วันอังคารที่ 2 มกราคม ค.ศ. 2024 เวลา 03:04"),
        ("th-TH-u-ca-gregory", r#"{"dateStyle":"medium","timeStyle":"short"}"#, "2 ม.ค. 2024 03:04"),
        ("th-TH-u-ca-gregory", r#"{"dateStyle":"short","timeStyle":"medium"}"#, "2/1/24 03:04:05"),
        ("sv-SE", "{}", "2024-01-02"),
    ];
    let mut it = Interp::new();
    for (locale, options, want) in cases {
        let v = it.run(&format!("new Intl.DateTimeFormat('{locale}', {{timeZone: 'UTC', ...{options}}}).format(Date.UTC(2024, 0, 2, 3, 4, 5))")).unwrap();
        assert_eq!(it.to_display_string(&v), want, "{locale} {options}");
    }
}

#[test]
fn numbers_in_english_and_thai() {
    let cases = [
        ("en-US", r#"{"style":"currency","currency":"THB"}"#, "-THB 1,234,567.89 THB 1,250.00"),
        ("en-US", r#"{"style":"currency","currency":"USD"}"#, "-$1,234,567.89 $1,250.00"),
        ("en-US", r#"{"style":"currency","currency":"JPY"}"#, "-¥1,234,568 ¥1,250"),
        ("en-US", r#"{"style":"currency","currency":"EUR"}"#, "-€1,234,567.89 €1,250.00"),
        ("en-US", r#"{"style":"currency","currency":"THB","currencyDisplay":"name"}"#, "-1,234,567.89 Thai baht 1,250.00 Thai baht"),
        ("en-US", r#"{"style":"currency","currency":"THB","currencyDisplay":"code"}"#, "-THB 1,234,567.89 THB 1,250.00"),
        ("en-US", r#"{"style":"currency","currency":"THB","currencyDisplay":"narrowSymbol"}"#, "-฿1,234,567.89 ฿1,250.00"),
        ("en-US", r#"{"style":"percent"}"#, "-123,456,789% 125,000%"),
        ("en-US", r#"{"notation":"compact"}"#, "-1.2M 1.3K"),
        ("en-US", r#"{"notation":"compact","compactDisplay":"long"}"#, "-1.2 million 1.3 thousand"),
        ("en-US", r#"{"maximumSignificantDigits":3}"#, "-1,230,000 1,250"),
        ("en-US", r#"{"style":"unit","unit":"kilometer"}"#, "-1,234,567.891 km 1,250 km"),
        ("en-US", r#"{"signDisplay":"always"}"#, "-1,234,567.891 +1,250"),
        ("th-TH", r#"{"style":"currency","currency":"THB"}"#, "-฿1,234,567.89 ฿1,250.00"),
        ("th-TH", r#"{"style":"currency","currency":"USD"}"#, "-US$1,234,567.89 US$1,250.00"),
        ("th-TH", r#"{"style":"currency","currency":"JPY"}"#, "-¥1,234,568 ¥1,250"),
        ("th-TH", r#"{"style":"currency","currency":"EUR"}"#, "-€1,234,567.89 €1,250.00"),
        ("th-TH", r#"{"style":"currency","currency":"THB","currencyDisplay":"name"}"#, "-1,234,567.89 บาทไทย 1,250.00 บาทไทย"),
        ("th-TH", r#"{"style":"currency","currency":"THB","currencyDisplay":"code"}"#, "-THB 1,234,567.89 THB 1,250.00"),
        ("th-TH", r#"{"style":"currency","currency":"THB","currencyDisplay":"narrowSymbol"}"#, "-฿1,234,567.89 ฿1,250.00"),
        ("th-TH", r#"{"style":"percent"}"#, "-123,456,789% 125,000%"),
        ("th-TH", r#"{"notation":"compact"}"#, "-1.2M 1.3K"),
        ("th-TH", r#"{"notation":"compact","compactDisplay":"long"}"#, "-1.2 ล้าน 1.3 พัน"),
        ("th-TH", r#"{"maximumSignificantDigits":3}"#, "-1,230,000 1,250"),
        ("th-TH", r#"{"style":"unit","unit":"kilometer"}"#, "-1,234,567.891 กม. 1,250 กม."),
        ("th-TH", r#"{"signDisplay":"always"}"#, "-1,234,567.891 +1,250"),
    ];
    let mut it = Interp::new();
    for (locale, options, want) in cases {
        let v = it.run(&format!("[-1234567.891, 1250].map(new Intl.NumberFormat('{locale}', {options}).format).join(' ')")).unwrap();
        assert_eq!(it.to_display_string(&v), want, "{locale} {options}");
    }
}

#[test]
fn order_of_jobs_and_timers() {
    let src = r#"
        const log=[];const p=x=>log.push(x);
        (async()=>{p('a0');await null;p('a1');await new Promise(r=>r());p('a2');try{await Promise.reject('z')}catch(e){p('a'+e)}finally{p('af')}})();
        Promise.resolve().then(()=>p('t1')).then(()=>p('t2')).then(()=>p('t3')).then(()=>p('t4')).then(()=>p('t5'));
        queueMicrotask(()=>p('q'));
        (async()=>{const r=await (async()=>{return Promise.resolve('ret')})();p(r)})();
        Promise.resolve({then(r){p('th');r('thv')}}).then(p);
        async function* ag(){try{yield 1;const x=yield Promise.resolve(2);p('x'+x);yield 3}finally{p('agf')}}
        (async()=>{for await(const v of ag()){p('v'+v);if(v==3)break}for await(const v of [Promise.resolve('s1'),'s2'])p(v)})();
        const g=ag();g.next().then(r=>p('g'+JSON.stringify(r)));g.next().then(r=>p('g'+JSON.stringify(r)));g.return('R').then(r=>p('g'+JSON.stringify(r)));g.next().then(r=>p('g'+JSON.stringify(r)));
        Promise.all([1,Promise.resolve(2)]).then(v=>p('all'+v));Promise.allSettled([1,Promise.reject(3)]).then(v=>p(JSON.stringify(v)));
        Promise.race([new Promise(()=>{}),5]).then(v=>p('race'+v));Promise.any([Promise.reject(1),6]).then(v=>p('any'+v));Promise.any([Promise.reject(1)]).catch(e=>p(e.name+e.errors));
        Promise.reject(1).finally(()=>p('fin')).catch(e=>p('fc'+e));Promise.resolve(8).finally(()=>9).then(v=>p('fv'+v));
        class MP extends Promise{};p(String(MP.resolve(1).then(()=>{}) instanceof MP));
        const w=Promise.withResolvers();w.promise.then(v=>p('w'+v));w.resolve(1);w.reject(2);
        (async()=>{try{await (async()=>{throw new TypeError('q')})()}catch(e){p(e.name)}})();
        setTimeout(()=>{p('T1');Promise.resolve().then(()=>p('T1m'))},0);setTimeout(()=>p('T2'),0);
    "#;
    let mut it = Interp::new();
    it.run(src).unwrap();
    it.run_timers(5.0, 10);
    let v = it.run("log.join(' ')").unwrap();
    let want = r#"a0 true a1 t1 q th fin w1 TypeError a2 t2 thv v1 g{"value":1,"done":false} all1,2 [{"status":"fulfilled","value":1},{"status":"rejected","reason":3}] race5 any6 AggregateError1 az af t3 ret g{"value":2,"done":false} agf t4 v2 xundefined g{"value":"R","done":true} g{"done":true} fc1 fv8 t5 v3 agf s1 s2 T1 T1m T2"#;
    assert_eq!(it.to_display_string(&v), want);
    assert!(it.console.is_empty(), "{:?}", it.console);
}

#[test]
fn local_time_and_thai_default_dates() {
    let mut it = Interp::new();
    it.tz_minutes = 420;
    let mut run = |s: &str| {
        let v = it.run(s).unwrap();
        it.to_display_string(&v)
    };
    assert_eq!(run("new Date(0).toString()"), "Thu Jan 01 1970 07:00:00 GMT+0700 (Indochina Time)");
    assert_eq!(run("[new Date(0).getHours(), new Date(0).getUTCHours(), new Date(0).getTimezoneOffset()].join()"), "7,0,-420");
    // Times without a zone are local, dates alone are UTC.
    assert_eq!(run("[new Date(1970, 0, 1).getTime(), Date.parse('1970-01-01T00:00'), Date.parse('1970-01-01')].join()"), "-25200000,-25200000,0");
    assert_eq!(run("new Date(0).toLocaleString('th-TH')"), "1/1/2513 07:00:00");
    assert_eq!(run("new Date(0).toLocaleTimeString('th-TH', {hour: '2-digit', minute: '2-digit'})"), "07:00");
    assert_eq!(run("Intl.DateTimeFormat().resolvedOptions().timeZone"), "Asia/Bangkok");
}

#[test]
fn modules_import_each_other() {
    let mut it = Interp::new();
    it.resolve_url = Rc::new(|_, s| String::from(s.trim_start_matches("./")));
    let need = it.add_module("a.js", "import d, {n as m, inc} from './b.js'; import * as all from './b.js'; inc(); globalThis.out = [d, m, Object.keys(all).join('')].join(); import('./c.js').then(c => out += c.default)").unwrap();
    assert_eq!(need, ["b.js"]);
    it.add_module("b.js", "export let n = 1; export function inc() { n++ } export default 'def'; export * from './a.js'").unwrap();
    it.run_module("a.js").unwrap();
    // Imports are live: `m` shows the change made by `inc`.
    let v = it.run("out").unwrap();
    assert_eq!(it.to_display_string(&v), "def,2,defaultincn");
    assert_eq!(it.wanted_modules(), ["c.js"]);
    it.add_module("c.js", "export default '!' + import.meta.url").unwrap();
    it.finish_imports(&[]);
    it.run_microtasks();
    let v = it.run("out").unwrap();
    assert_eq!(it.to_display_string(&v), "def,2,defaultincn!c.js");
}

#[test]
fn modules_that_need_each_other_have_their_functions() {
    let mut it = Interp::new();
    it.resolve_url = Rc::new(|_, s| String::from(s));
    it.add_module("a", "import { b } from 'b'; export function a() { return 'a' } export const x = b()").unwrap();
    it.add_module("b", "import { a, x } from 'a'; export function b() { return 'b' } globalThis.out = a(); try { x } catch (e) { out += e.name }").unwrap();
    it.run_module("a").unwrap();
    let v = it.run("out").unwrap();
    assert_eq!(it.to_display_string(&v), "aReferenceError");
    // One that fails takes along what needs it, now and later, but nothing else.
    it.add_module("bad", "globalThis.runs = (globalThis.runs || 0) + 1; throw 'no'").unwrap();
    it.add_module("c", "import 'bad'; out = 'c'").unwrap();
    it.add_module("d", "import 'a'; out = 'd'").unwrap();
    for _ in 0..2 {
        let e = it.run_module("c").unwrap_err();
        assert_eq!(it.to_display_string(&e), "no");
    }
    it.run_module("d").unwrap();
    let v = it.run("out + runs").unwrap();
    assert_eq!(it.to_display_string(&v), "d1");
}

#[test]
fn modules_count_from_where_they_came() {
    let mut it = Interp::new();
    it.resolve_url = Rc::new(|base, s| format!("{}/{s}", base.rsplit_once('/').map_or("", |b| b.0)));
    assert_eq!(it.add_module_from("cdn/x", "cdn/x@3/index.js", "import v from 'dep.js'; globalThis.out = v + import.meta.url").unwrap(), ["cdn/x@3/dep.js"]);
    assert_eq!(it.missing_modules("cdn/x"), ["cdn/x@3/dep.js"]);
    it.add_module("cdn/x@3/dep.js", "export default 'dep '").unwrap();
    it.run_module("cdn/x").unwrap();
    let v = it.run("out").unwrap();
    assert_eq!(it.to_display_string(&v), "dep cdn/x@3/index.js");
}

#[test]
fn objects_go_while_a_script_runs() {
    // Far more objects than may live at once: they are collected in time.
    let mut it = Interp::new();
    it.run("let s = 0; for (let i = 0; i < 1000000; i++) { const o = {i}; s += o.i & 1 } var r = s").unwrap();
    let v = it.run("r").unwrap();
    assert_eq!(it.to_display_string(&v), "500000");
    // Recursion as deep as pages use it.
    let v = it.run("(function f(n) { return n ? f(n - 1) + 1 : 0 })(9000)").unwrap();
    assert_eq!(it.to_display_string(&v), "9000");
}

#[test]
fn hostile_library_calls_are_stopped() {
    let h = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| {
            check(&[
                ("let a = []; for (let i = 0; i < 1e5; i++) a = [a]; try { a.flat(Infinity).length } catch (e) { e.name }", "RangeError"),
                ("let a = []; for (let i = 0; i < 1e5; i++) a = [a]; try { JSON.stringify(a) } catch (e) { e.name }", "RangeError"),
                ("try { JSON.parse('['.repeat(1e6)) } catch (e) { e.name }", "RangeError"),
                ("let p = {}; for (let i = 0; i < 1e5; i++) p = new Proxy(p, {}); try { p.x } catch (e) { e.name }", "RangeError"),
                ("let f = () => 1; for (let i = 0; i < 1e5; i++) f = f.bind(null); try { f() } catch (e) { e.name }", "RangeError"),
                ("let f = function () {}; for (let i = 0; i < 1e5; i++) f = f.bind(null); try { new f() } catch (e) { e.name }", "RangeError"),
                ("let f = function () {}; for (let i = 0; i < 1e5; i++) f = f.bind(null); try { ({}) instanceof f } catch (e) { e.name }", "RangeError"),
                ("try { new Uint8Array(1e12) } catch (e) { e.name }", "RangeError"),
                ("try { 2n ** 100000000n } catch (e) { e.name }", "RangeError"),
                ("const o = {get then() { return this.then }}; Promise.resolve(o); 1", "1"),
                ("let s = 'a'; for (let i = 0; i < 1e5; i++) s = s + 'b' + i; s.length", "588891"),
                ("const x = []; try { x.length = 4e9 } catch (e) { e.name }", "RangeError"),
            ]);
        })
        .unwrap();
    h.join().unwrap();
    for src in [
        "new Array(1e6).fill(0).map(function f(x) { return new Array(1e6).fill(x) })",
        "const l = []; for (;;) l.push('x'.repeat(1e6) + l.length)",
        "[].concat(...Array(1e5).fill(Array(1e5).fill(1)))",
    ] {
        let mut it = Interp::new();
        it.step_limit = 20_000_000;
        assert!(it.run(src).is_err(), "{src}");
        it.steps = 0;
        assert!(it.run("1").is_ok());
    }
}

#[test]
fn functions_take_the_name_of_a_computed_key() {
    check(&[
        (
            "const k = 'a b', s = Symbol('q'), o = { [k]: () => 1, [s]: class {}, [k + 1]: function own() {} }; [o[k].name, o[s].name, o[k + 1].name].join()",
            "a b,[q],own",
        ),
        ("const k = 'x'; class C { [k] = () => 1; static [k + k] = class { static name = 'mine' } } [new C().x.name, C.xx.name].join()", "x,mine"),
    ]);
}

#[test]
fn an_exec_without_an_end_is_stopped() {
    for src in [
        "const r=/a/g;r.exec=()=>['a'];'a'.replace(r,'')",
        "const r=/a/g;r.exec=()=>['a'];'a'.match(r)",
        "const r=/a/;r.exec=()=>({length:1e15,index:0});'a'.replace(r,'')",
    ] {
        let mut it = Interp::new();
        it.step_limit = 2_000_000;
        assert!(it.run(src).is_err(), "{src}");
    }
}

/// The results are those of another engine.
#[test]
fn patterns_ask_for_the_methods_that_scripts_put_there() {
    check(&[
        (
            r#"['replace','match','split','search','matchAll'].map(k=>{const o={[Symbol[k]]:(s,b)=>k[0]+s+b};return 'x'[k](o,1)}).join()"#,
            r#"rx1,mxundefined,sx1,sxundefined,mxundefined"#,
        ),
        (r#"'x'.replaceAll({[Symbol.replace]:(s,r)=>s+r},2)"#, r#"x2"#),
        (
            r#"(()=>{const r=/a/;let n=0;r.exec=()=>{n++;return null};r[Symbol.replace]('');r[Symbol.match]('');r[Symbol.search]('');r.test('');return n})()"#,
            r#"4"#,
        ),
        (r#"(()=>{const r=/./;r.exec=()=>{const m=['b'];m.index=1;m.groups={a:'7'};return m};return 'abc'.replace(r,'[$<a>$&$`$\']')})()"#, r#"a[7bac]c"#),
        (
            r#"(()=>{const r={flags:'',constructor:{[Symbol.species]:function(){return r}}};let n=0;r.exec=()=>{n++;return null};r[Symbol.split]=/./[Symbol.split];return JSON.stringify(r[Symbol.split]('ab'))+n})()"#,
            r#"["ab"]2"#,
        ),
        (r#"(()=>{const e=/(?:)/,o=e.exec;e.exec=function(){return o.apply(this,arguments)};return 'ab'.split(e).join('|')})()"#, r#"a|b"#),
        (
            r#"(()=>{const o=RegExp.prototype.exec;RegExp.prototype.exec=function(s){return o.call(this,s)};return ['a1b22'.replace(/\d(\d)?/g,(m,a,i)=>'<'+m+a+i+'>'),'a1b2'.match(/\d/g),'a1b2c'.split(/(\d)/),'a1b2c'.split(/\d/,2),'xab'.search(/b/),[...'a1b2'.matchAll(/\d/g)].map(m=>m.index),'aaa'.replace(/x*/g,'-'),''.split(/x/).length,'ab'.match(/b/).index].join('/')})()"#,
            r#"a<1undefined1>b<2223>/1,2/a,1,b,2,c/a,b/2/1,3/-a-a-a-/1/1"#,
        ),
        (
            r#"(()=>{const S=String.prototype,o=S.replace,p=RegExp.prototype,q=p[Symbol.replace];S.replace=function(a,b){const f=a!=null&&a[Symbol.replace];return f?f.call(a,this,b):o.call(String(this),a,b)};p[Symbol.replace]=function(s,r){return q.call(this,s,r)};return 'aXbX'.replace(/X/g,'-')+'a.b'.replace('.','')})()"#,
            r#"a-b-ab"#,
        ),
        (
            r#"(()=>{try{'a'.matchAll(/a/)}catch(e){return e.name}})()+(()=>{try{'a'.replaceAll(/a/,'')}catch(e){return e.name}})()+(()=>{const r=/a/;r.exec=()=>5;try{r.test('a')}catch(e){return e.name}})()"#,
            r#"TypeErrorTypeErrorTypeError"#,
        ),
        (
            r#"(()=>{class R extends RegExp{exec(s){const m=super.exec(s);if(m)m[0]=m[0].toUpperCase();return m}}return 'abab'.replace(new R('a','g'),'<$&>')+new R('b').test('b')+'xaya'.split(new R('a')).join()})()"#,
            r#"<A>b<A>btruex,y,"#,
        ),
        (
            r#"[/a/[Symbol.replace].length,/a/[Symbol.split].name,'x'.replace('x','$&$&'),'x'.replace(null,1),'null'.replace(null,1)].join()"#,
            r#"2,[Symbol.split],xx,x,1"#,
        ),
        (
            r#"['\u{1f1f9}\u{1f1ed}'.match(/^\p{RI}\p{RI}$/u)!==null,/\p{EMod}/u.test('\u{1f3fb}'),/^\p{Emoji_Modifier}$/u.test('a'),/\p{EComp}/u.test('\u200d')].join()"#,
            r#"true,true,false,true"#,
        ),
    ]);
}

/// The results are those of another engine.
#[test]
fn patterns_know_the_properties_of_characters() {
    check(&[
        (
            r#"['Mn','Mc','Me','Cf','Cn','Sc','Pd','LC','Lt','Nl','Z','C','ID_Start','IDC','Emoji_Modifier_Base','Dash','Hex','sc=Thai','Script=Tamil','scx=Zyyy','sc=Grek','gc=Lo','Lowercase_Letter','Emoji','ExtPict','Other_Number','Cased'].map(n=>{const r=RegExp('^\\p{'+n+'}$','u');return [...'aZ1-ก\u0e34\u0903\u0488\u200d\u0378$\u01c5\u2160\xa0_\u261d\u{1f600}\u0b95α²#\u{1f3fb}'].map(c=>+r.test(c)).join('')}).join()"#,
            r#"0000010000000000000000,0000001000000000000000,0000000100000000000000,0000000010000000000000,0000000001000000000000,0000000000100000000000,0001000000000000000000,1100000000010000001000,0000000000010000000000,0000000000001000000000,0000000000000100000000,0000000011000000000000,1100100000011000011000,1110111010011010011000,0000000000000001000000,0001000000000000000000,1010000000000000000000,0000110000000000000000,0000000000000000010000,0011000000100111100111,0000000000000000001000,0000100000000000010000,1000000000000000001000,0010000000000001100011,0000000000000001100000,0000000000000000000100,1100000000011000001000"#,
        ),
        (
            r#"['Foo','sc=Foo','gc=X','Script','l'].map(n=>{try{RegExp('\\p{'+n+'}','u');return 1}catch(e){return e.name}}).join()"#,
            r#"SyntaxError,SyntaxError,SyntaxError,SyntaxError,SyntaxError"#,
        ),
        (r#"'x\u0e34y\u0903'.replace(/[\p{Mn}\p{Mc}\p{Me}]/gu,'')+'aB1'.replace(/\P{Lu}/gu,'')"#, r#"xyB"#),
    ]);
}
