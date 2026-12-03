//! Rendering a graph back to text: the other projection of the same bytes the
//! parser produces, so what a run does can be read without running it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use score_core::value::Ty;

use score_core::ast::{Arg, Attrs, BinOp, Edge, Expr, Fields, Graph, Guard, Node};
use score_core::value::Value;

pub fn graph_text(g: &Graph) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "graph {:016x}", g.fingerprint());
    for (name, v) in &g.consts {
        let _ = writeln!(out, "const {name} = {}", literal(v));
    }

    for (name, (params, outs)) in &g.sigs {
        let params: Vec<String> = params
            .iter()
            .map(|(p, t)| format!("{p}: {}", t.name()))
            .collect();
        let outs: Vec<String> = outs
            .iter()
            .map(|(p, t)| format!("{p}: {}", t.name()))
            .collect();
        let vars = ty_vars(&g.sigs[name]);
        let _ = writeln!(
            out,
            "def {name}{vars}({}) -> ({}){}",
            params.join(", "),
            outs.join(", "),
            attrs(g.decl_attrs.get(name))
        );
    }
    for (sum, ctors) in sums(g) {
        let arms: Vec<String> = ctors
            .iter()
            .map(|(tag, fields)| {
                if fields.is_empty() {
                    tag.clone()
                } else {
                    let f: Vec<String> = fields
                        .iter()
                        .map(|(n, t)| format!("{n}: {}", t.name()))
                        .collect();
                    format!("{tag} {{ {} }}", f.join(", "))
                }
            })
            .collect();
        let _ = writeln!(
            out,
            "enum {sum} = {}{}",
            arms.join(" | "),
            attrs(g.decl_attrs.get(&sum))
        );
    }
    for (name, fields) in &g.structs {
        let f: Vec<String> = fields
            .iter()
            .map(|(n, t)| format!("{n}: {}", t.name()))
            .collect();
        let _ = writeln!(
            out,
            "struct {name} {{ {} }}{}",
            f.join(", "),
            attrs(g.decl_attrs.get(name))
        );
    }

    let _ = writeln!(out, "nodes");
    for n in &g.nodes {
        let _ = writeln!(out, "  {}", node_line(g, n));
    }
    let _ = writeln!(out, "edges");
    for e in &g.edges {
        let _ = writeln!(out, "  {}", edge(e));
    }

    // A def's body is part of the program (it is in the fingerprint), so a
    // listing that leaves it out is not a listing of the graph.
    for (name, body) in &g.defs {
        let _ = writeln!(out, "body of {name}");
        for n in &body.graph.nodes {
            let _ = writeln!(out, "  {}", node_line(g, n));
        }
        for e in &body.graph.edges {
            let _ = writeln!(out, "  {}", edge(e));
        }
    }
    out
}

fn node_line(g: &Graph, n: &Node) -> String {
    format!(
        "{}  {}  .{}{}{}{}",
        n.name,
        n.op,
        n.out_port,
        match g.node_tys.get(&n.name) {
            Some(t) => format!(": {}", t.name()),
            None => String::new(),
        },
        args(n),
        attrs(g.node_attrs.get(&n.name))
    )
}

/// The open types a def declares, in the order they first appear: `def head<T>`.
fn ty_vars(sig: &score_core::ast::Signature) -> String {
    fn walk(t: &Ty, seen: &mut Vec<String>) {
        match t {
            Ty::Var(v) => {
                if !seen.contains(v) {
                    seen.push(v.clone());
                }
            }
            Ty::List(inner) => walk(inner, seen),
            Ty::Union(ms) => ms.iter().for_each(|m| walk(m, seen)),
            _ => {}
        }
    }
    let mut seen: Vec<String> = Vec::new();
    for (_, t) in sig.0.iter().chain(sig.1.iter()) {
        walk(t, &mut seen);
    }
    if seen.is_empty() {
        String::new()
    } else {
        format!("<{}>", seen.join(", "))
    }
}

fn sums(g: &Graph) -> BTreeMap<String, Vec<(String, Fields)>> {
    let mut out: BTreeMap<String, Vec<(String, Fields)>> = BTreeMap::new();
    for (tag, ctor) in &g.ctors {
        out.entry(ctor.sum.clone())
            .or_default()
            .push((tag.clone(), ctor.fields.clone()));
    }
    out
}

fn attrs(a: Option<&Attrs>) -> String {
    match a {
        None => String::new(),
        Some(a) if a.is_empty() => String::new(),
        Some(a) => {
            let mut out = String::new();
            for (name, value) in a {
                match value {
                    Some(v) => {
                        let _ = write!(out, " @{name}({})", quoted(v));
                    }
                    None => {
                        let _ = write!(out, " @{name}");
                    }
                }
            }
            out
        }
    }
}

fn args(n: &Node) -> String {
    if n.args.is_empty() {
        return String::new();
    }
    let items: Vec<String> = n
        .args
        .iter()
        .map(|(k, a)| match a {
            // A value is spelled the way the reader spells it, so a text is
            // not mistaken for a name: `v="a"` against a `@ref`.
            Arg::Lit(v) => format!("{k}={}", literal(v)),
            Arg::Ref(r) => format!("{k}=@{r}"),
            Arg::Sub(sub) => format!("{k}=@{}", sub.def),
        })
        .collect();
    format!("  ({})", items.join(", "))
}

