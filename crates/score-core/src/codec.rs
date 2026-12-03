//! The bytes a graph is: one form, no schema, no dependencies.
//!
//! Hand-written the way the journal's JSON reader is, because the engine has to
//! read a graph it did not write. Two properties are load-bearing and easy to
//! lose:
//!
//! - **The fingerprint comes from the graph, never from these bytes.** Two
//!   writers that happen to order a map differently would otherwise give one
//!   program two identities, and a journal would stop matching its program.
//! - **`node_tys` and `method_tys` are not written.** The first is worked out
//!   again while reading (same reason it is not in the fingerprint); the second
//!   arrives from the host, and a file that carried it would be claiming what a
//!   binding says.
//!
//! Lines are written: they are metadata, and a claim about a node is easier to
//! follow when it can name the line the node was written on.

use std::collections::BTreeMap;

use crate::ast::{Arg, Attrs, BinOp, Body, Ctor, Edge, Expr, Graph, Guard, Node, SubGraph};
use crate::types::record_derived;
use crate::value::{Ty, Value};

/// What a graph begins with, so a text file cannot be mistaken for one.
pub const MAGIC: &[u8; 4] = b"SCRG";
/// What this build writes. `decode` reads this version and older ones.
pub const VERSION: u16 = 1;

/// How deep a graph may nest inside itself. A container's body is a graph in a
/// node's argument, so the bytes can nest; without a bound a hostile file would
/// overflow the stack while being read, which cannot be caught.
const MAX_DEPTH: usize = 64;

const BINOPS: [BinOp; 13] = [
    BinOp::Add,
    BinOp::Sub,
    BinOp::Mul,
    BinOp::Div,
    BinOp::Eq,
    BinOp::Ne,
    BinOp::Lt,
    BinOp::Le,
    BinOp::Gt,
    BinOp::Ge,
    BinOp::And,
    BinOp::Or,
    BinOp::IsVariant,
];

fn short(what: &str) -> String {
    format!("the bytes end in the middle of {what}")
}

struct W(Vec<u8>);

impl W {
    fn byte(&mut self, v: u8) {
        self.0.push(v);
    }

    fn count(&mut self, n: usize) {
        let n = u32::try_from(n).expect("a graph this size does not fit in the format");
        self.0.extend_from_slice(&n.to_le_bytes());
    }

    fn text(&mut self, s: &str) {
        self.count(s.len());
        self.0.extend_from_slice(s.as_bytes());
    }

