//! score-core: the engine. A program is a graph; text is one source of it and
//! lives in `score-lang`, which depends on this crate and never the other way.

pub mod ast;
pub mod codec;
pub mod collections;
pub mod exec;
pub mod interface;
pub mod journal;
pub mod methods;
pub mod ops;
pub mod types;
pub mod validate;
pub mod value;

pub use ast::{Arg, Edge, Expr, Graph, Guard, Node};
pub use collections::Rand;
pub use exec::{
    Entry, Instance, Phase, Run, Step, run, run_from, run_from_methods, run_with, run_with_methods,
};
pub use interface::{Interface, Needs, Param, needs};
pub use methods::{MethodTable, Methods, Std};
pub use validate::{validate, validate_with};
pub use value::{Ty, Value};