fn edge(e: &Edge) -> String {
    let mut out = format!("{}.{} -> {}.{}", e.from.0, e.from.1, e.to.0, e.to.1);
    match &e.guard {
        Guard::Always => {}
        Guard::When(x) => {
            let _ = write!(out, " when {}", expr(x));
        }
        Guard::Fallback => out.push_str(" [*]"),
    }
    out
}

/// How tightly an operator holds, as the condition grammar reads it: `||` is
/// loosest, then `&&`, then a comparison, then `+`/`-`, then `*`/`/`.
fn prec(op: BinOp) -> u8 {
    use BinOp::*;
    match op {
        Or => 1,
        And => 2,
        Eq | Ne | Lt | Le | Gt | Ge | IsVariant => 3,
        Add | Sub => 4,
        Mul | Div => 5,
    }
}

fn expr(x: &Expr) -> String {
    /// A child needs its own brackets when the grammar would otherwise group it
    /// the other way: a looser operator under a tighter one, or an equal one on
    /// the right, where `-` and `/` are not associative. Writing every nested
    /// tree with brackets would read back too, but a condition is meant to be
    /// read, and `out > 1 && out < 5` is the shape a person writes.
    fn side(e: &Expr, parent: BinOp, right: bool) -> String {
        match e {
            Expr::Bin(op, ..)
                if prec(*op) < prec(parent) || (right && prec(*op) == prec(parent)) =>
            {
                format!("({})", expr(e))
            }
            _ => expr(e),
        }
    }
    match x {
        Expr::Lit(v) => literal(v),
        Expr::Local(n) => n.clone(),
        Expr::Variant(n) => n.clone(),
        // `!` binds tighter than every binary operator in the grammar, so `!a > 1`
        // is `(!a) > 1`. A tree that says `!(a > 1)` has to say so, or the file
        // this tool writes comes back as a different tree — and that one was
        // refused: `!(out > 1)` was written `!out > 1`, which reads as `!out`.
        Expr::Not(inner) => match **inner {
            Expr::Bin(..) => format!("!({})", expr(inner)),
            _ => format!("!{}", expr(inner)),
        },
        Expr::Bin(op, l, r) => format!(
            "{} {} {}",
            side(l, *op, false),
            op.spelled(),
            side(r, *op, true)
        ),
    }
}

/// Emit the graph as source that parses back to the same graph: the read-out
/// a graph store needs (`data as code`, [87](../../docs/ideas/87-binary-graph-is-the-artifact.md)).
///
/// `const` is not here to emit: the parser substitutes it and never keeps it,
/// so a program that had declarations exports without them — same graph,
/// different text.
pub fn source(g: &Graph) -> String {
    let mut out = String::new();

    for (name, v) in &g.consts {
        let _ = writeln!(out, "const {name} = {}", literal(v));
    }
    if !g.consts.is_empty() {
        out.push('\n');
    }

    for (sum, ctors) in sums(g) {
        decl_attrs(&mut out, g.decl_attrs.get(&sum));
        let _ = writeln!(out, "enum {sum} {{");
        for (tag, fields) in ctors {
            if fields.is_empty() {
                let _ = writeln!(out, "  {tag}");
            } else {
                let f: Vec<String> = fields
                    .iter()
                    .map(|(n, t)| format!("{n}: {}", t.name()))
                    .collect();
                let _ = writeln!(out, "  {tag} {{ {} }}", f.join(", "));
            }
        }
        out.push_str("}\n\n");
    }

    for (name, fields) in &g.structs {
        decl_attrs(&mut out, g.decl_attrs.get(name));
        let _ = writeln!(out, "struct {name} {{");
        for (n, t) in fields {
            let _ = writeln!(out, "  {n}: {}", t.name());
        }
        out.push_str("}\n\n");
    }

    for name in source_defs(g) {
        source_def(&mut out, g, name, &g.defs[name]);
        out.push('\n');
    }

    // The entry is a declaration, not a step: it is written where the types
    // are, and the run's value is the only thing that ever fills it.
    for n in g.nodes.iter().filter(|n| n.op == "input") {
        let ty = g
            .node_tys
            .get(&n.name)
            .map(|t| t.name().to_string())
            .unwrap_or_else(|| "Dyn".to_string());
        let _ = writeln!(out, "input {}: {ty}", n.name);
    }
    if g.nodes.iter().any(|n| n.op == "input") {
        out.push('\n');
    }

    for n in &g.nodes {
        if n.op == "input" {
            continue;
        }
        decl_attrs(&mut out, g.node_attrs.get(&n.name));
        let _ = writeln!(out, "{}", source_node(n));
    }
    for e in &g.edges {
        let _ = writeln!(out, "{}", source_edge(e));
    }
    out
}