    fn int(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn graph(&mut self, g: &Graph) {
        self.count(g.nodes.len());
        for n in &g.nodes {
            self.node(n);
        }
        // The entry's declared type is not worked out — it *is* the declaration,
        // and `exec::input_seed` reads it to refuse a value of the wrong shape.
        // It is the one thing in `node_tys` that has to travel.
        match g.nodes.iter().find(|n| n.op == "input") {
            Some(n) if g.node_tys.contains_key(&n.name) => {
                self.byte(1);
                self.text(&n.name);
                self.ty(&g.node_tys[&n.name]);
            }
            _ => self.byte(0),
        }
        self.count(g.edges.len());
        for e in &g.edges {
            self.edge(e);
        }
        self.count(g.ctors.len());
        for (name, c) in &g.ctors {
            self.text(name);
            self.text(&c.sum);
            self.fields(&c.fields);
        }
        self.count(g.structs.len());
        for (name, fields) in &g.structs {
            self.text(name);
            self.fields(fields);
        }
        self.count(g.node_attrs.len());
        for (name, attrs) in &g.node_attrs {
            self.text(name);
            self.attrs(attrs);
        }
        self.count(g.decl_attrs.len());
        for (name, attrs) in &g.decl_attrs {
            self.text(name);
            self.attrs(attrs);
        }
        self.count(g.sigs.len());
        for (name, sig) in &g.sigs {
            self.text(name);
            self.fields(&sig.0);
            self.fields(&sig.1);
        }
        self.count(g.consts.len());
        for (name, v) in &g.consts {
            self.text(name);
            self.value(v);
        }
        self.count(g.defs.len());
        for (name, body) in &g.defs {
            self.text(name);
            self.graph(&body.graph);
            self.count(body.params.len());
            for (node, port) in &body.params {
                self.text(node);
                self.text(port);
            }
            self.count(body.outs.len());
            for (out, (node, port)) in &body.outs {
                self.text(out);
                self.text(node);
                self.text(port);
            }
        }
    }

    fn node(&mut self, n: &Node) {
        self.text(&n.name);
        self.text(&n.op);
        self.text(&n.out_port);
        self.count(n.line);
        self.count(n.args.len());
        for (port, a) in &n.args {
            self.text(port);
            self.arg(a);
        }
    }

    fn arg(&mut self, a: &Arg) {
        match a {
            Arg::Lit(v) => {
                self.byte(0);
                self.value(v);
            }
            Arg::Ref(r) => {
                self.byte(1);
                self.text(r);
            }
            Arg::Sub(sub) => {
                self.byte(2);
                self.text(&sub.def);
                self.graph(&sub.graph);
                self.count(sub.inputs.len());
                for (node, port) in &sub.inputs {
                    self.text(node);
                    self.text(port);
                }
                self.text(&sub.output.0);
                self.text(&sub.output.1);
            }
        }
    }

    fn edge(&mut self, e: &Edge) {
        self.text(&e.from.0);
        self.text(&e.from.1);
        self.text(&e.to.0);
        self.text(&e.to.1);
        match &e.guard {
            Guard::Always => self.byte(0),
            Guard::When(x) => {
                self.byte(1);
                self.expr(x);
            }
            Guard::Fallback => self.byte(2),
        }
        self.count(e.line);
    }

    fn expr(&mut self, x: &Expr) {
        match x {
            Expr::Lit(v) => {
                self.byte(0);
                self.value(v);
            }
            Expr::Local(name) => {
                self.byte(1);
                self.text(name);
            }
            Expr::Variant(name) => {
                self.byte(2);
                self.text(name);
            }
            Expr::Bin(op, a, b) => {
                self.byte(3);
                let at = BINOPS
                    .iter()
                    .position(|o| o == op)
                    .expect("every operator is in the list");
                self.byte(at as u8);
                self.expr(a);
                self.expr(b);
            }
            Expr::Not(inner) => {
                self.byte(4);
                self.expr(inner);
            }
        }
    }

    fn fields(&mut self, fields: &[(String, Ty)]) {
        self.count(fields.len());
        for (name, t) in fields {
            self.text(name);
            self.ty(t);
        }
    }

    fn attrs(&mut self, attrs: &Attrs) {
        self.count(attrs.len());
        for (name, v) in attrs {
            self.text(name);
            match v {
                Some(v) => {
                    self.byte(1);
                    self.text(v);
                }
                None => self.byte(0),
            }
        }
    }

    fn ty(&mut self, t: &Ty) {
        match t {
            Ty::Int => self.byte(0),
            Ty::Text => self.byte(1),
            Ty::Bool => self.byte(2),
            Ty::Unit => self.byte(3),
            Ty::List(inner) => {
                self.byte(4);
                self.ty(inner);
            }
            Ty::Record => self.byte(5),
            Ty::Dyn => self.byte(6),
            Ty::Named(name) => {
                self.byte(7);
                self.text(name);
            }
            Ty::Var(name) => {
                self.byte(8);
                self.text(name);
            }
            Ty::Union(members) => {
                self.byte(9);
                self.count(members.len());
                for m in members {
                    self.ty(m);
                }
            }
        }
    }

    fn value(&mut self, v: &Value) {
        match v {
            Value::Int(i) => {
                self.byte(0);
                self.int(*i);
            }
            Value::Text(t) => {
                self.byte(1);
                self.text(t);
            }
            Value::Bool(b) => {
                self.byte(2);
                self.byte(u8::from(*b));
            }
            Value::Unit => self.byte(3),
            Value::List(items) => {
                self.byte(4);
                self.count(items.len());
                for v in items {
                    self.value(v);
                }
            }
            Value::Record(fields) => {
                self.byte(5);
                self.count(fields.len());
                for (k, v) in fields {
                    self.text(k);
                    self.value(v);
                }
            }
            Value::Variant { tag, fields } => {
                self.byte(6);
                self.text(tag);
                self.count(fields.len());
                for (k, v) in fields {
                    self.text(k);
                    self.value(v);
                }
            }
        }
    }
}

struct R<'a> {
    b: &'a [u8],
    at: usize,
    depth: usize,
}

