//! A JavaScript engine for Ochre OS, written from the ECMAScript language
//! specification: a lexer, a parser to a syntax tree, a compiler to
//! instructions of a stack machine, and that machine over a heap with a
//! mark-and-sweep collector that also runs in the middle of long scripts.
//!
//! Language: ECMAScript 2023 as pages use it, with modules, generators,
//! async functions, proxies, typed arrays, BigInt and the basics of `Intl`
//! (English and Thai). Missing: `with`, direct `eval` (it always runs in the
//! global scope), the `v` flag of regular expressions, shared memory.
//!
//! Every run is bounded: a step budget ([`Interp::step_limit`]), the depth of
//! calls and of nested syntax, the number of objects, the memory behind them,
//! array and string sizes, and the steps of each regular expression match.
//! Running out of steps or memory stops the script with an error that it
//! cannot catch; the embedding program keeps running.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod array;
pub mod ast;
pub mod bigint;
mod builtins;
mod code;
mod collections;
mod compile;
mod date;
pub mod heap;
pub mod interp;
mod json;
mod jsstr;
pub mod lexer;
mod module;
mod names;
mod normalize;
mod number;
mod object;
pub mod parser;
pub mod regex;
mod text;
mod typed;
mod unidata;
pub mod value;
mod vm;

pub use heap::{Kind, Marker, PropKey};
pub use interp::{Ctl, Host, Interp, NativeCall, NativeFn, Res, ResolveUrl, arg};
pub use value::{JsStr, NOT_THERE, ObjId, Value};

#[cfg(test)]
mod tests;