/// The order defs have to be written in: a body that names another def comes
/// after it. Alphabetical order is not enough — `fact` may call `same`, and a
/// reader that hits `same` first fails. Recursion is fine (a def's signature is
/// registered before its body), so a cycle simply breaks where the walk
/// returns to a name it already started on.
fn source_defs(g: &Graph) -> Vec<&str> {
    let mut names: Vec<&str> = g.defs.keys().map(|s| s.as_str()).collect();
    names.sort_unstable();
    let mut order: Vec<&str> = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for name in names {
        source_def_walk(g, name, &mut order, &mut seen);
    }
    order
}

fn source_def_walk<'a>(
    g: &'a Graph,
    name: &'a str,
    order: &mut Vec<&'a str>,
    seen: &mut BTreeSet<&'a str>,
) {
    if !seen.insert(name) {
        return;
    }
    if let Some(body) = g.defs.get(name) {
        let mut deps: BTreeSet<&str> = BTreeSet::new();
        for n in &body.graph.nodes {
            if g.defs.contains_key(&n.op) {
                deps.insert(n.op.as_str());
            }
            for a in n.args.values() {
                if let Arg::Sub(sub) = a {
                    deps.insert(sub.def.as_str());
                }
            }
        }
        for d in deps {
            if d != name {
                source_def_walk(g, d, order, seen);
            }
        }
    }
    order.push(name);
}

fn source_def(out: &mut String, g: &Graph, name: &str, body: &score_core::ast::Body) {
    let params: Vec<String> = body
        .params
        .iter()
        .enumerate()
        .map(|(i, (node, _))| {
            let ty = g
                .sigs
                .get(name)
                .and_then(|(p, _)| p.get(i))
                .map(|(_, t)| t.name().to_string())
                .unwrap_or_else(|| "Dyn".to_string());
            format!("{node}: {ty}")
        })
        .collect();
    let outs: Vec<String> = body
        .outs
        .iter()
        .enumerate()
        .map(|(i, (out_name, _))| {
            let ty = g
                .sigs
                .get(name)
                .and_then(|(_, o)| o.get(i))
                .map(|(_, t)| t.name().to_string())
                .unwrap_or_else(|| "Dyn".to_string());
            format!("{out_name}: {ty}")
        })
        .collect();
    let vars = g.sigs.get(name).map(ty_vars).unwrap_or_default();
    let _ = writeln!(
        out,
        "def {name}{vars}({}) -> ({}) {{",
        params.join(", "),
        outs.join(", ")
    );
    for n in &body.graph.nodes {
        // Parameter nodes are made by the parser from the header.
        if n.op == "param" {
            continue;
        }
        let _ = writeln!(out, "  {}", source_node(n));
    }
    for e in &body.graph.edges {
        let _ = writeln!(out, "  {}", source_edge(e));
    }
    out.push_str("}\n");
}

fn source_node(n: &Node) -> String {
    if n.args.is_empty() {
        return format!("{} = {}()", n.name, n.op);
    }
    let items: Vec<String> = n
        .args
        .iter()
        .map(|(k, a)| {
            // The default arm of a `match` is written with brackets, like the
            // fallback on an edge — a bare `*:` would not parse back.
            let key = if k == "*" {
                "[*]".to_string()
            } else {
                k.clone()
            };
            match a {
                Arg::Lit(v) => format!("{key}: {}", literal(v)),
                Arg::Ref(r) => format!("{key}: {r}"),
                Arg::Sub(sub) => format!("{key}: {}", sub.def),
            }
        })
        .collect();
    format!("{} = {}({})", n.name, n.op, items.join(", "))
}

fn source_edge(e: &Edge) -> String {
    let head = match &e.guard {
        Guard::Always => format!("{} -> ", e.from.0),
        Guard::When(x) => format!("{} -[{}]-> ", e.from.0, expr(x)),
        Guard::Fallback => format!("{} -[*]-> ", e.from.0),
    };
    format!("{head}{}<{}|>", e.to.0, e.to.1)
}

fn decl_attrs(out: &mut String, a: Option<&Attrs>) {
    if let Some(a) = a {
        for (name, value) in a {
            match value {
                Some(v) => {
                    let _ = writeln!(out, "@{name}({})", quoted(v));
                }
                None => {
                    let _ = writeln!(out, "@{name}");
                }
            }
        }
    }
}

/// Text as the reader writes it. Everything that is rendered goes through this,
/// a value and an attribute alike: `@doc("a "quoted" word")` is not a program
/// that reads back, and a file this tool wrote should read back.
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// A literal that parses back to the same value: text is quoted and escaped,
/// which the display form does not bother with.
fn literal(v: &Value) -> String {
    match v {
        Value::Text(s) => quoted(s),
        // A list or a record is written out the way the reader writes it, and
        // its parts go back through this function: printing the value's own
        // `Display` loses the quotes, and `{sku: a}` does not read back.
        Value::List(items) => format!(
            "[{}]",
            items.iter().map(literal).collect::<Vec<_>>().join(", ")
        ),
        Value::Record(fields) => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(k, v)| format!("{k}: {}", literal(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => format!("{other}"),
    }
}
