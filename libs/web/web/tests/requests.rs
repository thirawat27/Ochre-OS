//! What pages load by themselves: the rules for requests against a small server,
//! and `fetch`, `XMLHttpRequest`, scripts and modules in a page.

use web::fetch::{self, Answer, Credentials, Message, Mode, Redirect, Request, Response};
use web::script::ScriptHost;
use web::{Limits, parse_html};

const PAGE: &str = "https://a.test/dir/page.html";

fn answer(status: u32, headers: &[(&str, &str)], body: &str) -> Answer {
    let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    Answer { status, reason: if status == 200 { "OK" } else { "Other" }.into(), headers, body: body.into() }
}

fn header<'a>(m: &'a Message, name: &str) -> Option<&'a str> {
    m.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.as_str())
}

/// The server: `a.test` is the page's own site, `b.test` another one.
fn server(m: &Message) -> Result<Answer, String> {
    let path = m.url.split_once("://").unwrap().1;
    let origin = header(m, "origin").unwrap_or("none").to_string();
    Ok(match path {
        "a.test/hello" => answer(200, &[("Content-Type", "text/plain"), ("X-One", "1"), ("Set-Cookie", "s=1")], "hello"),
        "a.test/echo" => answer(200, &[], &format!("{} {} {}", m.method, header(m, "content-type").unwrap_or("-"), String::from_utf8_lossy(&m.body))),
        "a.test/json" => answer(200, &[("Content-Type", "application/json")], r#"{"items": [1, 2, "สาม"]}"#),
        "a.test/missing" => answer(404, &[], "nothing"),
        "a.test/to-b" => answer(302, &[("Location", "https://b.test/open")], ""),
        "a.test/to-hello" => answer(301, &[("Location", "hello")], ""),
        "a.test/loop" => answer(302, &[("Location", "/loop")], ""),
        "a.test/large" => Answer { body: vec![0; fetch::MAX_ANSWER + 1], ..answer(200, &[], "") },
        "b.test/open" => {
            answer(200, &[("Access-Control-Allow-Origin", "*"), ("X-Secret", "s"), ("X-Shown", "yes"), ("Access-Control-Expose-Headers", "X-Shown")], &origin)
        }
        "b.test/closed" => answer(200, &[], "secret"),
        "b.test/user" => {
            answer(200, &[("Access-Control-Allow-Origin", &origin), ("Access-Control-Allow-Credentials", "true")], &format!("cookies {}", m.cookies))
        }
        "b.test/api" if m.method == "OPTIONS" => {
            answer(204, &[("Access-Control-Allow-Origin", &origin), ("Access-Control-Allow-Methods", "PUT"), ("Access-Control-Allow-Headers", "x-key")], "")
        }
        "b.test/api" => answer(200, &[("Access-Control-Allow-Origin", &origin)], &format!("{} {}", m.method, header(m, "x-key").unwrap_or("-"))),
        "b.test/to-c" => answer(302, &[("Location", "https://c.test/x"), ("Access-Control-Allow-Origin", "*")], ""),
        "c.test/x" => answer(200, &[("Access-Control-Allow-Origin", "null")], &origin),
        _ => return Err("no such server".into()),
    })
}

fn get(url: &str) -> Request {
    Request { method: "GET".into(), url: url.into(), ..Request::default() }
}

fn run(r: &Request) -> (Result<Response, String>, Vec<Message>) {
    let mut sent = Vec::new();
    let got = fetch::run(r, PAGE, &mut |m| {
        sent.push(m.clone());
        server(m)
    });
    (got, sent)
}

fn text(r: &Response) -> &str {
    std::str::from_utf8(&r.body).unwrap()
}

#[test]
fn the_own_site_answers() {
    let (r, sent) = run(&get("https://a.test/hello"));
    let r = r.unwrap();
    assert_eq!((r.kind, r.status, text(&r)), ("basic", 200, "hello"));
    assert!(sent[0].cookies && header(&sent[0], "origin").is_none());
    assert!(r.headers.iter().all(|h| h.0 != "set-cookie"), "{:?}", r.headers);
    let (r, _) = run(&Request { credentials: Credentials::Omit, ..get("https://a.test/to-hello") });
    let r = r.unwrap();
    assert_eq!((r.url.as_str(), r.redirected), ("https://a.test/hello", true));
}

#[test]
fn other_sites_must_agree() {
    let (r, sent) = run(&get("https://b.test/open"));
    let r = r.unwrap();
    assert_eq!((r.kind, text(&r)), ("cors", "https://a.test"));
    assert!(!sent[0].cookies);
    let names: Vec<&str> = r.headers.iter().map(|h| h.0.as_str()).collect();
    assert!(names.contains(&"x-shown") && !names.contains(&"x-secret"), "{names:?}");
    assert!(run(&get("https://b.test/closed")).0.is_err());
    // A star is not enough where cookies are sent.
    let with = |url| Request { credentials: Credentials::Include, ..get(url) };
    assert!(run(&with("https://b.test/open")).0.is_err());
    assert_eq!(text(&run(&with("https://b.test/user")).0.unwrap()), "cookies true");
    assert!(run(&Request { mode: Mode::SameOrigin, ..get("https://b.test/open") }).0.is_err());
    // The other mode sends it, but does not say what came.
    let (r, sent) = run(&Request { mode: Mode::NoCors, ..get("https://b.test/closed") });
    let r = r.unwrap();
    assert_eq!((r.kind, r.status, r.body.len(), r.url.as_str(), sent.len()), ("opaque", 0, 0, "", 1));
}

#[test]
fn unusual_requests_ask_first() {
    let mut r = Request { method: "PUT".into(), headers: vec![("X-Key".into(), "k".into())], ..get("https://b.test/api") };
    let (got, sent) = run(&r);
    assert_eq!(text(&got.unwrap()), "PUT k");
    assert_eq!(sent.iter().map(|m| m.method.as_str()).collect::<Vec<_>>(), ["OPTIONS", "PUT"]);
    assert_eq!(header(&sent[0], "access-control-request-method"), Some("PUT"));
    assert_eq!(header(&sent[0], "access-control-request-headers"), Some("x-key"));
    assert!(!sent[0].cookies && header(&sent[0], "x-key").is_none());
    // What was not allowed is not sent.
    r.headers.push(("X-Other".into(), "1".into()));
    let (got, sent) = run(&r);
    assert!(got.is_err() && sent.len() == 1);
    r.headers.clear();
    r.method = "DELETE".into();
    let (got, sent) = run(&r);
    assert!(got.is_err() && sent.len() == 1);
    // The own site is not asked.
    assert_eq!(run(&Request { method: "PUT".into(), ..get("https://a.test/echo") }).1.len(), 1);
}

#[test]
fn redirects_keep_to_the_rules() {
    assert_eq!(text(&run(&get("https://a.test/to-b")).0.unwrap()), "https://a.test");
    // Over a third site nobody knows who asked.
    assert_eq!(text(&run(&get("https://b.test/to-c")).0.unwrap()), "null");
    let (r, sent) = run(&get("https://a.test/loop"));
    assert!(r.is_err() && sent.len() <= 21, "{}", sent.len());
    assert!(run(&Request { redirect: Redirect::Error, ..get("https://a.test/to-hello") }).0.is_err());
    let r = run(&Request { redirect: Redirect::Manual, ..get("https://a.test/to-hello") }).0.unwrap();
    assert_eq!((r.kind, r.status), ("opaqueredirect", 0));
}

#[test]
fn what_must_not_be_sent_is_not() {
    for url in ["http://a.test/hello", "file:///home/x", "ftp://a.test/x", "nonsense", ""] {
        let (r, sent) = run(&get(url));
        assert!(r.is_err() && sent.is_empty(), "{url}");
    }
    for method in ["TRACE", "connect", "A B", ""] {
        assert!(run(&Request { method: method.into(), ..get("https://a.test/echo") }).0.is_err(), "{method}");
    }
    let headers = [("Cookie", "x"), ("Host", "x"), ("Origin", "https://b.test"), ("Sec-A", "x"), ("X-Ok", "1"), ("X-Bad", "a\r\nHost: b"), ("Referer", "x")];
    let r = Request { method: "POST".into(), headers: headers.map(|(k, v)| (k.into(), v.into())).to_vec(), ..get("https://a.test/echo") };
    let (_, sent) = run(&r);
    assert_eq!(sent[0].headers, [("X-Ok".to_string(), "1".to_string()), ("Origin".into(), "https://a.test".into())]);
    assert!(run(&get("https://a.test/large")).0.unwrap_err().contains("large"));
    let (r, sent) = run(&Request { method: "POST".into(), body: vec![0; fetch::MAX_BODY + 1], ..get("https://a.test/echo") });
    assert!(r.is_err() && sent.is_empty());
    let r = run(&get("data:text/plain,a%20b")).0.unwrap();
    assert_eq!(text(&r), "a b");
}

fn page(html: &str) -> ScriptHost {
    let mut h = ScriptHost::new(parse_html(html, &Limits::default()), PAGE, (800, 600), 1_000_000.0);
    h.run_scripts(&mut |_| None);
    h
}

fn eval(h: &mut ScriptHost, src: &str) -> String {
    h.it.steps = 0;
    match h.it.run(src) {
        Ok(v) => h.it.to_display_string(&v),
        Err(e) => format!("!{}", h.it.describe_error(&e)),
    }
}

/// Answers the page until it asks for nothing more.
fn serve(h: &mut ScriptHost) {
    for _ in 0..50 {
        let all = h.take_requests();
        if all.is_empty() {
            return;
        }
        for r in all {
            let got = fetch::run(&r, PAGE, &mut |m| server(m));
            h.finish_request(r.id, got);
        }
    }
    panic!("the page asks for ever");
}

/// Runs an async function, serves it, and gives what it returned.
fn ask(body: &str) -> String {
    let mut h = page("<body></body>");
    eval(&mut h, &format!("var out = 'nothing'; (async () => {{ {body} }})().then(v => out = String(v), e => out = e.name + ': ' + e.message)"));
    serve(&mut h);
    eval(&mut h, "out")
}

#[test]
fn fetch_in_a_page() {
    for (src, want) in [
        (
            "const r = await fetch('/hello'); return [r.ok, r.status, r.statusText, r.type, r.url, r.headers.get('x-one'), r.headers.get('set-cookie'), await r.text(), r.bodyUsed]",
            "true,200,OK,basic,https://a.test/hello,1,,hello,true",
        ),
        ("return (await (await fetch('/json')).json()).items[2]", "สาม"),
        ("const r = await fetch('/missing'); return [r.ok, r.status]", "false,404"),
        (
            "return await (await fetch('/echo', { method: 'post', body: new URLSearchParams({ a: '1 2' }) })).text()",
            "POST application/x-www-form-urlencoded;charset=UTF-8 a=1+2",
        ),
        ("return await (await fetch(new Request('/echo', { method: 'PUT', headers: { 'Content-Type': 'text/x' }, body: 'b' }))).text()", "PUT text/x b"),
        (
            "const f = new FormData(); f.append('k', 'v'); f.append('f', new File(['data'], 'n.txt', { type: 'text/plain' })); const t = await (await fetch('/echo', { method: 'POST', body: f })).text(); return [t.startsWith('POST multipart/form-data; boundary='), t.includes('name=\"k\"'), t.includes('filename=\"n.txt\"'), t.includes('data')]",
            "true,true,true,true",
        ),
        ("await fetch('https://b.test/closed')", "TypeError: Failed to fetch"),
        ("await fetch('http://a.test/hello')", "TypeError: Failed to fetch"),
        ("await fetch('/large')", "TypeError: Failed to fetch"),
        ("const r = await fetch('https://b.test/closed', { mode: 'no-cors' }); return [r.type, r.status, r.ok]", "opaque,0,false"),
        ("return await (await fetch('https://b.test/api', { method: 'PUT', headers: { 'X-Key': 'k' } })).text()", "PUT k"),
        (
            "const r = await fetch('/hello'); const c = r.clone(); return [await r.text(), await c.text(), await r.text().catch(e => e.name)]",
            "hello,hello,TypeError",
        ),
        ("const b = await (await fetch('/hello')).blob(); return [b.size, b.type, await b.slice(1, 3).text()]", "5,text/plain,el"),
        ("const [a, b] = await Promise.all([fetch('/hello'), fetch('/json')]); return [a.status, b.headers.get('Content-Type')]", "200,application/json"),
        ("return new Uint8Array(await (await fetch('/hello')).arrayBuffer())[0]", "104"),
        (
            "const r = (await fetch('/hello')).body.getReader(); const a = await r.read(); const b = await r.read(); return [new TextDecoder().decode(a.value), a.done, b.done]",
            "hello,false,true",
        ),
        ("return [new Headers([['b', '1'], ['A', '2'], ['b', '3']])].map(h => [...h].join(';'))", "a,2;b,1, 3"),
    ] {
        assert_eq!(ask(src), want, "{src}");
    }
}

#[test]
fn a_request_can_be_given_up() {
    let mut h = page("<body></body>");
    eval(
        &mut h,
        "var log = []; const c = new AbortController(); fetch('/hello', { signal: c.signal }).then(() => log.push('came'), e => log.push(e.name)); fetch('/json', { signal: AbortSignal.abort() }).catch(e => log.push('at once ' + e.name))",
    );
    let all = h.take_requests();
    assert_eq!(all.len(), 1, "one that is given up from the start is never asked for");
    eval(&mut h, "c.abort()");
    assert_eq!(h.take_aborted(), [all[0].id]);
    // An answer that was on its way changes nothing.
    h.finish_request(all[0].id, fetch::run(&all[0], PAGE, &mut |m| server(m)));
    assert_eq!(eval(&mut h, "log.sort().join()"), "AbortError,at once AbortError");
    // One that was not even taken.
    eval(&mut h, "const d = new AbortController(); fetch('/hello', { signal: d.signal }).catch(() => {}); d.abort()");
    assert!(h.take_requests().is_empty() && h.take_aborted().is_empty());
    h.finish_request(999, Err("unknown".into()));
}

#[test]
fn a_page_cannot_ask_without_end() {
    let mut h = page("<body></body>");
    eval(&mut h, "var no = 0; for (let i = 0; i < 1000; i++) fetch('/hello').catch(() => no++)");
    let count = h.take_requests().len();
    assert_eq!(count, 200);
    for _ in 0..20 {
        h.tick(2_000_000.0);
    }
    assert_eq!(eval(&mut h, "no"), "800");
}

#[test]
fn xml_http_requests() {
    let mut h = page("<body></body>");
    eval(
        &mut h,
        "var log = [];
         const x = new XMLHttpRequest(); x.open('GET', '/json'); x.responseType = 'json';
         x.onreadystatechange = () => log.push(x.readyState); x.onload = () => log.push('load ' + x.status + ' ' + x.response.items.length + ' ' + x.getResponseHeader('content-type'));
         x.addEventListener('loadend', () => log.push('end')); x.send();
         const y = new XMLHttpRequest(); y.open('GET', 'https://b.test/closed'); y.onerror = () => log.push('error ' + y.status); y.send();
         const z = new XMLHttpRequest(); z.open('POST', '/echo'); z.setRequestHeader('Content-Type', 'text/z'); z.onload = () => log.push(z.responseText); z.send('body');",
    );
    serve(&mut h);
    assert_eq!(eval(&mut h, "log.join('|')"), "2|3|4|load 200 3 application/json|end|error 0|POST text/z body");
}

const MODULES: [(&str, &str); 9] = [
    (
        "https://a.test/dir/main.js",
        "import { a } from './a.js'; import b, * as all from '/lib/b.js'; import 'pkg/x.js'; log.push('main ' + a + b + Object.keys(all))",
    ),
    ("https://a.test/dir/a.js", "import b from '/lib/b.js'; export const a = 'a' + b; log.push('a')"),
    ("https://a.test/lib/b.js", "export default 'b'; export const c = 1; log.push('b')"),
    ("https://a.test/vendor/x.js", "log.push('x ' + import.meta.url)"),
    ("https://a.test/dir/later.js", "import './a.js'; export default 'later'"),
    (
        "https://a.test/dir/one.js",
        "import { two } from './two.js'; export function one() { return 'one' } export const both = () => one() + two(); log.push(both())",
    ),
    ("https://a.test/dir/two.js", "import { one } from './one.js'; export function two() { return 'two ' + one() }"),
    ("https://a.test/dir/broken.js", "import x from './none.js'"),
    ("https://a.test/dir/wrong.js", "let = = 1"),
];

/// Loads modules until no more are wanted; the last one asked for comes first.
fn load(h: &mut ScriptHost) -> Vec<String> {
    let mut asked = Vec::new();
    loop {
        let all = h.take_modules();
        if all.is_empty() {
            return asked;
        }
        for u in all.into_iter().rev() {
            let text = MODULES.iter().find(|m| m.0 == u).map(|m| (m.0, m.1));
            h.finish_module(&u, text);
            asked.push(u);
        }
        assert!(asked.len() < 50, "{asked:?}");
    }
}

#[test]
fn modules_run_in_their_order_before_the_page_is_ready() {
    let mut h = page(
        r#"<script type=importmap>{"imports": {"pkg/": "/vendor/"}}</script>
        <script>var log = []; document.addEventListener('DOMContentLoaded', () => log.push('ready')); window.onload = () => log.push('load ' + document.readyState)</script>
        <script type=module src=main.js></script><script type=module>log.push('inline ' + typeof await_ + ' ' + (this === undefined)); import { a } from './a.js'; var await_</script>
        <script nomodule>log.push('old')</script><script>log.push('classic')</script>"#,
    );
    assert_eq!(eval(&mut h, "log.join()"), "classic");
    let asked = load(&mut h);
    assert_eq!(asked.iter().filter(|u| u.ends_with("/a.js")).count(), 1, "{asked:?}");
    assert_eq!(eval(&mut h, "log.join('|')"), "classic|b|a|x https://a.test/vendor/x.js|main abbc,default|inline undefined true|ready|load complete");
}

#[test]
fn modules_that_need_each_other_or_fail() {
    let mut h = page(
        "<script>var log = []; window.onload = () => log.push('load')</script><script type=module src=one.js></script><script type=module src=broken.js onerror=\"log.push('error')\"></script><script type=module src=wrong.js></script><script type=module>log.push('last')</script>",
    );
    load(&mut h);
    assert_eq!(eval(&mut h, "log.join('|')"), "onetwo one|error|last|load");
    let console = h.take_console().join("\n");
    assert!(console.contains("none.js") && console.contains("SyntaxError"), "{console}");
}

#[test]
fn modules_that_are_imported_later() {
    let mut h = page("<body></body>");
    eval(
        &mut h,
        "var log = []; import('./later.js').then(m => log.push(m.default)); import('./later.js').then(m => log.push('again ' + m.default)); import('./none.js').catch(e => log.push(e.name)); import('bare').catch(e => log.push('bare ' + e.name))",
    );
    load(&mut h);
    assert_eq!(eval(&mut h, "log.sort().join('|')"), "TypeError|a|again later|b|bare TypeError|later");
    // One that a script puts into the page.
    eval(
        &mut h,
        "log = []; const s = document.createElement('script'); s.type = 'module'; s.src = 'two.js'; s.onload = () => log.push('loaded'); document.head.append(s)",
    );
    load(&mut h);
    assert_eq!(eval(&mut h, "log.join('|')"), "onetwo one|loaded");
}

#[test]
fn scripts_say_whether_they_run_in_order() {
    let mut h = page(
        "<script>for (const [src, wait] of [['1.js', true], ['2.js', false]]) { const s = document.createElement('script'); s.src = src; if (wait) s.async = false; document.head.append(s) }</script>",
    );
    let all = h.take_scripts();
    assert_eq!(all.iter().map(|w| (w.src.as_str(), w.in_order)).collect::<Vec<_>>(), [("1.js", true), ("2.js", false)]);
}

#[test]
fn streams() {
    let get = "const all = async (s) => { const o = []; for await (const x of s) o.push(x); return o.join() };";
    for (src, want) in [
        ("const s = new ReadableStream({ start(c) { c.enqueue('a'); c.enqueue('b'); c.close(); } }); return await all(s)", "a,b"),
        // What Next.js does: the pieces come later, from scripts further down.
        (
            "let c; const r = new ReadableStream({ start(x) { c = x; } }).getReader(); const p = r.read(); c.enqueue(new TextEncoder().encode('x')); c.close(); return [(await p).value[0], (await r.read()).done, await r.closed]",
            "120,true,",
        ),
        (
            "let n = 0; const s = new ReadableStream({ pull(c) { c.enqueue(n++); if (n > 3) c.close(); } }, { highWaterMark: 0 }); return [n, await all(s)]",
            "0,0,1,2,3",
        ),
        ("const s = new ReadableStream({ pull(c) { throw new RangeError('no'); } }); return await all(s)", "RangeError: no"),
        ("let c; const s = new ReadableStream({ start(x) { c = x; } }); const p = all(s); c.error(new Error('bad')); return await p", "Error: bad"),
        ("let why; const s = new ReadableStream({ cancel(w) { why = w; } }); await s.cancel('w'); return [why, await all(s)]", "w,"),
        (
            "const s = new ReadableStream(); s.getReader(); return [s.locked, await s.cancel().catch(e => e.name), (() => { try { s.getReader() } catch (e) { return e.name } })()]",
            "true,TypeError,TypeError",
        ),
        (
            "const s = new ReadableStream({ start(c) { c.enqueue(1); c.enqueue(2); c.close(); } }); const [a, b] = s.tee(); return [await all(a), await all(b)].join('|')",
            "1,2|1,2",
        ),
        ("return await all(ReadableStream.from([1, Promise.resolve(2)]))", "1,2"),
        (
            "const got = []; await new ReadableStream({ start(c) { c.enqueue(1); c.enqueue(2); c.close(); } }).pipeTo(new WritableStream({ write(v) { got.push(v); }, close() { got.push('end'); } })); return got",
            "1,2,end",
        ),
        (
            "let why; const e = await new ReadableStream({ start(c) { c.enqueue(1); }, cancel(w) { why = w.message; } }).pipeTo(new WritableStream({ write() { throw new Error('full'); } })).catch(e => e.message); return [e, why]",
            "full,full",
        ),
        (
            "const t = new TransformStream({ transform(v, c) { c.enqueue(v * 2); }, flush(c) { c.enqueue('z'); } }); return await all(ReadableStream.from([1, 2, 3]).pipeThrough(t))",
            "2,4,6,z",
        ),
        ("const t = new TransformStream(); const w = t.writable.getWriter(); w.write('a'); w.write('b'); w.close(); return await all(t.readable)", "a,b"),
        ("return await all(ReadableStream.from([1]).pipeThrough(new TransformStream({ transform() { throw new Error('t'); } })))", "Error: t"),
        // A character that is cut in two.
        (
            "const b = new TextEncoder().encode('\\ufeffกข'); const cut = [b.slice(0, 2), b.slice(2, 5), b.slice(5)]; return await all(ReadableStream.from(cut).pipeThrough(new TextDecoderStream()))",
            "กข",
        ),
        (
            "const d = new TextDecoder(); return [d.decode(new Uint8Array([0xe0, 0xb8]), { stream: true }), d.decode(new Uint8Array([0x81])), d.decode(new Uint8Array([97]))]",
            ",ก,a",
        ),
        ("const b = await all(ReadableStream.from(['\\ud83d', '\\ude00']).pipeThrough(new TextEncoderStream())); return b", "240,159,152,128"),
        // Bodies.
        ("return await new Response(ReadableStream.from([new Uint8Array([104]), new Uint8Array([105])])).text()", "hi"),
        (
            "const r = new Response(ReadableStream.from([new Uint8Array([104])])); const c = r.clone(); return [await r.text(), await c.text(), r.bodyUsed]",
            "h,h,true",
        ),
        ("return await new Response(ReadableStream.from(['text'])).text()", "TypeError: a body is made of pieces of type Uint8Array"),
        (
            "const r = await fetch('/hello'); const s = r.body; return [s === r.body, r.bodyUsed, await all(s.pipeThrough(new TextDecoderStream())), r.bodyUsed, await r.text().catch(e => e.name)]",
            "true,false,hello,true,TypeError",
        ),
        ("return [await all(new Blob(['ab']).stream()), new Response(null).body, new Response('').body !== null]", "97,98,,true"),
        (
            "const w = new WritableStream({ write() {} }).getWriter(); const d = w.desiredSize; w.write(1); const e = w.desiredSize; await w.ready; await w.close(); return [d, e, await w.closed, await w.write(2).catch(e => e.name)]",
            "1,0,,TypeError",
        ),
    ] {
        assert_eq!(ask(&format!("{get} {src}")), want, "{src}");
    }
}
