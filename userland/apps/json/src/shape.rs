//! Writes the values of a text again, easy to read or as short as it gets.

use crate::parse::{Doc, Kind};

/// How values are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    /// What stands before a line for every value that it lies in, or everything in one line.
    pub indent: Option<&'static str>,
    /// Puts names in the order of the alphabet.
    pub sorted: bool,
}

/// Writes a value with all that lies in it. Texts and numbers stay as they were written.
pub fn write(doc: &Doc, value: usize, shape: Shape) -> String {
    let mut out = String::new();
    put(&mut out, doc, value, shape, 0);
    out
}

fn put(out: &mut String, doc: &Doc, i: usize, shape: Shape, depth: usize) {
    let node = doc.node(i);
    if !node.kind.holds_others() || node.count == 0 {
        // What is empty may have spaces inside.
        out.push_str(match node.kind {
            Kind::Object => "{}",
            Kind::Array => "[]",
            _ => doc.raw(i),
        });
        return;
    }
    let object = node.kind == Kind::Object;
    let mut inside: Vec<usize> = doc.inside(i).collect();
    if object && shape.sorted {
        inside.sort_by_cached_key(|i| doc.name(*i).map(|n| n.into_owned()));
    }
    let line = |out: &mut String, depth: usize| {
        if let Some(indent) = shape.indent {
            out.push('\n');
            (0..depth).for_each(|_| out.push_str(indent));
        }
    };
    out.push(if object { '{' } else { '[' });
    for (n, child) in inside.into_iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        line(out, depth + 1);
        if let Some(name) = doc.raw_name(child) {
            out.push_str(name);
            out.push_str(if shape.indent.is_some() { ": " } else { ":" });
        }
        put(out, doc, child, shape, depth + 1);
    }
    line(out, depth);
    out.push(if object { '}' } else { ']' });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::MOST_DEPTH;

    fn shaped(t: &str, indent: Option<&'static str>, sorted: bool) -> String {
        write(&Doc::read(t.into()).unwrap(), 0, Shape { indent, sorted })
    }

    #[test]
    fn values_stay_what_they_are() {
        let t = r#"{ "b":[ 1.0 , 2e5,[ ]], "a" : { "z": "\u00e9\n", "y":{ } } }"#;
        assert_eq!(shaped(t, None, false), r#"{"b":[1.0,2e5,[]],"a":{"z":"\u00e9\n","y":{}}}"#);
        assert_eq!(shaped(t, None, true), r#"{"a":{"y":{},"z":"\u00e9\n"},"b":[1.0,2e5,[]]}"#);
        let long = shaped(t, Some("  "), false);
        assert_eq!(long, "{\n  \"b\": [\n    1.0,\n    2e5,\n    []\n  ],\n  \"a\": {\n    \"z\": \"\\u00e9\\n\",\n    \"y\": {}\n  }\n}");
        assert_eq!(shaped(&long, None, false), shaped(t, None, false));
    }

    #[test]
    fn a_name_that_comes_twice_is_kept() {
        assert_eq!(shaped(r#"{"b":1,"a":2,"b":3}"#, None, true), r#"{"a":2,"b":1,"b":3}"#);
    }

    #[test]
    fn deep_texts_are_written() {
        let deep = "[".repeat(MOST_DEPTH) + &"]".repeat(MOST_DEPTH);
        assert_eq!(shaped(&deep, None, false), deep);
    }
}