impl<'a> R<'a> {
    fn take(&mut self, n: usize, what: &str) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).ok_or_else(|| short(what))?;
        let slice = self.b.get(self.at..end).ok_or_else(|| short(what))?;
        self.at = end;
        Ok(slice)
    }

    fn byte(&mut self, what: &str) -> Result<u8, String> {
        let b = self.take(1, what)?;
        Ok(b[0])
    }

    fn count(&mut self, what: &str) -> Result<usize, String> {
        let b = self.take(4, what)?;
        let n = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
        // Every item costs at least one byte, so a count past the end of the
        // file is a lie: refuse it here rather than allocating for it.
        if n > self.b.len() - self.at {
            return Err(format!(
                "a count of {n} {what} is more than the {} bytes left",
                self.b.len() - self.at
            ));
        }
        Ok(n)
    }

    fn int(&mut self, what: &str) -> Result<i64, String> {
        let b = self.take(8, what)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn text(&mut self, what: &str) -> Result<String, String> {
        let n = self.count(what)?;
        let b = self.take(n, what)?;
        std::str::from_utf8(b)
            .map(|s| s.to_string())
            .map_err(|_| format!("{what} is not valid text"))
    }

    fn graph(&mut self) -> Result<Graph, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!(
                "the graph nests deeper than {MAX_DEPTH}: a body inside a body inside …"
            ));
        }
        let mut g = Graph::default();
        for _ in 0..self.count("nodes")? {
            g.nodes.push(self.node()?);
        }
        let input_ty = match self.byte("the entry's type")? {
            0 => None,
            1 => {
                let name = self.text("the entry's name")?;
                Some((name, self.ty()?))
            }
            other => return Err(format!("{other} is not an entry marker")),
        };
        for _ in 0..self.count("edges")? {
            g.edges.push(self.edge()?);
        }
        for _ in 0..self.count("constructors")? {
            let name = self.text("a variant name")?;
            let sum = self.text("an enum name")?;
            let fields = self.fields()?;
            g.ctors.insert(name, Ctor { sum, fields });
        }
        for _ in 0..self.count("structs")? {
            let name = self.text("a struct name")?;
            let fields = self.fields()?;
            g.structs.insert(name, fields);
        }
        for _ in 0..self.count("node attributes")? {
            let name = self.text("a node name")?;
            let attrs = self.attrs()?;
            g.node_attrs.insert(name, attrs);
        }
        for _ in 0..self.count("declaration attributes")? {
            let name = self.text("a declaration name")?;
            let attrs = self.attrs()?;
            g.decl_attrs.insert(name, attrs);
        }
        for _ in 0..self.count("signatures")? {
            let name = self.text("a def name")?;
            let ins = self.fields()?;
            let outs = self.fields()?;
            g.sigs.insert(name, (ins, outs));
        }
        for _ in 0..self.count("constants")? {
            let name = self.text("a constant name")?;
            let v = self.value()?;
            g.consts.insert(name, v);
        }
        for _ in 0..self.count("def bodies")? {
            let name = self.text("a def name")?;
            let graph = self.graph()?;
            let mut params = Vec::new();
            for _ in 0..self.count("parameters")? {
                let node = self.text("a parameter node")?;
                let port = self.text("a parameter port")?;
                params.push((node, port));
            }
            let mut outs = Vec::new();
            for _ in 0..self.count("outputs")? {
                let out = self.text("an output name")?;
                let node = self.text("an output node")?;
                let port = self.text("an output port")?;
                outs.push((out, (node, port)));
            }
            g.defs.insert(
                name,
                Body {
                    graph,
                    params,
                    outs,
                },
            );
        }
        if let Some((name, ty)) = input_ty {
            g.node_tys.insert(name, ty);
        }
        self.depth -= 1;
        Ok(g)
    }

    fn node(&mut self) -> Result<Node, String> {
        let name = self.text("a node name")?;
        let op = self.text("an operator name")?;
        let out_port = self.text("an output port")?;
        let line = self.count("a line number")?;
        let mut args = BTreeMap::new();
        for _ in 0..self.count("arguments")? {
            let port = self.text("an argument name")?;
            let a = self.arg()?;
            args.insert(port, a);
        }
        Ok(Node {
            name,
            op,
            args,
            out_port,
            line,
        })
    }

    fn arg(&mut self) -> Result<Arg, String> {
        match self.byte("an argument")? {
            0 => Ok(Arg::Lit(self.value()?)),
            1 => Ok(Arg::Ref(self.text("a name")?)),
            2 => {
                let def = self.text("a def name")?;
                let graph = self.graph()?;
                let mut inputs = Vec::new();
                for _ in 0..self.count("body inputs")? {
                    let node = self.text("a parameter node")?;
                    let port = self.text("a parameter port")?;
                    inputs.push((node, port));
                }
                let n = self.text("an output node")?;
                let p = self.text("an output port")?;
                Ok(Arg::Sub(Box::new(SubGraph {
                    def,
                    graph,
                    inputs,
                    output: (n, p),
                })))
            }
            other => Err(format!("{other} is not an argument marker")),
        }
    }

    fn edge(&mut self) -> Result<Edge, String> {
        let from = (self.text("an edge's source")?, self.text("a source port")?);
        let to = (self.text("an edge's target")?, self.text("a target port")?);
        let guard = match self.byte("a guard")? {
            0 => Guard::Always,
            1 => Guard::When(self.expr()?),
            2 => Guard::Fallback,
            other => return Err(format!("{other} is not a guard marker")),
        };
        let line = self.count("a line number")?;
        Ok(Edge {
            from,
            to,
            guard,
            line,
        })
    }

    fn expr(&mut self) -> Result<Expr, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!(
                "a condition nests deeper than {MAX_DEPTH}: brackets inside brackets inside …"
            ));
        }
        let x = match self.byte("a condition")? {
            0 => Expr::Lit(self.value()?),
            1 => Expr::Local(self.text("a name in a condition")?),
            2 => Expr::Variant(self.text("a variant name")?),
            3 => {
                let at = self.byte("an operator in a condition")? as usize;
                let op = *BINOPS
                    .get(at)
                    .ok_or_else(|| format!("{at} is not a condition operator this build knows"))?;
                let a = self.expr()?;
                let b = self.expr()?;
                Expr::Bin(op, Box::new(a), Box::new(b))
            }
            4 => Expr::Not(Box::new(self.expr()?)),
            other => return Err(format!("{other} is not a condition marker")),
        };
        self.depth -= 1;
        Ok(x)
    }

    fn fields(&mut self) -> Result<Vec<(String, Ty)>, String> {
        let mut fields = Vec::new();
        for _ in 0..self.count("fields")? {
            let name = self.text("a field name")?;
            let t = self.ty()?;
            fields.push((name, t));
        }
        Ok(fields)
    }

    fn attrs(&mut self) -> Result<Attrs, String> {
        let mut attrs = BTreeMap::new();
        for _ in 0..self.count("attributes")? {
            let name = self.text("an attribute name")?;
            let v = match self.byte("an attribute value")? {
                0 => None,
                1 => Some(self.text("an attribute value")?),
                other => return Err(format!("{other} is not an attribute marker")),
            };
            attrs.insert(name, v);
        }
        Ok(attrs)
    }

    fn ty(&mut self) -> Result<Ty, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!(
                "a type nests deeper than {MAX_DEPTH}: lists inside lists inside …"
            ));
        }
        let t = match self.byte("a type")? {
            0 => Ty::Int,
            1 => Ty::Text,
            2 => Ty::Bool,
            3 => Ty::Unit,
            4 => Ty::List(Box::new(self.ty()?)),
            5 => Ty::Record,
            6 => Ty::Dyn,
            7 => Ty::Named(self.text("a type name")?),
            8 => Ty::Var(self.text("a type variable")?),
            9 => {
                let mut members = Vec::new();
                for _ in 0..self.count("union members")? {
                    members.push(self.ty()?);
                }
                Ty::union(members)
            }
            other => return Err(format!("{other} is not a type marker")),
        };
        self.depth -= 1;
        Ok(t)
    }

    fn value(&mut self) -> Result<Value, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!("a value nests deeper than {MAX_DEPTH}"));
        }
        let v = match self.byte("a value")? {
            0 => Value::Int(self.int("an integer")?),
            1 => Value::Text(self.text("a text")?),
            2 => match self.byte("a bool")? {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                other => return Err(format!("{other} is not a bool")),
            },
            3 => Value::Unit,
            4 => {
                let mut items = Vec::new();
                for _ in 0..self.count("list items")? {
                    items.push(self.value()?);
                }
                Value::List(items)
            }
            5 => {
                let mut fields = BTreeMap::new();
                for _ in 0..self.count("record fields")? {
                    let k = self.text("a record key")?;
                    let v = self.value()?;
                    fields.insert(k, v);
                }
                Value::Record(fields)
            }
            6 => {
                let tag = self.text("a variant name")?;
                let mut fields = BTreeMap::new();
                for _ in 0..self.count("variant fields")? {
                    let k = self.text("a field name")?;
                    let v = self.value()?;
                    fields.insert(k, v);
                }
                Value::Variant { tag, fields }
            }
            other => return Err(format!("{other} is not a value marker")),
        };
        self.depth -= 1;
        Ok(v)
    }
}

