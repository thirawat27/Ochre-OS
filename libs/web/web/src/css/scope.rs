//! Style sheets of shadow trees. The program that shows the page knows one tree only, so their
//! rules are rewritten to fit no elements but those of the trees that have the sheet.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Attribute of the elements in a shadow tree: the sheets that are for them.
pub const TREE: &str = "data-ochre-tree";
/// Attribute of the element that has the shadow tree: the same sheets.
pub const HOST: &str = "data-ochre-host";
/// Rules inside rules deeper than this are left out.
const MAX_DEPTH: usize = 16;

/// The sheet with its rules only for what has the mark `sheet` in [`TREE`] or [`HOST`].
pub fn scope(css: &str, sheet: &str) -> String {
    let mut out = String::with_capacity(css.len() * 2);
    rules(css, sheet, 0, &mut out);
    out
}

fn rules(css: &str, sheet: &str, depth: usize, out: &mut String) {
    if depth > MAX_DEPTH {
        return;
    }
    for r in super::rules(css) {
        let Some(open) = parts(r, |c| c == b'{').first().map(|p| p.len()).filter(|n| *n < r.len()) else {
            out.push_str(r);
            continue;
        };
        let (head, body) = (r[..open].trim(), &r[open + 1..]);
        let inner = body.strip_suffix('}').unwrap_or(body);
        if head.starts_with('@') {
            let name = head[1..].split(|c: char| !c.is_ascii_alphanumeric() && c != '-').next().unwrap_or("");
            if ["media", "supports", "layer", "container", "starting-style"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
                out.push_str(head);
                out.push('{');
                rules(inner, sheet, depth + 1, out);
                out.push('}');
            } else {
                out.push_str(r);
            }
            continue;
        }
        let all: Vec<String> = parts(head, |c| c == b',').into_iter().map(|s| selector(&plain(s), sheet)).collect();
        out.push_str(&all.join(","));
        out.push('{');
        out.push_str(inner);
        out.push('}');
    }
}

/// Without comments.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((a, b)) = rest.split_once("/*") {
        out.push_str(a);
        rest = b.split_once("*/").map_or("", |x| x.1);
    }
    out.push_str(rest);
    String::from(out.trim())
}

/// Takes text apart where `at` says so, outside of brackets, strings and comments.
fn parts(s: &str, at: impl Fn(u8) -> bool) -> Vec<&str> {
    let b = s.as_bytes();
    let (mut out, mut from, mut i, mut depth) = (Vec::new(), 0, 0, 0usize);
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = s[i + 2..].find("*/").map_or(b.len(), |n| i + n + 4);
                continue;
            }
            q @ (b'"' | b'\'') => {
                i += 1;
                while i < b.len() && b[i] != q {
                    i += 1 + usize::from(b[i] == b'\\');
                }
            }
            c if depth == 0 && at(c) => {
                out.push(&s[from..i]);
                from = i + 1;
            }
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    out.push(&s[from.min(s.len())..]);
    out
}

/// What is in the brackets that begin `s`, and what comes after them.
fn brackets(s: &str) -> (&str, &str) {
    let inner = parts(&s[1..], |c| c == b')')[0];
    (inner, s[1 + inner.len()..].strip_prefix(')').unwrap_or(""))
}

/// Writes what `:host` means here.
fn hosts(s: &str, host: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, after)) = rest.split_once(":host") {
        out.push_str(before);
        out.push_str(host);
        rest = after;
        if after.starts_with('(') {
            let (inner, more) = brackets(after);
            out.push_str(&format!(":is({inner})"));
            rest = more;
        } else if let Some(context) = after.strip_prefix("-context").filter(|a| a.starts_with('(')) {
            let (inner, more) = brackets(context);
            out.push_str(&format!(":is({inner},:is({inner}) *)"));
            rest = more;
        }
    }
    out.push_str(rest);
    out
}

fn selector(s: &str, sheet: &str) -> String {
    let (tree, host) = (format!("[{TREE}~=\"{sheet}\"]"), format!("[{HOST}~=\"{sheet}\"]"));
    // The last of its compounds is the one that has to be in the tree.
    let last = parts(s, |c| matches!(c, b' ' | b'>' | b'+' | b'~' | b'\n' | b'\t' | b'\r')).pop().unwrap_or("");
    let before = hosts(&s[..s.len() - last.len()], &host);
    // What the page says of the element itself and of what is put into a slot counts for more.
    if let Some((slot, given)) = last.split_once("::slotted").filter(|x| x.1.starts_with('(')) {
        let (given, rest) = brackets(given);
        let slot = if slot.is_empty() { "slot" } else { slot };
        return format!(":where({before}{slot}{tree}>:is({given})){rest}");
    }
    if last.contains(":host") {
        let (own, part) = last.split_at(last.find("::").unwrap_or(last.len()));
        return format!("{before}:where({}){part}", hosts(own, &host));
    }
    let name = last.find(|c: char| c.is_ascii() && !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '*' | '|' | '\\')).unwrap_or(last.len());
    format!("{before}{}{tree}{}", &last[..name], &last[name..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_for_one_tree() {
        let short = |css: &str| scope(css, "7").replace("[data-ochre-tree~=\"7\"]", "[T]").replace("[data-ochre-host~=\"7\"]", "[H]");
        for (css, want) in [
            ("a{color:red}", "a[T]{color:red}"),
            ("a, .b > c:hover /* , */ ::before{x:y}", "a[T],.b > c:hover  [T]::before{x:y}"),
            ("*{a:b}[x=\"a,b c\"]{a:b}", "*[T]{a:b}[T][x=\"a,b c\"]{a:b}"),
            (":host{a:b}:host(.x) a{a:b}:host([y])::before{a:b}", ":where([H]){a:b}[H]:is(.x) a[T]{a:b}:where([H]:is([y]))::before{a:b}"),
            (":host-context(.dark) p{a:b}", "[H]:is(.dark,:is(.dark) *) p[T]{a:b}"),
            ("::slotted(a){a:b}.s::slotted(*){a:b}", ":where(slot[T]>:is(a)){a:b}:where(.s[T]>:is(*)){a:b}"),
            ("@media (x){a{b:c}}@keyframes k{from{a:b}}@import 'x';", "@media (x){a[T]{b:c}}@keyframes k{from{a:b}}@import 'x';"),
            ("li:nth-child(2n + 1)~b{a:b;&:hover{c:d}}", "li:nth-child(2n + 1)~b[T]{a:b;&:hover{c:d}}"),
        ] {
            assert_eq!(short(css), want, "{css}");
        }
    }

    #[test]
    fn damaged_sheets_do_no_harm() {
        for css in ["{", "}", "a{", ":host(", "::slotted(", "a,,b{", "@media{", "'", "\\", "/*", "ก>:hostข{}", ":host-context{}", " > {a:b}", "a\\"] {
            scope(css, "1");
        }
        scope(&"@media x{".repeat(10_000), "1");
        scope(&":host(".repeat(10_000), "1");
    }
}
