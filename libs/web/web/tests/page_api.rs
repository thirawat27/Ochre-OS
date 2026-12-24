//! The interfaces pages use. The results of the tables were compared with
//! those of Chrome on the same markup.

use web::{Limits, NodeId, ScriptHost, parse_html};

fn page(html: &str) -> ScriptHost {
    ScriptHost::new(parse_html(html, &Limits::default()), "http://example.test/dir/page.html?q=1#top", (800, 600), 1_000_000.0)
}

fn eval(h: &mut ScriptHost, src: &str) -> String {
    match h.it.run(src) {
        Ok(v) => h.it.to_display_string(&v),
        Err(e) => format!("!{}", h.it.describe_error(&e)),
    }
}

fn find(h: &ScriptHost, id: &str) -> NodeId {
    h.doc().descendants(0).find(|&n| h.doc().attr(n, "id") == Some(id)).unwrap()
}

/// Each script runs in a new copy of the page.
fn check(html: &str, cases: &[(&str, &str)]) {
    for (src, want) in cases {
        let mut h = page(html);
        assert_eq!(eval(&mut h, src), *want, "{src}");
        assert!(h.take_console().is_empty(), "{src}");
    }
}

const LIST: &str = r#"<body><ul id="l"><li id="a">a</li><li id="b">b</li><li id="c">c</li></ul><p id="p" class="x y">t<b>u</b></p></body>"#;

