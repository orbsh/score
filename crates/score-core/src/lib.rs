//! score-core: a first vertical slice of the language.

pub mod ast;
pub mod codec;
pub mod collections;
pub mod exec;
pub mod interface;
pub mod journal;
pub mod lexer;
pub mod methods;
pub mod ops;
pub mod parser;
pub mod render;
pub mod types;
pub mod validate;
pub mod value;

pub use ast::{Arg, Edge, Expr, Graph, Guard, Node};
pub use collections::Rand;
pub use exec::{Entry, Run, run, run_from, run_from_methods, run_with, run_with_methods};
pub use interface::{Interface, Needs, Param, needs};
pub use methods::{MethodTable, Methods, Std};
pub use parser::parse;
pub use validate::{validate, validate_with};
pub use value::{Ty, Value};
