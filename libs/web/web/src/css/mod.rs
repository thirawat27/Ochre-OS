//! The parts of CSS that scripts need: selectors and the tokens they are made of.

pub mod scope;
pub mod selector;
pub mod tokenizer;

/// Takes a style sheet, or what is inside the braces of one, apart into its rules.
pub fn rules(css: &str) -> alloc::vec::Vec<&str> {
    let mut out = alloc::vec::Vec::new();
    let mut one = |from: usize, to: usize| {
        let r = css[from..to].trim();
        if !r.is_empty() && r != ";" {
            out.push(r);
        }
    };
    let b = css.as_bytes();
    let (mut i, mut from, mut depth) = (0, 0, 0usize);
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let end = css.get(i + 2..).and_then(|r| r.find("*/")).map_or(b.len(), |n| i + n + 4);
                // One before a rule is not part of it.
                if css[from..i].trim().is_empty() {
                    from = end;
                }
                i = end;
                continue;
            }
            q @ (b'"' | b'\'') => {
                i += 1;
                while i < b.len() && b[i] != q && b[i] != b'\n' {
                    i += 1 + usize::from(b[i] == b'\\');
                }
            }
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    one(from, i + 1);
                    from = i + 1;
                }
            }
            b';' if depth == 0 => {
                one(from, i + 1);
                from = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    one(from.min(css.len()), css.len());
    out
}