#[test]
fn trees_are_changed_like_in_browsers() {
    check(
        LIST,
        &[
            (r##"b.before('1', c); l.textContent"##, "a1cb"),
            (r##"a.after(c, '-'); l.textContent"##, "ac-b"),
            (r##"b.replaceWith(c, 'x'); l.textContent"##, "acx"),
            (r##"b.replaceWith(a, b); l.textContent"##, "abc"),
            (r##"b.after(b); l.textContent"##, "abc"),
            (r##"l.append(a, a); l.textContent"##, "bca"),
            (r##"l.prepend('0', c); l.textContent"##, "0cab"),
            (r##"l.replaceChildren(b, 'z'); l.innerHTML"##, r##"<li id="b">b</li>z"##),
            (r##"l.insertBefore(b, b); l.textContent"##, "abc"),
            (r##"l.insertBefore(a, null); l.textContent"##, "bca"),
            (r##"l.replaceChild(c, a); l.textContent"##, "cb"),
            (
                r##"const f = document.createDocumentFragment(); f.append(c, 'q', a); l.appendChild(f); l.textContent + f.childNodes.length + f.nodeType"##,
                "bcqa011",
            ),
            (
                r##"p.insertAdjacentHTML('beforebegin', '<i>1</i>'); p.insertAdjacentHTML('afterbegin', '<i>2</i>'); p.insertAdjacentHTML('beforeend', '<i>3</i>'); p.insertAdjacentHTML('afterend', '<i>4</i>5'); [p.previousSibling.outerHTML, p.innerHTML, p.nextSibling.outerHTML, p.nextSibling.nextSibling.data].join()"##,
                "<i>1</i>,<i>2</i>t<b>u</b><i>3</i>,<i>4</i>,5",
            ),
            (
                r##"p.insertAdjacentElement('afterbegin', a) === a && p.insertAdjacentText('beforeend', '<') === undefined && p.innerHTML"##,
                r##"<li id="a">a</li>t<b>u</b>&lt;"##,
            ),
            (r##"try { p.insertAdjacentHTML('middle', '') } catch (e) { e.name }"##, "SyntaxError"),
            (r##"try { a.appendChild(l) } catch (e) { e.name + (e instanceof DOMException) }"##, "HierarchyRequestErrortrue"),
            (r##"try { l.insertBefore(p, p.firstChild) } catch (e) { e.name }"##, "NotFoundError"),
            (r##"try { l.removeChild(p) } catch (e) { e.name }"##, "NotFoundError"),
            (r##"p.outerHTML = '<u>1</u>2'; document.body.lastChild.data + document.querySelector('u').outerHTML"##, "2<u>1</u>"),
            (
                r##"const c1 = p.cloneNode(true), c2 = p.cloneNode(); [c1.outerHTML, c2.outerHTML, c1.isConnected, c1.parentNode].join()"##,
                r##"<p id="p" class="x y">t<b>u</b></p>,<p id="p" class="x y"></p>,false,"##,
            ),
            (r##"const t = document.createElement('table'); t.innerHTML = '<tr><td>1</table>'; t.innerHTML"##, "<tbody><tr><td>1</td></tr></tbody>"),
            (r##"const t = document.createElement('tbody'); t.innerHTML = '<tr><td>1<td>2'; t.innerHTML + t.rows?.length"##, "<tr><td>1</td><td>2</td></tr>1"),
            (r##"const t = document.createElement('tr'); t.innerHTML = '<td>1<th>2'; t.cells.length"##, "2"),
            (
                r##"const t = document.createElement('template'); t.innerHTML = '<tr><td>x</td></tr>'; const r = t.content.firstChild.cloneNode(true); [r.tagName, t.childNodes.length, t.content.nodeName, t.innerHTML].join()"##,
                "TR,0,#document-fragment,<tr><td>x</td></tr>",
            ),
            (r##"const t = document.createElement('textarea'); t.innerHTML = '<b>'; t.value"##, "<b>"),
            (r##"p.normalize(); p.append('1', '2'); p.normalize(); p.lastChild.data"##, "12"),
            (
                r##"[a.compareDocumentPosition(b), b.compareDocumentPosition(a), l.compareDocumentPosition(a), a.compareDocumentPosition(l), a.compareDocumentPosition(a)].join()"##,
                "4,2,20,10,0",
            ),
            (
                r##"[l.children.length, l.firstElementChild.id, l.lastElementChild.id, a.nextElementSibling.id, c.previousElementSibling.id, l.childElementCount, a.getRootNode() === document].join()"##,
                "3,a,c,b,b,3,true",
            ),
            (
                r##"[a instanceof HTMLElement, a instanceof HTMLLIElement, a instanceof HTMLInputElement, document instanceof Node, a.firstChild instanceof Text, new Image() instanceof HTMLImageElement].join()"##,
                "true,true,false,true,true,true",
            ),
            (
                r##"[a.ownerDocument === document, a.nodeType === Node.ELEMENT_NODE, String(document.createComment('x').nodeType), l.querySelectorAll('li').item(1).id, l.children.namedItem('c').id].join()"##,
                "true,true,8,b,c",
            ),
            (r##"let s = ''; l.querySelectorAll('li').forEach((e, i) => s += e.id + i); s + [...l.children].length"##, "a0b1c23"),
        ],
    );
}

#[test]
fn attributes_classes_styles_and_data() {
    check(
        r#"<body><p id="p" class="x y" style="color: red; background: url('a;b')" data-user-name="n"></p><a id="k" href="../x?y#z">l</a><input id="i"><input id="n" type="checkbox"><button id="u"></button></body>"#,
        &[
            (
                r##"p.classList.add('x', 'z'); p.classList.toggle('y'); p.classList.replace('x', 'w'); [p.className, p.classList.contains('w'), p.classList.length, [...p.classList].join('+')].join()"##,
                "w z,true,2,w+z",
            ),
            (r##"[p.classList.toggle('y', true), p.classList.toggle('q', false), p.className].join()"##, "true,false,x y"),
            (r##"try { p.classList.add('a b') } catch (e) { e.name }"##, "InvalidCharacterError"),
            (r##"try { p.classList.add('') } catch (e) { e.name }"##, "SyntaxError"),
            (r##"[p.style.color, p.style.length > 1, p.style.getPropertyValue('color')].join()"##, "red,true,red"),
            (
                r##"p.setAttribute('style', ''); p.style.color = 'blue'; p.style.marginTop = '2px'; p.style.setProperty('--my-x', '1', 'important'); p.getAttribute('style')"##,
                "color: blue; margin-top: 2px; --my-x: 1 !important;",
            ),
            (
                r##"p.style.cssText = 'top: 1px; left: 2px !important'; p.style.top = ''; [p.getAttribute('style'), p.style.getPropertyPriority('left'), p.style.removeProperty('left'), p.style.length].join()"##,
                "left: 2px !important;,important,2px,0",
            ),
            (r##"p.setAttribute('style', 'top: 5px'); p.style.top"##, "5px"),
            (r##"[p.style === p.style, 'color' in p.style, p.classList === p.classList, p.dataset === p.dataset].join()"##, "true,true,true,true"),
            (
                r##"p.dataset.fooBar = 1; delete p.dataset.userName; [p.getAttribute('data-foo-bar'), p.hasAttribute('data-user-name'), Object.keys(p.dataset), 'fooBar' in p.dataset, p.dataset.none].join()"##,
                "1,false,fooBar,true,",
            ),
            (r##"[k.href, k.getAttribute('href'), k.pathname, k.search, k.hash, k.host].join()"##, "http://example.test/x?y#z,../x?y#z,/x,?y,#z,example.test"),
            (r##"[i.type, u.type, n.value, i.value === '', i.maxLength, p.tabIndex, i.tabIndex, p.hidden].join()"##, "text,submit,on,true,-1,-1,0,false"),
            (
                r##"i.disabled = true; p.hidden = 1; i.required = false; [i.outerHTML, p.hasAttribute('hidden')].join()"##,
                r##"<input id="i" disabled="">,true"##,
            ),
            (
                r##"[p.toggleAttribute('q'), p.toggleAttribute('q'), p.toggleAttribute('r', false), k.getAttributeNames(), k.attributes.length, k.attributes.href.value, k.attributes[0].name].join()"##,
                "true,false,false,id,href,2,../x?y#z,id",
            ),
            (r##"n.click(); const x = n.checked; n.addEventListener('click', e => e.preventDefault()); n.click(); [x, n.checked].join()"##, "true,true"),
        ],
    );
}

#[test]
fn forms_and_their_controls() {
    let form = r#"<body><form id="f" action="/go"><input id="t" name="t" value="1"><input type="radio" id="r1" name="r" value="1" checked><input type="radio" id="r2" name="r" value="2"><select id="s" name="s"><option value="1">one<option value="2" selected>two<option>three</select><textarea id="x" name="x">tx</textarea><button id="b">go</button></form><label id="lb" for="t"></label></body>"#;
    check(
        form,
        &[
            (
                r##"[f.elements.length, f.elements.t.id, t.form === f, lb.control === t, f.action, f.method].join()"##,
                "6,t,true,true,http://example.test/go,get",
            ),
            (r##"[s.value, s.selectedIndex, s.options.length, s.options[2].value, s.selectedOptions[0].text, s.type].join()"##, "2,1,3,three,two,select-one"),
            (r##"s.selectedIndex = 0; const a = s.value; s.value = 'three'; [a, s.selectedIndex, s.options[2].selected].join()"##, "1,2,true"),
            (r##"r2.checked = true; [r1.checked, r2.checked].join()"##, "false,true"),
            (r##"const l = []; f.addEventListener('change', e => l.push(e.target.id)); r2.click(); r2.click(); [r1.checked, l].join()"##, "false,r2"),
            (r##"t.value = '9'; x.value = 'q'; r2.checked = true; s.value = '1'; f.reset(); [t.value, x.value, r1.checked, s.value].join()"##, "1,tx,true,2"),
            (r##"t.focus(); const a = document.activeElement.id; t.blur(); [a, document.activeElement === document.body].join()"##, "t,true"),
            (r##"const o = new Option('txt', 'v'); s.append(o); s.value = 'v'; s.selectedOptions[0].text"##, "txt"),
        ],
    );
    let mut h = page(form);
    eval(&mut h, "f.addEventListener('submit', e => { if (t.value === '1') e.preventDefault() }, {once: true}); b.click()");
    assert!(h.take_submits().is_empty());
    eval(&mut h, "b.click(); f.submit()");
    let f = find(&h, "f");
    let b = find(&h, "b");
    assert_eq!(h.take_submits(), [(f, Some(b))]);
    let t = find(&h, "t");
    eval(&mut h, "t.focus()");
    assert_eq!((h.take_focus(), h.take_focus()), (Some(Some(t)), None));
    // A radio button the user picks clears the others for scripts.
    let r2 = find(&h, "r2");
    h.set_checked(r2, true);
    assert_eq!(eval(&mut h, "[r1.checked, r2.checked].join()"), "false,true");
    assert_eq!(h.checked(r2), None);
}

#[test]
fn events_go_down_and_up() {
    check(
        LIST,
        &[
            (
                r##"const o = []; const on = (t, n) => { for (const c of [false, true]) t.addEventListener('k', e => o.push(n + (c ? 'c' : 'b') + e.eventPhase), c) }; on(window, 'w'); on(document, 'd'); on(l, 'l'); on(a, 'a'); a.dispatchEvent(new Event('k', {bubbles: true})); o.join()"##,
                "wc1,dc1,lc1,ac2,ab2,lb3,db3,wb3",
            ),
            (r##"let n = 0; l.addEventListener('k', () => n++); a.dispatchEvent(new Event('k')); n"##, "0"),
            (
                r##"let n = ''; l.addEventListener('k', e => { n += 1; e.stopPropagation() }, true); a.addEventListener('k', () => n += 2); a.dispatchEvent(new Event('k', {bubbles: true})); n"##,
                "1",
            ),
            (
                r##"let n = ''; a.addEventListener('k', e => { n += 1; e.stopImmediatePropagation() }); a.addEventListener('k', () => n += 2); a.dispatchEvent(new Event('k')); n"##,
                "1",
            ),
            (
                r##"let n = 0; const f = () => n++; a.addEventListener('k', f, {once: true}); a.addEventListener('k', f, true); a.addEventListener('k', f, true); for (let i = 0; i < 3; i++) a.dispatchEvent(new Event('k')); a.removeEventListener('k', f, true); a.dispatchEvent(new Event('k')); n"##,
                "4",
            ),
            (
                r##"let s = ''; const g = () => s += 'g'; a.addEventListener('k', () => { s += 'f'; a.removeEventListener('k', g); a.addEventListener('k', () => s += 'n') }); a.addEventListener('k', g); a.dispatchEvent(new Event('k')); s"##,
                "f",
            ),
            (
                r##"a.addEventListener('k', e => e.preventDefault()); [a.dispatchEvent(new Event('k', {cancelable: true})), a.dispatchEvent(new Event('k'))].join()"##,
                "false,true",
            ),
            (r##"a.addEventListener('k', e => e.preventDefault(), {passive: true}); a.dispatchEvent(new Event('k', {cancelable: true}))"##, "true"),
            (
                r##"a.onk2 = 1; a.onclick = e => false; const e = new MouseEvent('click', {bubbles: true, cancelable: true, clientX: 7}); [a.dispatchEvent(e), e.clientX, e.defaultPrevented, e instanceof UIEvent, e.currentTarget, e.target === a].join()"##,
                "false,7,true,true,,true",
            ),
            (
                r##"let r; l.addEventListener('my', e => r = e.detail.v + e.type + (e.target === b) + e.composedPath().length); b.dispatchEvent(new CustomEvent('my', {detail: {v: 5}, bubbles: true})); r"##,
                "5mytrue6",
            ),
            (
                r##"let r = ''; const h = {handleEvent(e) { r = (this === h) + e.type }}; a.addEventListener('k', h); a.dispatchEvent(new Event('k')); r"##,
                "truek",
            ),
            (
                r##"class T extends EventTarget {}; const t = new T(); let r = 0; t.addEventListener('k', e => r = e.target === t, {once: true}); t.dispatchEvent(new Event('k')); const x = r; r = 0; t.dispatchEvent(new Event('k')); [x, r].join()"##,
                "true,0",
            ),
            (
                r##"a.setAttribute('onclick', 'this.x = event.type'); a.click(); const x = a.x; a.setAttribute('onclick', 'this.x = 2'); a.click(); [x, a.x].join()"##,
                "click,2",
            ),
            (
                r##"const e = document.createEvent('Event'); e.initEvent('k', true, true); let n = 0; l.addEventListener('k', () => n++); a.dispatchEvent(e); n"##,
                "1",
            ),
            (r##"try { a.dispatchEvent({type: 'k'}) } catch (e) { e.name }"##, "TypeError"),
            (
                r##"let r; a.addEventListener('k', e => { try { a.dispatchEvent(e) } catch (x) { r = x.name } }); a.dispatchEvent(new Event('k')); r"##,
                "InvalidStateError",
            ),
        ],
    );
    // Listeners that fail do not stop the others; microtasks run between them.
    let mut h = page(LIST);
    eval(
        &mut h,
        "var s = ''; a.addEventListener('click', () => { Promise.resolve().then(() => s += 'm'); s += 1; throw new Error('no') }); a.addEventListener('click', e => { s += 2 + String(e.isTrusted) + e.button })",
    );
    let a = find(&h, "a");
    assert!(!h.dispatch(a, "click", Some(&[("button", js::Value::Num(3.0))])));
    assert_eq!(eval(&mut h, "s"), "1m2true3");
    assert_eq!(h.take_console(), ["error: Error: no"]);
    // The focus does not bubble.
    eval(&mut h, "s = ''; l.addEventListener('focus', () => s += 'b'); l.addEventListener('focus', () => s += 'c', true)");
    h.dispatch(a, "focus", None);
    assert_eq!(eval(&mut h, "s + document.activeElement.id"), "ca");
}

#[test]
fn addresses_and_history() {
    check(
        "<body>",
        &[
            (
                r##"const u = new URL('../a b?x=1&y=%20#h', 'http://U:p@h.test:80/d/e/f'); [u.href, u.origin, u.host, u.port, u.pathname, u.search, u.hash, u.username, u.password, u.searchParams.get('y') === ' '].join()"##,
                "http://U:p@h.test/d/a%20b?x=1&y=%20#h,http://h.test,h.test,,/d/a%20b,?x=1&y=%20,#h,U,p,true",
            ),
            (
                r##"const u = new URL('http://h.test/'); u.searchParams.append('k', 'a b&ก'); u.hash = 'z'; u.port = '81'; u.pathname = 'q/r'; u.protocol = 'https'; String(u)"##,
                "https://h.test:81/q/r?k=a+b%26%E0%B8%81#z",
            ),
            (
                r##"const u = new URL('http://h.test/?a=1'); const p = u.searchParams; u.search = '?b=2'; [p.get('a'), p.get('b'), u.searchParams === p].join()"##,
                ",2,true",
            ),
            (r##"try { new URL('/x') } catch (e) { e.name + URL.canParse('x:y') }"##, "TypeErrortrue"),
            (
                r##"const p = new URLSearchParams('?a=1&b=2&a=3&c=%zz+'); p.delete('b'); p.set('a', '9'); p.append('d', '~*'); [p, p.has('b'), p.size, [...p.keys()].join('')].join('|')"##,
                "a=9&c=%25zz+&d=%7E*|false|3|acd",
            ),
            (
                r##"const p = new URLSearchParams([['b', 1], ['a', 2], ['b', 0]]); p.sort(); [p, new URLSearchParams({x: 'y z'}), p.getAll('b')].join('|')"##,
                "a=2&b=1&b=0|x=y+z|1,0",
            ),
            (
                r##"[location.href, location.origin, location.search, location.hash, location.port, String(location) === document.URL].join()"##,
                "http://example.test/dir/page.html?q=1#top,http://example.test,?q=1,#top,,true",
            ),
            (r##"history.pushState({n: 1}, '', '../new?z'); [location.href, history.state.n, history.length].join()"##, "http://example.test/new?z,1,2"),
            (r##"try { history.pushState(null, '', 'http://other.test/') } catch (e) { e.name }"##, "SecurityError"),
        ],
    );
    let mut h = page("<body>");
    eval(
        &mut h,
        "var s = []; addEventListener('popstate', e => s.push(e.state?.n ?? 'null')); addEventListener('hashchange', e => s.push(new URL(e.newURL).hash)); history.pushState({n: 1}, '', '/one'); history.pushState({n: 2}, '', '/two'); history.back()",
    );
    h.tick(1_000_010.0);
    assert_eq!(eval(&mut h, "[s, location.pathname].join()"), "1,/one");
    assert_eq!(h.dom().url, "http://example.test/one");
    eval(&mut h, "history.go(-1)");
    h.tick(1_000_020.0);
    eval(&mut h, "s.length = 0; location.hash = 'new'");
    h.tick(1_000_030.0);
    assert_eq!(eval(&mut h, "[s, location.hash].join()"), "#new,#new");
    assert_eq!(h.dom().navigate.take().as_deref(), Some("#new"));
    eval(&mut h, "location.assign('x')");
    assert_eq!(h.dom().navigate.take().as_deref(), Some("x"));
}

#[test]
fn window_text_and_storage() {
    check(
        "<body>",
        &[
            (r##"[btoa('hé!'), atob('aOkh'), btoa(''), atob(' YQ = = ')].join()"##, "aOkh,hé!,,a"),
            (
                r##"[() => btoa('ก'), () => atob('a'), () => atob('a*bc')].map(f => { try { f() } catch (e) { return e.name } }).join()"##,
                "InvalidCharacterError,InvalidCharacterError,InvalidCharacterError",
            ),
            (
                r##"const b = new TextEncoder().encode('ก€'); [b, new TextDecoder().decode(b), new TextDecoder().decode(new Uint8Array([0xef, 0xbb, 0xbf, 97, 255]).buffer)].join('|')"##,
                "224,184,129,226,130,172|ก€|a\u{fffd}",
            ),
            (r##"try { new TextDecoder('utf-8', {fatal: true}).decode(new Uint8Array([255])) } catch (e) { e.name }"##, "TypeError"),
            (
                r##"localStorage.a = 1; localStorage.setItem('b', 2); sessionStorage.c = 3; [localStorage.getItem('a') === '1', localStorage.length, Object.keys(localStorage), localStorage.c, sessionStorage.c, 'b' in localStorage].join()"##,
                "true,2,a,b,,3,true",
            ),
            (
                r##"localStorage.x = 1; delete localStorage.x; localStorage.removeItem('y'); localStorage.setItem('k', 1); localStorage.clear(); [localStorage.length, localStorage.key(0), localStorage.x].join()"##,
                "0,,",
            ),
            (
                r##"[matchMedia('(min-width: 800px)').matches, matchMedia('screen and (max-width: 799px)').matches, matchMedia('(max-width: 10px), (orientation: landscape)').matches, matchMedia('not all').matches, matchMedia('(min-width: 60em)').matches].join()"##,
                "true,false,true,false,false",
            ),
            (
                r##"[window === self, top === window, document.defaultView === window, innerWidth, document.compatMode, document.visibilityState, typeof performance.now()].join()"##,
                "true,true,true,800,CSS1Compat,visible,number",
            ),
            (r##"[CSS.escape('1a.b'), CSS.escape('-'), CSS.escape('ก_x-1')].join()"##, r"\31 a\.b,\-,ก_x-1"),
            (
                r##"const e = new DOMException('m', 'AbortError'); [e.name, e.message, e instanceof Error, String(e)].join()"##,
                "AbortError,m,true,AbortError: m",
            ),
        ],
    );
    let mut h = page("<body><p id=p>");
    assert_eq!(eval(&mut h, "typeof crypto"), "undefined");
    h.dom().random = Some(|b| b.iter_mut().enumerate().for_each(|(i, x)| *x = i as u8 * 17));
    assert_eq!(eval(&mut h, "[crypto.getRandomValues(new Uint8Array(3)), crypto.randomUUID()].join()"), "0,17,34,00112233-4455-4677-8899-aabbccddeeff");
    // Sizes and places come from the browser.
    let p = find(&h, "p");
    h.dom().rects.insert(p, (5, 700, 30, 40));
    eval(
        &mut h,
        "var w = []; const q = matchMedia('(min-width: 900px)'); q.addEventListener('change', e => w.push(e.matches)); onresize = () => w.push(innerWidth); onscroll = () => w.push(scrollY)",
    );
    h.resized((1000, 500));
    h.scrolled(0, 50);
    assert_eq!(eval(&mut h, "[w, p.offsetTop, p.getBoundingClientRect().bottom].join()"), "true,1000,50,750,740");
    eval(&mut h, "p.scrollIntoView()");
    assert_eq!(h.take_scroll(), Some((0, 750)));
    eval(&mut h, "scrollTo({top: 9, behavior: 'smooth'}); scrollBy(1, 2)");
    assert_eq!((h.take_scroll(), h.take_scroll()), (Some((1, 52)), None));
}

#[test]
fn scripts_added_by_scripts() {
    let html = r#"<body><script src="late.js" defer></script><script>
        var log = [document.readyState, document.currentScript.tagName];
        document.addEventListener('DOMContentLoaded', () => log.push('ready ' + document.readyState));
        addEventListener('load', () => log.push('load ' + document.readyState));
        const s = document.createElement('script');
        s.textContent = 'log.push("inline " + (document.currentScript === s))';
        document.body.append(s);
        document.body.insertAdjacentHTML('beforeend', '<script>log.push("never")<\/script>');
        document.write('<i id=w1></i>'); document.write('<i id=w2></i>');
        const x = document.createElement('script');
        x.src = '/x.js'; x.onload = () => log.push('x loaded'); document.head.appendChild(x);
        const y = document.createElement('script');
        y.src = 'y.js'; y.onerror = e => log.push('y ' + e.type); document.head.appendChild(y);
        </script><b id="after"></b></body>"#;
    let mut h = page(html);
    h.run_scripts(&mut |u| (u == "late.js").then(|| String::from("log.push('late ' + document.readyState)")));
    assert_eq!(eval(&mut h, "log.join()"), "loading,SCRIPT,inline true,late interactive,ready interactive,load complete");
    assert_eq!(eval(&mut h, "[w1.nextSibling === w2, w2.nextSibling === after].join()"), "true,true");
    let wanted = h.take_scripts();
    assert_eq!(wanted.iter().map(|w| w.src.as_str()).collect::<Vec<_>>(), ["/x.js", "y.js"]);
    assert!(h.take_scripts().is_empty());
    eval(&mut h, "log.length = 0");
    h.finish_script(wanted[0].node, &wanted[0].src, Some("log.push('x ' + document.currentScript.src)"));
    h.finish_script(wanted[1].node, &wanted[1].src, None);
    assert_eq!(eval(&mut h, "log.join()"), "x http://example.test/x.js,x loaded,y error");
    assert_eq!(h.take_console(), ["error: could not load script y.js"]);
}

#[test]
fn hostile_pages_meet_limits() {
    let deep = "let d = document.body; for (let i = 0; i < 100000; i++) { const n = document.createElement('i'); d.appendChild(n); d = n }";
    let mut h = page("<body>");
    h.it.step_limit = 200_000_000;
    assert_eq!(
        eval(&mut h, &format!("{deep} document.body.cloneNode(true).tagName + document.body.outerHTML.length + document.body.textContent.length")),
        "BODY7000130"
    );
    let mut h = page("<body>");
    assert_eq!(eval(&mut h, "try { for (;;) document.body.append(...document.body.cloneNode(true).childNodes, 'x') } catch (e) { e.name }"), "RangeError");
    for grow in
        ["document.body.append('x'.repeat(1e6) + i)", "document.body.setAttribute('a' + i, 'x'.repeat(1e6))", "document.body.innerHTML += 'x'.repeat(1e6)"]
    {
        let mut h = page("<body>");
        assert_eq!(eval(&mut h, &format!("try {{ for (let i = 0;; i++) {grow} }} catch (e) {{ e.name }}")), "RangeError", "{grow}");
    }
    // The text of one node may change as often as it likes.
    let mut h = page("<body>");
    assert_eq!(eval(&mut h, "const t = document.createTextNode(''); for (let i = 0; i < 300; i++) t.data = 'x'.repeat(1e6) + i; t.length"), "1000003");
    // Events that send events, scripts that add scripts.
    let mut h = page("<body>");
    assert_eq!(
        eval(
            &mut h,
            "let n = 0; document.body.addEventListener('k', () => { n++; document.body.dispatchEvent(new Event('k')) }); document.body.dispatchEvent(new Event('k')); n > 10"
        ),
        "true"
    );
    assert_eq!(eval(&mut h, "1 + 1"), "2");
    let mut h = page("<body>");
    eval(&mut h, "var n = 0; function f() { n++; const s = document.createElement('script'); s.textContent = 'f()'; document.body.append(s) } f()");
    assert_eq!(eval(&mut h, "n > 3"), "true");
    // An endless listener is stopped.
    let mut h = page("<body>");
    eval(&mut h, "document.body.onclick = () => { for (;;); }");
    let b = h.doc().body().unwrap();
    assert!(!h.dispatch(b, "click", None));
    assert!(h.take_console().iter().any(|l| l.contains("took too long")));
    // Many events leave no garbage behind.
    h.run_task("document.body.onclick = null; var c = 0; document.body.addEventListener('mousemove', e => { c += ({x: [e]}).x.length })");
    h.collect();
    let before = h.it.live_objects();
    for _ in 0..20_000 {
        h.dispatch(b, "mousemove", None);
    }
    h.collect();
    assert_eq!(eval(&mut h, "c"), "20000");
    assert!(h.it.live_objects() <= before + 20);
}
