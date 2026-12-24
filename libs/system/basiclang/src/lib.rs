//! The script language of Ochre: a BASIC with blocks, without line numbers (docs/BASIC.md).
//!
//! The text becomes signs (`lex`), those become a list of small steps (`compile`), and `run` goes
//! through the steps. Neither blocks nor calls use the stack of the program, so a script cannot
//! make it end; what it may use is bounded by the numbers below. Everything outside of the
//! language goes through [`System`], which the tests replace.

mod code;
mod compile;
mod files;
mod functions;
mod lex;
mod run;
mod system;
mod value;
pub mod words;

pub use compile::{Problem, check};
pub use run::{Basic, Ended};
pub use system::{Mode, Now, Stream, System};

/// The longest text in a variable, in bytes.
pub const MAX_TEXT: usize = 8 << 20;
/// All texts and arrays together, in bytes.
pub const MAX_MEMORY: usize = 64 << 20;
/// Elements of one array.
pub const MAX_ELEMENTS: usize = 1_000_000;
/// Dimensions of an array.
pub const MAX_DIMENSIONS: usize = 4;
/// Calls of SUB, FUNCTION and GOSUB inside each other.
pub const MAX_CALLS: usize = 1000;
/// The longest script, in bytes.
pub const MAX_SCRIPT: usize = 1 << 20;
/// Parentheses inside each other, and blocks inside each other.
pub const MAX_NESTING: usize = 100;
/// Files open at the same time.
pub const MAX_FILES: usize = 16;
