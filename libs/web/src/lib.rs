//! The part of a web page that is not drawn: HTML into a DOM, and the DOM as
//! scripts see it (the drawing is done by the Browser's layout engine).
//!
//! Written from the WHATWG HTML and DOM Living Standards (tokenization and tree
//! construction, simplified) and Selectors Level 3/4.
//!
//! Input may be hostile. Every stage has limits ([`Limits`]): input size, DOM
//! nodes and nesting depth (deeper content is attached at the limit). Nothing
//! recurses deeper than a fixed bound, no input makes it panic, and all work is
//! linear or close to it in the input size.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod css;
pub mod data_url;
pub mod dom;
pub mod fetch;
pub mod html;
pub mod script;
pub mod url;

pub use data_url::data_url;
pub use dom::{Attr, Document, Node, NodeData, NodeId};
pub use html::parse_html;
pub use script::ScriptHost;

/// Bounds on the work any input can cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of HTML looked at; the rest is ignored.
    pub max_input: usize,
    /// DOM nodes; parsing stops when reached (the document is marked truncated).
    pub max_nodes: usize,
    /// Depth of open elements; deeper elements are attached at this depth.
    pub max_depth: usize,
    /// Attributes kept per element.
    pub max_attrs: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_input: 16 << 20, max_nodes: 100_000, max_depth: 512, max_attrs: 64 }
    }
}

/// The longest prefix of `s` of at most `max` bytes that ends on a char boundary.
pub(crate) fn truncate_str(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