impl Graph {
    /// The bytes this graph is. Reversible: `Graph::decode` gives back a graph
    /// with the same fingerprint, the same export, and the same behaviour.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W(Vec::with_capacity(256));
        w.0.extend_from_slice(MAGIC);
        w.0.extend_from_slice(&VERSION.to_le_bytes());
        w.graph(self);
        w.0
    }

    /// Read a graph back. Everything the checker derives is worked out again
    /// while reading, so a file does not have to agree with this build about
    /// what a program's types are.
    pub fn decode(bytes: &[u8]) -> Result<Graph, String> {
        if bytes.get(..4) != Some(&MAGIC[..]) {
            return Err(
                "this is not a score graph: the bytes do not begin with `SCRG`".to_string(),
            );
        }
        let version = match bytes.get(4..6) {
            Some(b) => u16::from_le_bytes([b[0], b[1]]),
            None => return Err(short("the header")),
        };
        if version > VERSION {
            return Err(format!(
                "this graph is version {version}, and this build reads up to {VERSION}"
            ));
        }
        let mut r = R {
            b: bytes,
            at: 6,
            depth: 0,
        };
        let mut g = r.graph()?;
        if r.at != bytes.len() {
            return Err(format!(
                "{} bytes are left after the graph ends",
                bytes.len() - r.at
            ));
        }
        fill(&mut g);
        Ok(g)
    }
}

