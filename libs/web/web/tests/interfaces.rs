//! What scripts expect to be there: the interfaces of elements, what `performance` measures,
//! work for later, and style sheets. The results were compared with those of Chrome.

use web::{Limits, ScriptHost, parse_html};

fn page(html: &str) -> ScriptHost {
    let mut h = ScriptHost::new(parse_html(html, &Limits::default()), "https://a.test/dir/page", (800, 600), 1_000_000.0);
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

/// Lets time go by until nothing waits any more.
fn settle(h: &mut ScriptHost) {
    for _ in 0..100 {
        let Some(at) = h.next_timer() else { return };
        h.tick(at);
    }
    panic!("timers without an end");
}

#[test]
fn each_kind_of_element_has_its_interface() {
    check(
        "<a id=a href='/x'></a><svg id=s viewBox='0 0 1 1' class=k><linearGradient id=l /><foreignObject><p id=p></p></foreignObject></svg><x-y id=x></x-y><zz id=z></zz>",
        &[
            (
                "[a, s, l, p, x, z, document.body, document.createElement('h3')].map(e => e.constructor.name).join()",
                "HTMLAnchorElement,SVGSVGElement,SVGLinearGradientElement,HTMLParagraphElement,HTMLElement,HTMLUnknownElement,HTMLBodyElement,HTMLHeadingElement",
            ),
            (
                "[a instanceof HTMLElement, a instanceof HTMLDivElement, s instanceof HTMLElement, s instanceof SVGElement, document.doctype === null, Object.prototype.toString.call(a)].join()",
                "true,false,false,true,true,[object HTMLAnchorElement]",
            ),
            // Names keep their capital letters in SVG only.
            (
                "[l.tagName, p.tagName, s.namespaceURI.slice(-3), p.namespaceURI.slice(-5), document.createElement('LinearGradient').localName].join()",
                "linearGradient,P,svg,xhtml,lineargradient",
            ),
            (
                "s.setAttribute('viewBox', '1 2 3 4'); a.setAttribute('viewBox', 'x'); [...s.attributes].map(x => x.name).join() + a.hasAttribute('VIEWBOX')",
                "id,viewBox,classtrue",
            ),
            (
                "const c = document.createElementNS('http://www.w3.org/2000/svg', 'svg:clipPath'); [c.tagName, c.constructor.name, c.style.length].join()",
                "clipPath,SVGClipPathElement,0",
            ),
            ("s.className.baseVal + document.querySelectorAll('.k').length + document.querySelectorAll('linearGradient, svg').length", "k12"),
            // Only what an element really has is found in it.
            (
                "['value' in document.createElement('div'), 'value' in document.createElement('input'), 'href' in a, 'sheet' in a, 'onclick' in a, 'nonsense' in a].join()",
                "false,true,true,false,true,false",
            ),
            ("try { new HTMLDivElement() } catch (e) { e.name }", "TypeError"),
            ("try { document.createElement('1a') } catch (e) { e.name + (e instanceof DOMException) }", "InvalidCharacterErrortrue"),
            (
                "typeof HTMLElement.prototype.click + typeof Window + (window instanceof Window) + (navigator instanceof Navigator) + (location instanceof Location)",
                "functionfunctiontruetruetrue",
            ),
        ],
    );
}

#[test]
fn kinds_of_nodes_that_no_page_has_are_there() {
    check(
        "",
        &[(
            "[CDATASection.prototype instanceof Text, ProcessingInstruction.prototype instanceof CharacterData, ProcessingInstruction.prototype instanceof Text].join()",
            "true,true,false",
        )],
    );
}

#[test]
fn elements_that_are_there_can_be_extended() {
    let mut h = page("<button is=x-b id=b data-n=1>t</button><button id=o></button>");
    eval(
        &mut h,
        "class B extends HTMLButtonElement { static observedAttributes = ['data-n']; connectedCallback() { this.title = 'in' } attributeChangedCallback(k, a, b) { this.lang = b } }
         customElements.define('x-b', B, { extends: 'button' })",
    );
    assert_eq!(eval(&mut h, "[b instanceof B, b.title, b.lang, o instanceof B].join()"), "true,in,1,false");
    assert_eq!(
        eval(&mut h, "const n = new B(), m = document.createElement('button', { is: 'x-b' }); [n.localName, n.getAttribute('is'), m instanceof B].join()"),
        "button,x-b,true"
    );
    assert!(h.take_console().is_empty());
}

#[test]
fn time_is_measured() {
    let mut h = page("<script>document.addEventListener('DOMContentLoaded', () => { window.at = performance.timing.domInteractive })</script>");
    let cases = [
        ("performance.getEntriesByType('navigation')[0].responseStart", "0"),
        (
            "const n = performance.getEntriesByType('navigation'); [n.length, n[0].type, n[0].name, n[0] instanceof PerformanceNavigationTiming, n[0].loadEventEnd > 0].join()",
            "1,navigate,https://a.test/dir/page,true,true",
        ),
        (
            "[performance.timing.navigationStart, performance.timing.responseStart, at >= 1e6, performance.timeOrigin, performance.navigation.type].join()",
            "1000000,1000000,true,1000000,0",
        ),
        (
            "performance.mark('a', { startTime: 5, detail: 1 }); performance.mark('b', { startTime: 9 }); const m = performance.measure('m', 'a', 'b'); [m.startTime, m.duration, m.entryType, performance.getEntriesByName('a')[0].detail].join()",
            "5,4,measure,1",
        ),
        ("try { performance.measure('m', 'none') } catch (e) { e.name }", "SyntaxError"),
        ("performance.clearMarks('a'); performance.clearMeasures(); performance.getEntries().map(e => e.name).join()", "https://a.test/dir/page,b"),
        ("JSON.stringify(performance.getEntriesByName('b')[0])", r#"{"name":"b","entryType":"mark","startTime":9,"duration":0,"detail":null}"#),
    ];
    for (src, want) in cases {
        assert_eq!(eval(&mut h, src), want, "{src}");
    }
    eval(
        &mut h,
        "var log = []; const o = new PerformanceObserver(l => log.push(l.getEntries().map(e => e.name).join('+'))); o.observe({ entryTypes: ['mark'] }); performance.mark('x'); performance.mark('y'); performance.measure('z')",
    );
    eval(&mut h, "new PerformanceObserver(l => log.push('old ' + l.getEntries().length)).observe({ type: 'navigation', buffered: true })");
    settle(&mut h);
    assert_eq!(eval(&mut h, "log.join()"), "x+y,old 1");
    // A page that measures without an end keeps only the last of it.
    eval(&mut h, "o.disconnect(); for (let i = 0; i < 20000; i++) performance.mark('m')");
    assert_eq!(eval(&mut h, "performance.getEntries().length <= 5001"), "true");
}

#[test]
fn work_is_put_off_in_the_order_of_its_priority() {
    let mut h = page("");
    eval(
        &mut h,
        "var log = []; const s = n => () => log.push(n), c = new AbortController();
         scheduler.postTask(s('late'), { priority: 'background' }); scheduler.postTask(s('mid')).then(() => log.push('then')); scheduler.postTask(s('first'), { priority: 'user-blocking' });
         scheduler.postTask(s('never'), { signal: c.signal }).catch(e => log.push(e.name)); c.abort(); scheduler.postTask(1).catch(e => log.push(e.name));
         requestIdleCallback(d => log.push(d.timeRemaining() > 0))",
    );
    settle(&mut h);
    assert_eq!(eval(&mut h, "log.sort().join()"), "AbortError,TypeError,first,late,mid,then,true");
    eval(&mut h, "log = []; scheduler.postTask(s('b'), { priority: 'background' }); scheduler.postTask(s('a'), { priority: 'user-blocking' })");
    settle(&mut h);
    assert_eq!(eval(&mut h, "log.join()"), "a,b");
}

#[test]
fn style_sheets_have_rules() {
    check(
        "<style id=s>/* c */ a { color: red; } @media (min-width: 1px) { b{top:0} i{left:0} } @import 'x;y'; p::after{content:'}'}</style>",
        &[
            ("[...s.sheet.cssRules].map(r => r.constructor.name + r.type).join()", "CSSStyleRule1,CSSMediaRule4,CSSRule0,CSSStyleRule1"),
            (
                "const r = s.sheet.cssRules; [r[0].selectorText, r[0].style.color, r[1].conditionText, r[1].cssRules.length, r[3].cssText].join('|')",
                "a|red|(min-width: 1px)|2|p::after{content:'}'}",
            ),
            (
                "s.sheet.insertRule('u{top:1px}', 1); s.sheet.deleteRule(0); s.sheet.cssRules[0].cssText + s.sheet.cssRules.length + s.textContent.startsWith('u{')",
                "u{top:1px}4true",
            ),
            ("try { s.sheet.insertRule('a{} b{}') } catch (e) { e.name }", "SyntaxError"),
            ("try { s.sheet.deleteRule(9) } catch (e) { e.name }", "IndexSizeError"),
            (
                "const n = new CSSStyleSheet(); n.replaceSync('q{top:0}'); document.adoptedStyleSheets = [n]; [n.cssRules.length, document.head.lastChild.textContent, document.adoptedStyleSheets.length].join()",
                "1,q{top:0},1",
            ),
            ("document.styleSheets.length + document.styleSheets[0].ownerNode.id", "1s"),
        ],
    );
}

#[test]
fn boxes_scroll_as_far_as_they_can() {
    let mut h = page("<div id=a></div>");
    let a = h.doc().find("div").unwrap();
    assert_eq!(eval(&mut h, "[a.scrollTop, a.clientHeight, a.scrollHeight].join()"), "0,0,0");
    h.dom().boxes.insert(a, [0.0, 5.0, 100.0, 300.0, 1.0, 2.0, 100.0, 80.0]);
    assert_eq!(eval(&mut h, "[a.scrollTop, a.clientHeight, a.scrollHeight, a.clientTop].join()"), "5,80,300,2");
    assert_eq!(eval(&mut h, "a.scrollTo({ top: 1e9 }); a.scrollLeft = 7; [a.scrollTop, a.scrollLeft].join()"), "220,0");
    assert_eq!(h.take_box_scrolls().into_iter().collect::<Vec<_>>(), [(a, (0.0, 220.0))]);
    assert_eq!(eval(&mut h, "a.scrollBy(0, -20); a.scrollTop = NaN; a.scrollTop"), "0");
}

#[test]
fn queries_have_ranges() {
    check(
        "",
        &[(
            "['(width >= 800px)', '(width > 800px)', '(500px < width <= 50em)', '(height = 600px)', '(width < 800px)', 'not (width < 800px)', '(900px >= width)', '(width >=)'].map(q => +matchMedia(q).matches).join('')",
            "10110110",
        )],
    );
}

#[test]
fn fonts_are_there_already() {
    let mut h = page("");
    assert_eq!(
        eval(
            &mut h,
            "document.fonts.ready.then(f => out = [f === document.fonts, f.status, f.check('12px a'), f.size, [...f].length, document.fonts instanceof EventTarget].join()); new FontFace('a', 'url(x)').load().catch(e => why = e.name); 0"
        ),
        "0"
    );
    settle(&mut h);
    assert_eq!(eval(&mut h, "out + why"), "true,loaded,true,0,0,trueNetworkError");
}

#[test]
fn media_say_that_they_cannot_play() {
    let mut h = page("<video id=v src=x.mp4></video>");
    eval(&mut h, "var log = []; v.onerror = () => log.push('error ' + v.error.code); v.load(); v.play().catch(e => log.push(e.name))");
    settle(&mut h);
    assert_eq!(
        eval(&mut h, "log.join() + v.canPlayType('video/mp4') + v.paused + v.buffered.length + (v instanceof HTMLMediaElement)"),
        "NotSupportedError,error 4true0true"
    );
}

#[test]
fn lists_follow_the_document() {
    let mut p = page("<ul id=u><li class=a>1</li> <li>2</li><li class='a b'>3</li></ul>");
    // A list that a script holds changes with the document.
    assert_eq!(
        eval(
            &mut p,
            "const u=document.getElementById('u'),c=u.children,n=u.childNodes,t=document.getElementsByTagName('li'),a=u.getElementsByClassName('a');\
             const len=()=>[c.length,n.length,t.length,a.length].join();const r=[len()];u.append(document.createElement('li'),'x');r.push(len());\
             c[1].className='a';r.push(len());u.firstChild.remove();r.push(len(),c[0].textContent,n===u.childNodes);r.join(' ')"
        ),
        "3,4,3,2 4,6,4,2 4,6,4,3 3,5,3,2 2 true"
    );
    // The usual way to move everything ends.
    assert_eq!(
        eval(&mut p, "const f=document.createDocumentFragment();while(n.length)f.append(n[0]);[u.childNodes.length,f.childNodes.length,t.length].join()"),
        "0,5,0"
    );
    // A loop over one that changes sees every second, as in other browsers; a copy sees all.
    assert_eq!(
        eval(&mut p, "u.append(f);let k=0;for(const x of n){x.remove();k++}k+','+n.length+','+[...n].length+','+Array.prototype.slice.call(n).length"),
        "3,2,2,2"
    );
    // The list of all elements says that it is not there, as pages and libraries expect.
    assert_eq!(
        eval(
            &mut p,
            "const l=document.all;[typeof l,!l,l==null,l===undefined,(l??1)===l,l.length===document.getElementsByTagName('*').length,l[0].tagName,l===document.all].join()"
        ),
        "undefined,true,true,false,true,true,HTML,true"
    );
    // What a query found stays.
    assert_eq!(eval(&mut p, "const q=u.querySelectorAll('*');const m=q.length;u.innerHTML='';m===q.length&&n.length===0&&Object.keys(n).length===0"), "true");
}

#[test]
fn lists_of_a_large_page_are_not_made_again_for_nothing() {
    let mut p = page(&format!("<div id=d>{}</div>", "<p class=x></p>".repeat(20_000)));
    assert_eq!(
        eval(&mut p, "const d=document.getElementById('d');let s=0;for(let i=0;i<d.childNodes.length;i++)s+=d.children[i]===d.childNodes[i];s"),
        "20000"
    );
}
