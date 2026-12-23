//! Observers, custom elements and the tools for walking a tree, as frameworks use them.

use std::collections::BTreeMap;

use web::script::ScriptHost;
use web::{Limits, parse_html};

fn page(html: &str) -> ScriptHost {
    let mut h = ScriptHost::new(parse_html(html, &Limits::default()), "https://a.test/", (800, 600), 1_000_000.0);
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

fn check(html: &str, cases: &[(&str, &str)]) {
    let bad: Vec<String> = cases
        .iter()
        .filter_map(|(src, want)| {
            let mut h = page(html);
            let got = eval(&mut h, src);
            (got != *want).then(|| format!("{src}\n    got  {got}\n    want {want}\n    {:?}", h.take_console()))
        })
        .collect();
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

fn id(h: &ScriptHost, name: &str) -> usize {
    h.doc().descendants(0).find(|&n| h.doc().attr(n, "id") == Some(name)).unwrap()
}

#[test]
fn changes_are_observed() {
    let mut h = page("<div id=a><p id=p title=old>text</p></div><i id=o></i>");
    eval(
        &mut h,
        "var log = []; const show = r => r.type + ' ' + (r.target.id || r.target.nodeName) + ' ' + (r.attributeName || '') + ' ' + r.oldValue + ' +' + r.addedNodes.length + ' -' + r.removedNodes.length;
         const m = new MutationObserver((all, me) => { log.push(all.map(show).join('; ') + (me === m ? '' : '!')) });
         m.observe(a, { childList: true, subtree: true, attributes: true, attributeOldValue: true, characterData: true, characterDataOldValue: true });
         p.title = 'new'; p.firstChild.data = 'other'; a.append(document.createElement('b')); p.remove(); o.title = 'x'; log.push('sync')",
    );
    let want = "sync|attributes p title old +0 -0; characterData #text  text +0 -0; childList a  null +1 -0; childList a  null +0 -1";
    assert_eq!(eval(&mut h, "log.join('|')"), want);
    // Only what was asked for, and nothing after the end.
    eval(
        &mut h,
        "log = []; const k = new MutationObserver(all => log.push(all.length)); k.observe(o, { attributeFilter: ['class'] }); o.id = 'o'; o.className = 'c'; o.append('t')",
    );
    assert_eq!(eval(&mut h, "log.join('|')"), "1");
    eval(
        &mut h,
        "o.className = 'd'; const left = k.takeRecords().length; k.disconnect(); o.className = 'e'; m.disconnect(); a.innerHTML = ''; log.push('left ' + left)",
    );
    assert_eq!(eval(&mut h, "log.join('|')"), "1|left 1");
    assert_eq!(eval(&mut h, "try { new MutationObserver(() => {}).observe(o, {}) } catch (e) { e.name }"), "TypeError");
}

#[test]
fn an_observer_that_changes_what_it_observes_is_stopped() {
    let mut h = page("<div id=a></div>");
    eval(&mut h, "let n = 0; new MutationObserver(() => { n++; a.title = n }).observe(a, { attributes: true }); a.title = 'x'");
    assert_ne!(eval(&mut h, "n"), "0");
    assert_eq!(eval(&mut h, "1 + 1"), "2");
}

#[test]
fn custom_elements_live() {
    let mut h = page("<my-el id=e size=1>in</my-el>");
    eval(
        &mut h,
        "var log = [];
         class My extends HTMLElement {
             static observedAttributes = ['size'];
             constructor() { super(); this.made = true; log.push('new') }
             connectedCallback() { log.push('in ' + this.isConnected) }
             disconnectedCallback() { log.push('out') }
             attributeChangedCallback(k, a, b) { log.push(k + ' ' + a + '>' + b) }
         }
         customElements.whenDefined('my-el').then(() => log.push('defined'));
         customElements.define('my-el', My)",
    );
    assert_eq!(eval(&mut h, "log.join('|')"), "new|size null>1|in true|defined");
    eval(
        &mut h,
        "log = []; e.setAttribute('size', 2); e.title = 'no'; e.remove(); const x = document.createElement('my-el'); log.push(x instanceof My && x.made); document.body.append(x); const y = new My(); log.push(y.localName)",
    );
    assert_eq!(eval(&mut h, "log.join('|')"), "size 1>2|out|new|true|in true|new|my-el");
    eval(&mut h, "log = []; document.body.innerHTML = '<p><my-el></my-el></p>'");
    assert_eq!(eval(&mut h, "log.join('|')"), "out|new|in true");
    check(
        "",
        &[
            ("try { customElements.define('nodash', class extends HTMLElement {}) } catch (e) { e.name }", "SyntaxError"),
            (
                "class A extends HTMLElement {} customElements.define('a-b', A); try { customElements.define('a-b', class extends HTMLElement {}) } catch (e) { e.name + (customElements.get('a-b') === A) }",
                "NotSupportedErrortrue",
            ),
            ("try { new HTMLElement() } catch (e) { e.name }", "TypeError"),
        ],
    );
}

#[test]
fn shadow_trees_are_shown_in_place() {
    let mut h = page("<x-card id=c><b slot=title>T</b>rest</x-card>");
    eval(
        &mut h,
        "const s = c.attachShadow({ mode: 'open' }); s.innerHTML = '<h1><slot name=title>none</slot></h1><p><slot></slot></p><i><slot name=foot>foot</slot></i>'",
    );
    assert_eq!(
        eval(
            &mut h,
            "[c.shadowRoot === s, s.host === c, c.childNodes.length, c.querySelector('h1'), s.querySelector('h1').isConnected, s.querySelector('b')].join()"
        ),
        "true,true,2,,true,"
    );
    fn text(h: &ScriptHost, n: usize) -> String {
        match &h.doc().node(n).data {
            web::dom::NodeData::Text(t) => t.clone(),
            web::dom::NodeData::Element { name, .. } => format!("<{name}>{}", h.shown_children(n).into_iter().map(|c| text(h, c)).collect::<String>()),
            _ => String::new(),
        }
    }
    assert_eq!(text(&h, id(&h, "c")), "<x-card><h1><slot><b>T<p><slot>rest<i><slot>foot");
    eval(
        &mut h,
        "var log = []; c.addEventListener('click', e => log.push(e.type)); s.querySelector('h1').dispatchEvent(new Event('click', { bubbles: true, composed: true }))",
    );
    assert_eq!(eval(&mut h, "log.join()"), "click");
}

#[test]
fn places_are_observed() {
    let mut h = page("<div id=a></div><div id=b></div>");
    eval(
        &mut h,
        "var log = []; const io = new IntersectionObserver(all => { for (const e of all) log.push(e.target.id + ' ' + e.isIntersecting + ' ' + e.intersectionRatio) }); io.observe(a); io.observe(b);
         const ro = new ResizeObserver(all => { for (const e of all) log.push('size ' + e.target.id + ' ' + e.contentRect.width + 'x' + e.contentRect.height) }); ro.observe(a)",
    );
    let (a, b) = (id(&h, "a"), id(&h, "b"));
    let show = |h: &mut ScriptHost, y: i32, w: i32| h.placed(BTreeMap::from([(a, (0, 0, w, 100)), (b, (0, y, 100, 100))]));
    show(&mut h, 2000, 50);
    let sorted = |h: &mut ScriptHost| eval(h, "log.splice(0).sort().join('|')");
    assert_eq!(sorted(&mut h), "a true 1|b false 0|size a 50x100");
    show(&mut h, 2000, 50);
    assert_eq!(sorted(&mut h), "", "nothing changed");
    show(&mut h, 500, 60);
    assert_eq!(sorted(&mut h), "b true 1|size a 60x100");
    eval(&mut h, "io.disconnect(); ro.unobserve(a)");
    show(&mut h, 2000, 70);
    assert_eq!(sorted(&mut h), "");
    assert!(!h.is_looking());
}

#[test]
fn styles_come_from_the_layout() {
    let mut h = page("<p id=p style='color: red'></p>");
    assert_eq!(eval(&mut h, "getComputedStyle(p).color + getComputedStyle(p).display"), "red");
    h.dom().computed = Some(Box::new(|_, k| match k {
        "display" => Some("block".into()),
        "background-color" => Some("rgb(1, 2, 3)".into()),
        "--own" => Some("7px".into()),
        "width" => Some("auto".into()),
        _ => None,
    }));
    let p = id(&h, "p");
    h.placed(BTreeMap::from([(p, (0, 0, 120, 30))]));
    h.take_dirty();
    let src = "const s = getComputedStyle(p); [s.display, s.backgroundColor, s.getPropertyValue('--own'), s.width, s.height].join('|')";
    assert_eq!(eval(&mut h, src), "block|rgb(1, 2, 3)|7px|120px|30px");
    assert_eq!(eval(&mut h, "try { getComputedStyle(p).color = 'x' } catch (e) { e.name }"), "NoModificationAllowedError");
}

#[test]
fn trees_are_walked_and_cut() {
    check(
        "<div id=a><p id=p>one <b id=b>two</b> three</p><!--c--><ul id=u><li>1<li class=x>2<li>3</ul></div>",
        &[
            (
                "const w = document.createTreeWalker(a, NodeFilter.SHOW_TEXT); const l = []; while (w.nextNode()) l.push(w.currentNode.data); l.join('|')",
                "one |two| three|1|2|3",
            ),
            (
                "const w = document.createTreeWalker(a, NodeFilter.SHOW_ELEMENT, n => n.id === 'p' ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT); const l = []; while (w.nextNode()) l.push(w.currentNode.localName); l.join()",
                "ul,li,li,li",
            ),
            ("const w = document.createTreeWalker(a, NodeFilter.SHOW_COMMENT); w.nextNode().data", "c"),
            (
                "const i = document.createNodeIterator(u, NodeFilter.SHOW_ELEMENT); const l = []; let n; while (n = i.nextNode()) l.push(n.localName); l.push(i.previousNode().className); l.join()",
                "ul,li,li,li,",
            ),
            ("const r = document.createRange(); r.setStart(p.firstChild, 2); r.setEnd(p.lastChild, 3); r.toString()", "e two th"),
            (
                "const r = document.createRange(); r.selectNodeContents(p); r.deleteContents(); p.childNodes.length + a.innerHTML.slice(0, 14)",
                "0<p id=\"p\"></p>",
            ),
            (
                "const r = document.createRange(); r.setStart(p.firstChild, 2); r.setEnd(b.firstChild, 1); const f = r.extractContents(); const d = document.createElement('div'); d.append(f); d.innerHTML + '|' + p.innerHTML",
                "e <b id=\"b\">t</b>|on<b id=\"b\">wo</b> three",
            ),
            (
                "const r = document.createRange(); r.setStartAfter(b); r.insertNode(document.createElement('hr')); p.innerHTML",
                "one <b id=\"b\">two</b><hr> three",
            ),
            ("const f = document.createRange().createContextualFragment('<i>1</i><i>2</i>'); f.childNodes.length", "2"),
            ("const t = p.firstChild.splitText(1); p.childNodes.length + t.data", "4ne "),
            (
                "const d = new DOMParser().parseFromString('<title>T</title><p class=q>x</p><script>window.ran = 1</script>', 'text/html'); [d.title, d.querySelector('.q').textContent, d.body.children.length, window.ran, d.documentElement.localName, document.querySelector('.q')].join()",
                "T,x,2,,html,",
            ),
        ],
    );
}

#[test]
fn newer_selectors() {
    check(
        "<div id=a><p id=p>x</p><span id=s></span><p id=q class=k><input id=i required checked type=checkbox></p><b id=b></b></div><div id=z></div>",
        &[
            ("[...document.querySelectorAll('div:has(> p.k)')].map(e => e.id).join()", "a"),
            ("[...document.querySelectorAll('p:has(+ span), span:has(~ b)')].map(e => e.id).join()", "p,s"),
            ("[...document.querySelectorAll('div:not(:has(p))')].map(e => e.id).join()", "z"),
            ("[...document.querySelectorAll('#a > :has(input:checked)')].map(e => e.id).join()", "q"),
            ("[...a.querySelectorAll('p:nth-of-type(2), p:nth-last-of-type(2), :scope > b, span:only-of-type')].map(e => e.id).join()", "p,s,q,b"),
            ("[...a.querySelectorAll(':scope > :nth-child(odd)')].map(e => e.id).join()", "p,q"),
            ("i.checked = false; [document.querySelector(':checked'), document.querySelector(':required').id].join()", ",i"),
            ("i.focus(); [document.querySelector(':focus').id, a.matches(':focus-within'), z.matches(':focus-within')].join()", "i,true,false"),
            ("a.closest(':scope') === a", "true"),
            (
                "[':has(:has(p))', ':has(:not(:has(p)))', ':has()'].map(s => { try { document.querySelector(s) } catch (e) { return e.name } }).join()",
                "SyntaxError,SyntaxError,SyntaxError",
            ),
        ],
    );
}

#[test]
fn selectors_cannot_take_all_the_time() {
    let mut h = page(&format!("<div id=a>{}</div>", "<p><i></i></p>".repeat(3000)));
    let began = std::time::Instant::now();
    eval(&mut h, "document.querySelectorAll('p:has(~ p > b)').length; document.querySelectorAll('p:nth-of-type(7n+1):nth-last-of-type(2n)').length");
    assert!(began.elapsed().as_secs() < 10, "{:?}", began.elapsed());
}

/// What React and Vue do: nodes held by objects, one listener at the root, changes put off to a
/// microtask or a message.
#[test]
fn patterns_of_frameworks() {
    let mut h = page(
        r#"<div id=root></div><script>
        // Elements as objects, made into nodes and compared later.
        const el = (type, props, ...kids) => ({ type, props: props || {}, kids: kids.flat().map(k => typeof k === 'object' ? k : { type: '#text', text: String(k) }) });
        const make = v => {
            if (v.type === '#text') return v.node = document.createTextNode(v.text);
            const n = v.node = document.createElement(v.type);
            for (const [k, x] of Object.entries(v.props)) k.startsWith('on') ? (n.__props ??= {})[k] = x : n.setAttribute(k, x);
            n.append(...v.kids.map(make));
            return n;
        };
        const patch = (a, b) => {
            if (a.type !== b.type || a.props?.key !== b.props?.key) { a.node.replaceWith(make(b)); return }
            b.node = a.node;
            if (b.type === '#text') { if (a.text !== b.text) b.node.nodeValue = b.text; return }
            for (const [k, x] of Object.entries(b.props)) k.startsWith('on') ? (b.node.__props ??= {})[k] = x : a.props[k] !== x && b.node.setAttribute(k, x);
            b.kids.forEach((k, i) => a.kids[i] ? patch(a.kids[i], k) : b.node.appendChild(make(k)));
            a.kids.slice(b.kids.length).forEach(k => k.node.remove());
        };
        // Work is put off with a message, as the scheduler of React does.
        const { port1, port2 } = new MessageChannel();
        let states = [], at = 0, old, due = false, renders = 0;
        const useState = first => { const i = at++; if (!(i in states)) states[i] = first; return [states[i], v => { states[i] = typeof v === 'function' ? v(states[i]) : v; if (!due) { due = true; port2.postMessage(0) } }] };
        const render = () => { due = false; at = 0; renders++; const v = App(); old ? patch(old, v) : root.appendChild(make(v)); old = v };
        port1.onmessage = render;
        root.addEventListener('click', e => { for (let n = e.target; n !== root; n = n.parentNode) n.__props?.onClick?.(e) });
        const App = () => { const [n, setN] = useState(0); const [items, setItems] = useState([]);
            return el('div', { class: 'app' }, el('button', { onClick: () => { setN(n => n + 1); setItems(l => [...l, 'i' + l.length]) } }, 'count ', n), el('ul', null, items.map(i => el('li', { key: i }, i)))) };
        render();
        // Reactive objects, as in Vue.
        let active; const deps = new WeakMap();
        const reactive = o => new Proxy(o, {
            get(t, k, r) { if (active) { let m = deps.get(t); m || deps.set(t, m = new Map()); let s = m.get(k); s || m.set(k, s = new Set()); s.add(active) } const v = Reflect.get(t, k, r); return typeof v === 'object' && v ? reactive(v) : v },
            set(t, k, v, r) { const ok = Reflect.set(t, k, v, r); for (const f of deps.get(t)?.get(k) ?? []) queue.add(f); Promise.resolve().then(flush); return ok },
        });
        const queue = new Set(), flush = () => { for (const f of [...queue]) { queue.delete(f); f() } };
        const effect = f => { const run = () => { active = run; try { f() } finally { active = null } }; run() };
        const state = reactive({ user: { name: 'a' }, runs: 0 });
        const out = document.body.appendChild(document.createElement('output'));
        effect(() => { out.textContent = `hello ${state.user.name}` });
        </script>"#,
    );
    assert_eq!(eval(&mut h, "root.innerHTML"), r#"<div class="app"><button>count 0</button><ul></ul></div>"#);
    eval(&mut h, "var keep = root.querySelector('button'); keep.click(); keep.click(); state.user.name = 'x'; state.user.name = 'b'");
    for _ in 0..3 {
        h.tick(2_000_000.0);
    }
    assert_eq!(eval(&mut h, "root.innerHTML"), r#"<div class="app"><button>count 2</button><ul><li key="i0">i0</li><li key="i1">i1</li></ul></div>"#);
    assert_eq!(eval(&mut h, "[root.querySelector('button') === keep, renders, out.textContent].join()"), "true,2,hello b");
    assert_eq!(h.take_console(), Vec::<String>::new());
}
