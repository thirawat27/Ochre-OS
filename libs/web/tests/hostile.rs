//! Hostile and malformed input: everything must finish, quickly, without a
//! panic or a stack overflow. It runs on 256 KiB stacks (an Ochre app thread's size).

mod common;
use common::*;
use web::css::selector::{MatchCtx, matches, parse_list};
use web::css::tokenizer::tokenize;
use web::{Document, Limits};

/// How many elements of `d` the selector list matches.
fn count(d: &Document, sel: &str) -> usize {
    let Some(list) = parse_list(&tokenize(sel), 32) else { return 0 };
    let ctx = MatchCtx::new(d);
    d.descendants(0).filter(|&n| d.tag(n).is_some() && list.iter().any(|s| matches(&ctx, s, n))).count()
}

/// Parses `html`, asks what the Browser asks of a document, and looks for `sel` in it.
fn run(html: &str, sel: &str) {
    let d = web::parse_html(html, &Limits::default());
    let _ = (d.title(), d.script_sources(), d.base_href(), d.serialize(0).len(), count(&d, sel));
}

fn run_bounded(secs: u64, html: String, sel: &'static str) {
    bounded(secs, move || run(&html, sel));
}

#[test]
fn hundred_thousand_nested_divs() {
    let html = format!("{}deep{}", "<div>".repeat(100_000), "</div>".repeat(100_000));
    let d = web::parse_html(&html, &Limits::default());
    // 100 000 divs plus html, head and body are over the node limit.
    assert!(d.truncated);
    assert_eq!(d.nodes.len(), Limits::default().max_nodes);
    let max = d.descendants(0).map(|n| d.depth(n)).max().unwrap();
    assert!(max <= Limits::default().max_depth + 2, "depth {max}");
    run_bounded(10, html, "div div");
    // Below the node limit, content past the depth limit is kept at the limit.
    let html = format!("{}deep", "<div>".repeat(50_000));
    let d = web::parse_html(&html, &Limits::default());
    assert!(!d.truncated);
    assert!(d.text_content(0).contains("deep"));
    let max = d.descendants(0).map(|n| d.depth(n)).max().unwrap();
    assert!(max <= Limits::default().max_depth + 2, "depth {max}");
}

#[test]
fn deep_nesting_of_every_kind() {
    for (open, close) in [
        ("<span>", "</span>"),
        ("<b>", "</b>"),
        ("<a href=x>", "</a>"),
        ("<table><tr><td>", "</td></tr></table>"),
        ("<ul><li>", "</li></ul>"),
        ("<div style=display:flex>", "</div>"),
        ("<span style=display:inline-block>", "</span>"),
        ("<div style=float:left>", "</div>"),
        ("<font color=red size=7>", "</font>"),
        ("<button>", "</button>"),
        ("<blockquote><p>", ""),
        ("<select>", ""),
        ("<svg>", ""),
        ("<object>", ""),
    ] {
        let n = 20_000;
        let html = format!("{}x{}", open.repeat(n), close.repeat(n));
        run_bounded(10, html, "");
    }
}

#[test]
fn ten_megabytes_of_less_than() {
    let html = "<".repeat(10 << 20);
    let t0 = std::time::Instant::now();
    let d = web::parse_html(&html, &Limits::default());
    assert_eq!(d.text_content(d.body().unwrap()).len(), 10 << 20);
    assert!(t0.elapsed().as_secs() < 5);
    run_bounded(10, html, "");
}

#[test]
fn input_over_the_size_limit_is_cut() {
    let lim = Limits { max_input: 1000, ..Limits::default() };
    let d = web::parse_html(&format!("<p>{}</p><p>{}", "x".repeat(990), "é".repeat(100)), &lim);
    assert!(d.truncated);
    assert!(d.text_content(0).len() <= 1000);
    let lim = Limits { max_nodes: 50, ..Limits::default() };
    let d = web::parse_html(&"<p>a".repeat(1000), &lim);
    assert!(d.truncated);
    assert!(d.nodes.len() <= 50);
    // Tiny limits still give a usable tree.
    let lim = Limits { max_nodes: 0, max_depth: 0, max_input: 0, max_attrs: 0 };
    let _ = web::parse_html("<p class=a>x", &lim).serialize(0);
}