/// What the parser writes while it builds a graph, redone from the bytes: a
/// parameter's type (it is the def's declaration, not something that can be
/// derived), then whatever `record_derived` works out. Two passes because a
/// type written too late would be read as `Dyn` and then kept — `node_tys` is
/// the first thing the checker looks at.
///
/// A container's template needs both too: it is a copy of a body, and no
/// checker walks it, so nothing fills it unless this does.
fn fill(g: &mut Graph) {
    seed_all(g);
    record_derived(g);
}

fn seed_all(g: &mut Graph) {
    seed_params(g);
    let sigs = g.sigs.clone();
    for n in &mut g.nodes {
        for a in n.args.values_mut() {
            if let Arg::Sub(sub) = a {
                if let Some((ins, _)) = sigs.get(&sub.def) {
                    for (_, port) in &sub.inputs {
                        if let Some((_, ty)) = ins.iter().find(|(p, _)| p == port) {
                            sub.graph.node_tys.insert(port.clone(), ty.clone());
                        }
                    }
                }
                seed_all(&mut sub.graph);
            }
        }
    }
    for body in g.defs.values_mut() {
        seed_all(&mut body.graph);
    }
}

/// A parameter's type is the def's declaration. The parser writes it while it
/// builds the body; a graph that arrives as bytes has to do the same, or every
/// body would read `Dyn` for its own parameters and every check inside a body
/// would pass. A body carries its own copy of the defs it could see, so the
/// copies are seeded too.
fn seed_params(g: &mut Graph) {
    let sigs = g.sigs.clone();
    for (name, body) in g.defs.iter_mut() {
        if let Some((ins, _)) = sigs.get(name) {
            for (_, port) in &body.params {
                if let Some((_, ty)) = ins.iter().find(|(p, _)| p == port) {
                    body.graph.node_tys.insert(port.clone(), ty.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parser, render, validate};

    fn build(src: &str) -> Graph {
        parser::parse(src).expect("parse")
    }

    /// Every program in the corpus is a program after a trip through the bytes:
    /// the same fingerprint, the same graph field for field, and the same text
    /// when it is exported again.
    #[test]
    fn every_example_round_trips_through_bytes() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).expect("the examples directory") {
            let path = entry.expect("an entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("score") {
                continue;
            }
            let src = std::fs::read_to_string(&path).expect("read");
            let g = match parser::parse(&src) {
                Ok(g) => g,
                Err(e) => panic!("{}: {e}", path.display()),
            };
            let bytes = g.encode();
            let back = match Graph::decode(&bytes) {
                Ok(b) => b,
                Err(e) => panic!("{}: {e}", path.display()),
            };
            assert_eq!(
                g.fingerprint(),
                back.fingerprint(),
                "{}: the fingerprint changed",
                path.display()
            );
            assert_eq!(g, back, "{}: the graph came back different", path.display());
            assert_eq!(
                render::source(&g),
                render::source(&back),
                "{}: it exports differently",
                path.display()
            );
            seen += 1;
        }
        assert!(seen >= 44, "the corpus went missing: {seen} examples");
    }

    /// The bytes say what the program is, not how it was laid out — and the
    /// types the checker worked out are not in them, because reading works them
    /// out again (the same reason they are not in the fingerprint).
    #[test]
    fn the_bytes_carry_the_program_and_the_lines() {
        let g = build("x = lit(value: 1)\n");
        let bytes = g.encode();
        assert_eq!(&bytes[..4], MAGIC);
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), VERSION);

        // A line is metadata: moving a node changes the bytes, not the program.
        let moved = build("\n\n# a comment\nx = lit(value: 1)\n");
        assert_eq!(moved.fingerprint(), g.fingerprint());
        assert_ne!(moved.encode(), bytes, "the line is not in the bytes");

        // A changed value is the program.
        let changed = build("x = lit(value: 2)\n");
        assert_ne!(changed.fingerprint(), g.fingerprint());
        assert_ne!(changed.encode(), bytes);

        // What the checker derived is not written: it is not part of what the
        // program says, and a file should not decide it.
        let typed = build(include_str!("../../../examples/capture.score"));
        assert!(
            !typed.node_tys.is_empty(),
            "this example is supposed to have derived types"
        );
        let mut naked = typed.clone();
        naked.node_tys.clear();
        assert_eq!(
            typed.encode(),
            naked.encode(),
            "a derived type reached the bytes"
        );
    }

    /// A file that is cut short, or is not a graph at all, is refused — never
    /// half-read. Every prefix of a real graph is a file someone could hold.
    #[test]
    fn a_broken_file_is_refused_and_never_half_read() {
        let g = build(include_str!("../../../examples/containers.score"));
        let bytes = g.encode();
        for cut in 0..bytes.len() {
            match Graph::decode(&bytes[..cut]) {
                Ok(_) => panic!("a file cut at {cut} of {} was read as a graph", bytes.len()),
                Err(e) => assert!(!e.is_empty(), "a refusal with nothing to say"),
            }
        }

        let mut wrong = bytes.clone();
        wrong[0] = b'X';
        assert!(
            Graph::decode(&wrong)
                .unwrap_err()
                .contains("not a score graph"),
            "a text file was read as a graph"
        );

        let mut newer = bytes.clone();
        newer[4..6].copy_from_slice(&(VERSION + 1).to_le_bytes());
        assert!(
            Graph::decode(&newer).unwrap_err().contains("version"),
            "a newer file was half-read"
        );

        // A count that promises more than the file holds is refused before
        // anything is allocated for it.
        let mut liar = bytes.clone();
        let at = liar.len() - 4;
        liar[at..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Graph::decode(&liar).is_err());
    }

    /// The text front end refuses things while reading them. A graph that
    /// arrives as bytes has no reader to do that, so the checker is the only
    /// line — which is why the bytes are worth having tests for.
    #[test]
    fn a_graph_the_text_cannot_reach_is_still_checked() {
        let lit = |name: &str| Node {
            name: name.to_string(),
            op: "lit".to_string(),
            args: BTreeMap::from([("value".to_string(), Arg::Lit(Value::Int(1)))]),
            out_port: "out".to_string(),
            line: 0,
        };

        let mut twice = Graph::default();
        twice.nodes.push(lit("n"));
        twice.nodes.push(lit("n"));
        let back = Graph::decode(&twice.encode()).expect("decode");
        assert_eq!(validate::validate(&back).unwrap_err(), "duplicate node `n`");

        let mut stray = Graph::default();
        stray.nodes.push(lit("a"));
        stray.edges.push(Edge {
            from: ("ghost".to_string(), "out".to_string()),
            to: ("a".to_string(), "value".to_string()),
            guard: Guard::Always,
            line: 0,
        });
        let back = Graph::decode(&stray.encode()).expect("decode");
        assert!(
            validate::validate(&back)
                .unwrap_err()
                .contains("edge from unknown node `ghost`"),
            "an edge from nowhere passed the checker"
        );
    }

    /// Three refusals `validate` keeps, walked through the bytes. The first is one
    /// the reader makes unreachable (it refuses an edge into a constructor while
    /// reading), so only a graph that arrives as bytes can reach that branch; the
    /// other two are refusals a file also meets, here because the decoded graph
    /// is the one being checked.
    #[test]
    fn the_rules_a_file_cannot_break_hold_for_a_graph_from_bytes() {
        let lit = |name: &str| Node {
            name: name.to_string(),
            op: "lit".to_string(),
            args: BTreeMap::from([("value".to_string(), Arg::Lit(Value::Int(1)))]),
            out_port: "out".to_string(),
            line: 0,
        };
        let through = |g: Graph| Graph::decode(&g.encode()).expect("decode");

        // An edge into a constructor: a variant is built from its fields.
        let mut into_ctor = Graph::default();
        into_ctor.ctors.insert(
            "Circle".to_string(),
            Ctor {
                sum: "Shape".to_string(),
                fields: vec![("r".to_string(), Ty::Int)],
            },
        );
        into_ctor.nodes.push(lit("n"));
        into_ctor.nodes.push(Node {
            name: "c".to_string(),
            op: "Circle".to_string(),
            args: BTreeMap::from([("r".to_string(), Arg::Lit(Value::Int(1)))]),
            out_port: "out".to_string(),
            line: 0,
        });
        into_ctor.edges.push(Edge {
            from: ("n".to_string(), "out".to_string()),
            to: ("c".to_string(), "r".to_string()),
            guard: Guard::Always,
            line: 0,
        });
        let e = validate::validate(&through(into_ctor)).unwrap_err();
        assert!(
            e.contains("is a constructor; it takes no input edge"),
            "{e}"
        );

        // A body that chains from its own parameter: a parameter is handed in,
        // it is not a stream.
        let mut body = Graph::default();
        body.nodes.push(Node {
            name: "x".to_string(),
            op: "param".to_string(),
            args: BTreeMap::new(),
            out_port: "x".to_string(),
            line: 0,
        });
        body.nodes.push(Node {
            name: "out".to_string(),
            op: "add".to_string(),
            args: BTreeMap::from([("a".to_string(), Arg::Ref("x".to_string()))]),
            out_port: "out".to_string(),
            line: 0,
        });
        body.edges.push(Edge {
            from: ("x".to_string(), "x".to_string()),
            to: ("out".to_string(), "b".to_string()),
            guard: Guard::Always,
            line: 0,
        });
        let mut from_param = Graph::default();
        from_param.sigs.insert(
            "f".to_string(),
            (
                vec![("x".to_string(), Ty::Int)],
                vec![("out".to_string(), Ty::Int)],
            ),
        );
        from_param.defs.insert(
            "f".to_string(),
            Body {
                graph: body,
                params: vec![("x".to_string(), "x".to_string())],
                outs: vec![("out".to_string(), ("out".to_string(), "out".to_string()))],
            },
        );
        let e = validate::validate(&through(from_param)).unwrap_err();
        assert!(e.contains("is a parameter"), "{e}");

        // A value given to one port twice: an argument and an edge both.
        let mut twice = Graph::default();
        twice.nodes.push(lit("src"));
        twice.nodes.push(Node {
            name: "n".to_string(),
            op: "add".to_string(),
            args: BTreeMap::from([("a".to_string(), Arg::Lit(Value::Int(1)))]),
            out_port: "out".to_string(),
            line: 0,
        });
        twice.nodes.push(lit("b"));
        twice.edges.push(Edge {
            from: ("src".to_string(), "out".to_string()),
            to: ("n".to_string(), "a".to_string()),
            guard: Guard::Always,
            line: 0,
        });
        twice.edges.push(Edge {
            from: ("b".to_string(), "out".to_string()),
            to: ("n".to_string(), "b".to_string()),
            guard: Guard::Always,
            line: 0,
        });
        let e = validate::validate(&through(twice)).unwrap_err();
        assert!(e.contains("has both an argument and an edge"), "{e}");
    }
}
