//! Command-line programs. `userland/system/system` lists each of them under its name.
//!
//! Every tool is a function from its options to a result, which reads and writes through [`tool`];
//! so it can be tried without a terminal.

mod decimal;
mod regex;
pub mod tool;

pub mod accounts;
pub mod archives;
pub mod backup;
pub mod blocks;
pub mod calendar;
pub mod compare;
pub mod digest;
pub mod expr;
pub mod facts;
pub mod files;
pub mod info;
pub mod less;
pub mod lines;
pub mod live;
pub mod login;
pub mod network;
pub mod number;
pub mod search;
pub mod state;
pub mod system;
pub mod text;
