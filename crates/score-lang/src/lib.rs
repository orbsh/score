//! score-lang: the text surface — what a program is written in, and what a graph
//! is printed back as.
//!
//! This crate is one source of a graph, not part of the engine: `score-core` does
//! not depend on it, and nothing in the engine may. A program is a graph; text is
//! one way to write one down, so reading text and printing text both live here.

pub mod lexer;
pub mod parser;
pub mod render;

pub use parser::parse;
pub use render::{graph_text, source};