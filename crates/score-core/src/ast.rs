//! The graph a program parses into: nodes, ports, edges, guards.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::value::{Ty, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Lit(Value),
    Ref(String),
    /// A body to run per element: the `f` argument of `map` / `fold`.
    Sub(Box<SubGraph>),
}

/// A def body kept as a template: `inputs` are the param nodes the runtime
/// seeds for each call, `output` is the node and port that carry the result.
#[derive(Debug, Clone, PartialEq)]
pub struct SubGraph {
    /// The def this body came from: a container keeps the body
    /// inlined, but the name is what an exporter writes back (`f: inc`).
    pub def: String,
    /// Shared, not copied: a container clones the template per call site, and a
    /// clone that deep-copied the body would pay for the graph every time.
    pub graph: Arc<Graph>,
    /// The param nodes the runtime seeds, with the port they are read from.
    pub inputs: Vec<(String, String)>,
    pub output: (String, String),
}

/// A def's body, kept once and run at every call. `SubGraph` is a template
/// cloned per call site (a container's element body); this one is shared,
/// because a call is not an expansion: recursion runs the same body again.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    /// Shared with every frame that runs it: a call is not an expansion, so the
    /// body is one value with many readers.
    pub graph: Arc<Graph>,
    /// Argument nodes in the def's declared parameter order: (node, port).
    pub params: Vec<(String, String)>,
    /// Result nodes by declared output name: (name, (node, port)).
    pub outs: Vec<(String, (String, String))>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    /// `x |= Circle`: the left value is a sum, the right is one of its variants.
    IsVariant,
}