#[test]
fn unterminated_everything() {
    for s in [
        "<!-- never closed <p>x",
        "<div class=\"never closed><p>x",
        "<div class='never closed><p>x",
        "<a href=x y=",
        "<!DOCTYPE html PUBLIC \"never",
        "<script>while(1){}",
        "<style>p{color:red",
        "<title>no end",
        "<textarea>no end",
        "<plaintext><b>all text",
        "<![CDATA[ x",
        "<table><tr><td><table><tr><td>",
        "&#x",
        "&#",
        "&",
        "<",
        "</",
        "<a",
        "<a ",
        "<a b",
        "<a b=",
        "<a b='",
        "<!",
        "<!-",
        "<!--",
        "<!---",
        "<?",
    ] {
        run(s, "");
    }
    let big = format!("<!--{}", "x".repeat(1 << 20));
    run_bounded(5, big, "");
    let big = format!("<a title=\"{}", "y".repeat(1 << 20));
    run_bounded(5, big, "");
}

#[test]
fn hostile_selectors() {
    for sel in [
        "p:not(:not(:not(a)))",
        ":nth-child(99999999999999999999n+99999999999999999999)",
        ":nth-child(-2147483648n-2147483648)",
        "p > > b",
        "p,,b",
        "[a='",
        "[a=\\",
        "::",
        "#",
        ". .",
        ":nth-child(",
        ":not(",
        "*|*",
        "p:hover::before:after",
    ] {
        run("<div><p>text <b>bold</b> <img src=x width=10></p><table><tr><td>c</table><ul><li>i</ul></div>", sel);
    }
    for open in ["(", "{", "[", "f(", ":not(", ":is(", "\\", "/*", "'"] {
        let sel: &'static str = Box::leak(format!("{}p", open.repeat(100_000)).into_boxed_str());
        run_bounded(10, String::from("<p>x"), sel);
    }
    // Over the length limit, and a very long compound.
    let d = doc("<p class=a>x");
    assert_eq!(count(&d, &"a ".repeat(10_000)), 0);
    assert_eq!(count(&d, &format!("p{}", ".a".repeat(10_000))), 1);
}

#[test]
fn sibling_combinators_over_many_siblings() {
    let html = "<i>x</i>".repeat(50_000);
    run_bounded(10, html, "b ~ i, b + i, i:nth-child(2n+1), i:last-child, i:first-of-type, b ~ i ~ i ~ i ~ i");
}

#[test]
fn formatting_element_storms() {
    for html in [
        "<b>".repeat(100_000),
        "<b><p>".repeat(20_000) + &"</b>".repeat(20_000),
        "<a href=x><div>".repeat(10_000) + &"</a>".repeat(10_000),
        (0..20_000).map(|i| format!("<font id={i}>")).collect::<String>() + "x",
        "<b><i><u><s>".repeat(10_000) + &"</b></i></u></s>x".repeat(10_000),
        "<table>".repeat(10_000),
        "<td>".repeat(50_000),
        "<li>".repeat(50_000),
        "<table><tr>".repeat(5_000) + &"x<td>".repeat(5_000),
        "<p><table>".repeat(5_000) + "x",
        "<option>".repeat(50_000),
        "</p>".repeat(50_000),
        "</b>".repeat(50_000),
        "<nobr>".repeat(50_000),
    ] {
        run_bounded(10, html, "");
    }
}

#[test]
fn absurd_attribute_numbers() {
    run(
        "<ol start=-99999999999999999999><li>a</ol><ol start=99999999999999><li value=9999999999999999999>b</ol>\
         <table><tr><td colspan=99999999>c<td colspan=-3>d<td colspan=0>e</table>\
         <img src=x width=99999999999 height=-5><img width=1e308 height=NaN>\
         <font size=+99999999999>f</font><font size=-99>g</font><input size=999999999999><textarea cols=99999999 rows=999999999>t</textarea>\
         <table border=99999999999 cellpadding=99999999 cellspacing=9999999><tr><td>x</table>\
         <ol type=i><li value=4000>r</ol><ol type=A start=-1><li>z</ol>",
        "",
    );
}

#[test]
fn many_columns_and_rows() {
    let row = format!("<tr>{}</tr>", "<td>x".repeat(2_000));
    let html = format!("<table>{}</table>", row.repeat(20));
    run_bounded(10, html, "");
}