impl BinOp {
    /// The operator as a file writes it. A sentence that says `Gt` is talking to
    /// the compiler, and the reader wrote `>`.
    pub fn spelled(self) -> &'static str {
        use BinOp::*;
        match self {
            Add => "+",
            Sub => "-",
            Mul => "*",
            Div => "/",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            And => "&&",
            Or => "||",
            IsVariant => "|=",
        }
    }

    /// What this operator does to its two sides, in the words a reading uses.
    fn does(self) -> &'static str {
        use BinOp::*;
        match self {
            Add | Sub | Mul | Div => "works on Int",
            And | Or => "wants Bool",
            Lt | Le | Gt | Ge => "compares Int with Int or Text with Text",
            Eq | Ne => "compares values of any kind",
            IsVariant => "tests a sum against one of its cases",
        }
    }

    /// The sentence for two sides this operator cannot take.
    ///
    /// One sentence, two callers: a reading that can see both types when it reads
    /// the guard, and a run that could not and only finds out when the values
    /// arrive. Two voices for one mistake is how a reader learns that the same
    /// `+` is refused on line 3 in one program and quietly concatenates in
    /// another — the second only because the type was behind an `Dyn`.
    pub fn sides_error(self, a: &str, b: &str) -> String {
        // The one mistake a reader is likely to have meant: joining two texts is
        // `cat`, and a guard is where `+` looks like it should do it.
        let hint = if matches!(self, BinOp::Add) && a == "Text" && b == "Text" {
            ", and `cat(a, b)` is what joins two texts"
        } else {
            ""
        };
        format!(
            "`{}` {}, got {a} and {b}{hint}",
            self.spelled(),
            self.does()
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Lit(Value),
    /// A bare name inside a condition: a port of the edge's source node.
    Local(String),
    /// A variant name on the right of `|=`. Not a name of anything in the
    /// graph: it is a case of the sum on the left.
    Variant(String),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Guard {
    Always,
    When(Expr),
    Fallback,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub name: String,
    pub op: String,
    pub args: BTreeMap<String, Arg>,
    /// The exit port this node's value is stored under (its use site decides it).
    pub out_port: String,
    /// The line it was written on, in the file as written. Not part of the
    /// fingerprint: moving a node to another line does not change the graph,
    /// it changes where an error about it should point.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub from: (String, String),
    pub to: (String, String),
    /// Decides whether the edge carries a value this turn. An edge that closes
    /// a cycle is a back edge: its condition is what ends the ring.
    pub guard: Guard,
    /// The line the edge was written on, in the file as written. Like a node's,
    /// it is not in the fingerprint: an error about an edge should point at it.
    pub line: usize,
}

/// A constructor declared by `data`: the variant name is the identity, the
/// fields are its payload, and the name doubles as an output port.
#[derive(Debug, Clone, PartialEq)]
pub struct Ctor {
    pub sum: String,
    pub fields: Vec<(String, Ty)>,
}

/// A constructor set of an `enum`, keyed by variant name: the variant name is
/// the identity, the fields are its payload, and the name doubles as an output
/// port. See `Ctor`.
pub type Attrs = BTreeMap<String, Option<String>>;
/// A list of named, typed ports.
pub type Fields = Vec<(String, Ty)>;
/// What a `def` promises: its parameters and its outputs.
pub type Signature = (Fields, Fields);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Constructor set of each `enum`, keyed by variant name.
    pub ctors: BTreeMap<String, Ctor>,
    /// Fields of each `struct`; the struct name is also its constructor.
    pub structs: BTreeMap<String, Vec<(String, Ty)>>,
    /// `@doc` / `@tag` written above a node, keyed by the node's name.
    pub node_attrs: BTreeMap<String, Attrs>,
    /// The same, written above a declaration and keyed by its name.
    pub decl_attrs: BTreeMap<String, Attrs>,
    /// Declared signatures, kept so a graph can be rendered back. A def's body
    /// lives in `defs`, one frame per call; this is only what it promises.
    pub sigs: BTreeMap<String, Signature>,
    /// `const` declarations. The parser substitutes them at every use, so the
    /// graph does not need them — they are kept for the text that exports it.
    /// Not in the fingerprint: a changed constant already changes the literal
    /// it was substituted into.
    pub consts: BTreeMap<String, Value>,
    /// Output types for nodes that have no static operator signature: a step
    /// whose type is worked out while checking (a field read, a call's exit, a
    /// literal, an element).
    pub node_tys: BTreeMap<String, Ty>,
    /// What the host says its methods carry, keyed by method name. The program
    /// text cannot know this — a binding arrives from outside — so it is not
    /// part of the fingerprint, and a method nobody described answers `Dyn`.
    pub method_tys: BTreeMap<String, Ty>,
    /// The body behind each `def` name. A call is a node like any other; its
    /// `op` is the def name, and the runtime finds the body here.
    pub defs: BTreeMap<String, Body>,
}

impl Graph {
    pub fn node(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.name == name)
    }

    /// FNV-1a over a canonical dump: nodes in order with their ports and
    /// arguments, then edges with their guards. Two graphs that differ in any
    /// of it hash apart; two that differ only in layout hash the same.
    pub fn fingerprint(&self) -> u64 {
        self.hash(true)
    }

    /// Everything this graph is, apart from the defs it was parsed alongside:
    /// a body's copy of them is only the declarations that happened to be read
    /// before it, which is not part of what the body means.
    pub fn content_fingerprint(&self) -> u64 {
        self.hash(false)
    }

    fn hash(&self, with_defs: bool) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for n in &self.nodes {
            field(&mut h, "n");
            field(&mut h, &n.name);
            field(&mut h, &n.op);
            field(&mut h, &n.out_port);
            for (k, a) in &n.args {
                field(&mut h, "a");
                field(&mut h, k);
                match a {
                    Arg::Sub(sub) => {
                        field(&mut h, &format!("{:016x}", sub.graph.fingerprint()));
                        for input in &sub.inputs {
                            field(&mut h, &input.0);
                            field(&mut h, &input.1);
                        }
                        field(&mut h, &sub.output.0);
                        field(&mut h, &sub.output.1);
                    }
                    other => field(&mut h, &format!("{other:?}")),
                }
            }
        }
        for e in &self.edges {
            field(&mut h, "e");
            field(&mut h, &e.from.0);
            field(&mut h, &e.from.1);
            field(&mut h, &e.to.0);
            field(&mut h, &e.to.1);
            field(&mut h, &format!("{:?}", e.guard));
        }
        for (name, ctor) in &self.ctors {
            field(&mut h, "d");
            field(&mut h, name);
            field(&mut h, &ctor.sum);
            for (f, t) in &ctor.fields {
                field(&mut h, f);
                field(&mut h, &t.name());
            }
        }
        for (name, fields) in &self.structs {
            field(&mut h, "s");
            field(&mut h, name);
            for (f, t) in fields {
                field(&mut h, f);
                field(&mut h, &t.name());
            }
        }
        if with_defs {
            // A def body is part of the program, not a detail of how it was
            // written: changing a body has to change the fingerprint, or a
            // journal from the old program would be resumed against the new one.
            for (name, body) in &self.defs {
                field(&mut h, "f");
                field(&mut h, name);
                field(&mut h, &format!("{:x}", body.graph.content_fingerprint()));
                for (node, port) in &body.params {
                    field(&mut h, node);
                    field(&mut h, port);
                }
                for (out, (node, port)) in &body.outs {
                    field(&mut h, out);
                    field(&mut h, node);
                    field(&mut h, port);
                }
            }
        }
        h
    }
}

fn field(h: &mut u64, s: &str) {
    for b in s.as_bytes() {
        *h ^= u64::from(*b);
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
    *h ^= 0x1f;
    *h = h.wrapping_mul(0x100_0000_01b3);
}