/// A small deterministic generator (xorshift64*).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const SEEDS: &[&str] = &[
    "<!DOCTYPE html><html><head><title>T &amp; t</title><style>body{margin:0;font:14px/1.5 sans-serif} .a{color:#f00;display:flex} p > b + i ~ u{border:1px solid red} @media (max-width:600px){.a{display:block}}</style></head><body><div class=a><p>Hello <b>bold</b> <i>it</i> <u>u</u></p><a href='/x?a=1&b=2'>link</a></div></body></html>",
    "<table border=1 cellpadding=2><caption>c</caption><tr><th>h1<th colspan=2>h2<tr><td>1<td>2<td>3</table><ul><li>one<li>two<ol start=3><li>three</ol></ul>",
    "<div style='width:50%;margin:0 auto;padding:1em;background:rgb(1 2 3 / 50%)'><img src=a.png width=20 height=10>text<br>more<hr><pre>  pre\n\ttext</pre></div>",
    "<p>a<p>b<b>c<p>d</b>e<i>f<div>g</i>h</div><select><option>o1<option selected>o2</select><input value=v><textarea>t</textarea>",
    "<style>*{box-sizing:border-box} .f{display:flex;justify-content:space-between;align-items:center;gap:4px} .f>*{flex:1 1 0}</style><div class=f><span>a</span><span>b</span><div>c<div>d</div></div></div>",
    "<svg width=10 height=10><path d='M0 0'/></svg><math><mi>x</mi></math><object><param name=a></object><iframe src=x></iframe><video></video>&#x1F600;&#0;&#xD800;&nbsp&copy",
];

const TOKENS: &[&str] = &[
    "<",
    ">",
    "</",
    "/>",
    "<!--",
    "-->",
    "<table>",
    "<tr>",
    "<td>",
    "</td>",
    "</table>",
    "<b>",
    "</b>",
    "<p>",
    "</p>",
    "<li>",
    "<div>",
    "</div>",
    "<style>",
    "</style>",
    "<script>",
    "</script>",
    "<a href=x>",
    "</a>",
    "&",
    "&#x",
    "&#",
    ";",
    "\"",
    "'",
    "=",
    " ",
    "\n",
    "\0",
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    ":",
    ";",
    "@media(",
    "display:flex",
    "display:table-cell",
    "float:left",
    "width:1e308px",
    "!important",
    "\\",
    "/*",
    "*/",
    "url(",
    "rgb(",
    "hsl(",
    ":not(",
    ":nth-child(",
    "~",
    "+",
    ">",
    "*",
    "#",
    ".",
    "é",
    "ไทย",
    "\u{FFFD}",
    "<img src=x>",
    "<br>",
    "<hr>",
    "<pre>",
    "<textarea>",
    "<select>",
    "<option>",
    "<svg>",
    "<plaintext>",
];

fn mutate(r: &mut Rng, seed: &str) -> String {
    let mut b = seed.as_bytes().to_vec();
    for _ in 0..1 + r.below(8) {
        let at = r.below(b.len() + 1);
        match r.below(6) {
            0 => {
                if !b.is_empty() {
                    let i = r.below(b.len());
                    b[i] = r.next() as u8;
                }
            }
            1 => b.insert(at, r.next() as u8),
            2 => {
                let end = (at + r.below(32)).min(b.len());
                b.drain(at..end);
            }
            3 => {
                let end = (at + r.below(64)).min(b.len());
                let dup = b[at..end].to_vec();
                let to = r.below(b.len() + 1);
                b.splice(to..to, dup);
            }
            _ => {
                let t = TOKENS[r.below(TOKENS.len())].as_bytes();
                b.splice(at..at, t.iter().copied());
            }
        }
    }
    String::from_utf8_lossy(&b).into_owned()
}

#[test]
fn fuzz_mutated_documents() {
    bounded(20, || {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        for i in 0..3_000 {
            let seed = SEEDS[i % SEEDS.len()];
            let html = mutate(&mut r, seed);
            let sel = mutate(&mut r, ".a, p b, td[x='1' i], li:nth-child(2n) > a:not(.b, #c)");
            run(&html, &sel);
        }
    });
}

#[test]
fn fuzz_random_bytes() {
    bounded(20, || {
        let mut r = Rng(12345);
        for _ in 0..1_500 {
            let n = r.below(600);
            let bytes: Vec<u8> = (0..n)
                .map(|_| [b'<', b'>', b'/', b'&', b'#', b'=', b'"', b'a', b'p', b'b', b' ', b'{', b'}', b':', b';', b'-', b'!', 0xC3, 0xA9][r.below(19)])
                .collect();
            let s = String::from_utf8_lossy(&bytes);
            run(&s, &s);
        }
    });
}
