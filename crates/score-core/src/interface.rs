//! What a graph asks of the world, and how a caller describes the answers.
//!
//! score keeps no table of tools and checks no existence: the language's part is
//! to say, in the text, that a step is somebody else's. What it *can* say is
//! what the text says — which operations the program names that the language does
//! not implement, and under which port names. That is [`needs`].
//!
//! [`Interface`] is the shape most callers want for the other direction (name,
//! parameter types, return type, description — the same facts a function-calling
//! tool definition holds), and the two renderings below exist so nobody writes a
//! third. Nothing here is consulted by the interpreter: score never compares a
//! `needs` list with an `Interface` list, because it does not have the latter.

use std::collections::BTreeSet;

use crate::ast::{Arg, Graph};
use crate::exec::is_program_op;
use crate::value::{Ty, Value, json_string};

/// One operation a program names that the language does not implement, with the
/// port names the text gives it. There are no types here: the text does not say
/// what a step it does not own carries, so this is the list of *names* a caller
/// has to have an answer for — the shapes come from the caller's own [`Interface`]
/// values, which is also where the nodes get their types (`bind`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needs {
    pub op: String,
    /// Every port name any node of this op was wired with, sorted.
    pub ports: Vec<String>,
    /// The output port the nodes write (a bound step's own port).
    pub out: String,
}

/// Every name a program uses that the language cannot answer: the caller's list
/// of what it must supply. A def body is read too — a step hidden in a function
/// still has to be answered when that function runs.
pub fn needs(g: &Graph) -> Vec<Needs> {
    let mut found: Vec<Needs> = Vec::new();
    collect(g, g, &mut found);
    found.sort_by(|a, b| a.op.cmp(&b.op));
    found.dedup_by(|a, b| a.op == b.op);
    found
}

/// A def's body is a graph of its own, and a container template is a copy of one,
/// so `defs` is the whole of what runs besides the top level. `root` is the graph
/// the program started as: it is what knows which names are defs, so a call inside
/// a body reads as the program's own step rather than a name the caller supplies.
fn collect(root: &Graph, g: &Graph, into: &mut Vec<Needs>) {
    for node in &g.nodes {
        if is_program_op(root, &node.op) {
            continue;
        }
        let ports: BTreeSet<String> = node.args.keys().cloned().collect();
        match into.iter_mut().find(|n| n.op == node.op) {
            Some(seen) => {
                seen.ports.extend(ports);
                seen.ports.sort();
                seen.ports.dedup();
            }
            None => into.push(Needs {
                op: node.op.clone(),
                ports: ports.into_iter().collect(),
                out: node.out_port.clone(),
            }),
        }
    }
    for body in g.defs.values() {
        collect(root, &body.graph, into);
    }
}

impl Needs {
    /// One need as JSON: the name, the ports the text wires it with, and the port
    /// it answers on. No types — those are what the caller's own interfaces add.
    pub fn to_json(&self) -> String {
        let ports: Vec<String> = self.ports.iter().map(|p| json_string(p)).collect();
        format!(
            "{{\"op\":{},\"ports\":[{}],\"out\":{}}}",
            json_string(&self.op),
            ports.join(","),
            json_string(&self.out)
        )
    }
}

/// The list as one document — what a caller reads to decide what it has to bring.
pub fn needs_json(needs: &[Needs]) -> String {
    let items: Vec<String> = needs.iter().map(|n| n.to_json()).collect();
    format!("[{}]", items.join(","))
}

/// One parameter of an interface: a name, what it holds, whether it may be
/// left out, and a sentence for whoever reads the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Ty,
    pub optional: bool,
    /// What the caller may assume when it leaves the parameter out. Printing it
    /// is the difference between "you may omit this" and "omit it and get
    /// `celsius`": a model choosing arguments cannot guess the second.
    pub default: Option<Value>,
    pub doc: String,
}

impl Param {
    pub fn new(name: &str, ty: Ty) -> Self {
        Param {
            name: name.to_string(),
            ty,
            optional: false,
            default: None,
            doc: String::new(),
        }
    }

    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// A parameter that may be left out, together with what it is when it is.
    /// The two always travel together: a default on a required parameter would
    /// say two contradictory things about the same argument.
    pub fn default(mut self, v: Value) -> Self {
        self.optional = true;
        self.default = Some(v);
        self
    }

    pub fn doc(mut self, text: &str) -> Self {
        self.doc = text.to_string();
        self
    }
}

/// What a host answers under one name: the facts a function-calling tool
/// definition holds, in the same order. A caller builds these from its own
/// table and can then render them for a model, a schema consumer, or a person.
#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    /// The name the graph writes — the node's op, nothing else.
    pub name: String,
    pub params: Vec<Param>,
    pub returns: Ty,
    /// The output port the method writes, when it has a name of its own: `std`
    /// answers on `out`. `None` is "the node's own port, whatever it is".
    pub out_port: Option<String>,
    pub description: String,
}

impl Interface {
    pub fn new(name: &str, params: Vec<Param>, returns: Ty) -> Self {
        Interface {
            name: name.to_string(),
            params,
            returns,
            out_port: None,
            description: String::new(),
        }
    }

    /// The port this method answers on.
    pub fn out(mut self, port: &str) -> Self {
        self.out_port = Some(port.to_string());
        self
    }

    pub fn describe(mut self, text: &str) -> Self {
        self.description = text.to_string();
        self
    }

    /// One tool definition: `{"name", "description", "parameters": {JSON Schema}}`.
    /// The return type rides along as `returns`, which function-calling does not
    /// define — a field a consumer may ignore, rather than a fact dropped.
    pub fn to_json_schema(&self) -> String {
        let mut out = String::from("{\"name\":");
        out.push_str(&json_string(&self.name));
        out.push_str(",\"description\":");
        out.push_str(&json_string(&self.description));
        out.push_str(",\"parameters\":");
        out.push_str(&self.params_schema());
        out.push_str(",\"returns\":");
        out.push_str(&ty_schema(&self.returns));
        out.push('}');
        out
    }

    /// The OpenAI-shaped tool list: `[{"type":"function","function":{…}}]`.
    pub fn to_tool_calls(list: &[Interface]) -> String {
        let mut out = String::from("[");
        for (i, it) in list.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"type\":\"function\",\"function\":");
            out.push_str(&it.to_json_schema());
            out.push('}');
        }
        out.push(']');
        out
    }

    /// The parameters as one JSON Schema object.
    pub fn params_schema(&self) -> String {
        let mut props = String::from("{");
        let mut required: Vec<&str> = Vec::new();
        for (i, p) in self.params.iter().enumerate() {
            if i > 0 {
                props.push(',');
            }
            props.push_str(&json_string(&p.name));
            props.push(':');
            // The structure first, then what a reader needs to fill it in.
            let mut schema = ty_schema(&p.ty);
            if !p.doc.is_empty() {
                schema = with_field(&schema, "description", &json_string(&p.doc));
            }
            if let Some(v) = &p.default {
                schema = with_field(&schema, "default", &v.to_json());
            }
            props.push_str(&schema);
            if !p.optional {
                required.push(&p.name);
            }
        }
        props.push('}');
        let mut out = String::from("{\"type\":\"object\",\"properties\":");
        out.push_str(&props);
        out.push_str(",\"required\":[");
        for (i, r) in required.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&json_string(r));
        }
        out.push_str("]}");
        out
    }
}

/// One more field inside a schema object that is already written: the schema is
/// built as text, so a field goes in before the closing brace.
fn with_field(schema: &str, key: &str, value: &str) -> String {
    let head = schema.strip_suffix('}').unwrap_or(schema);
    // `Dyn` is written `{}`, and `{,"description":…}` is not JSON.
    let comma = if head.ends_with('{') { "" } else { "," };
    format!("{head}{comma}\"{key}\":{value}}}")
}

/// A score type as JSON Schema. `Dyn` is `{}` — the honest encoding of "the text
/// says nothing about this", which is what a step the language does not own is.
pub fn ty_schema(ty: &Ty) -> String {
    match ty {
        Ty::Int => "{\"type\":\"integer\"}".to_string(),
        Ty::Text => "{\"type\":\"string\"}".to_string(),
        Ty::Bool => "{\"type\":\"boolean\"}".to_string(),
        Ty::Unit => "{\"type\":\"null\"}".to_string(),
        Ty::List(inner) => format!("{{\"type\":\"array\",\"items\":{}}}", ty_schema(inner)),
        Ty::Record => "{\"type\":\"object\"}".to_string(),
        // Nothing is claimed: `Dyn` is a value whose shape arrives at run
        // time (and, in a signature, a port that accepts anything).
        // An open type is a name, not a constraint: a tool call that says
        // `T` says nothing about the value until a call site binds it.
        Ty::Dyn | Ty::Var(_) => "{}".to_string(),
        Ty::Named(name) => format!("{{\"title\":{}}}", json_string(name)),
        Ty::Union(members) => {
            let mut out = String::from("{\"anyOf\":[");
            for (i, m) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&ty_schema(m));
            }
            out.push_str("]}");
            out
        }
    }
}

/// Tell the graph what the host's methods carry. A program can only be checked
/// as far as its bindings are described: with this, `hits = recall(query: "…")`
/// is a `List<Text>` and every port below it is checked; without it, the value
/// is `Dyn` and the run is the only thing that can say.
///
/// A declared name may be a glob (`http.*`), the same way a layer's name may be,
/// so the pattern is expanded to the nodes the graph actually writes. Bodies and
/// container templates are graphs of their own and are told the same thing: each
/// answers from its own tables.
pub fn bind(g: &mut crate::ast::Graph, interfaces: &[Interface]) {
    for i in interfaces {
        let names: Vec<String> = if i.name.contains(['*', '?']) {
            let mut hit: BTreeSet<String> = BTreeSet::new();
            for n in &g.nodes {
                if crate::methods::glob(&i.name, &n.op) {
                    hit.insert(n.op.clone());
                }
            }
            hit.into_iter().collect()
        } else {
            vec![i.name.clone()]
        };
        for name in names {
            if name == "input" {
                // An entry's type is its declaration, not something a table can
                // restate: the node is not derived, so clearing it would drop the
                // only check the entry has.
                continue;
            }
            g.method_tys.insert(name.clone(), i.returns.clone());
            // A type worked out before the binding is a guess about a method that
            // has since been described; it has to go, or the stale answer wins.
            let stale: Vec<String> = g
                .nodes
                .iter()
                .filter(|n| n.op == name)
                .map(|n| n.name.clone())
                .collect();
            for node in stale {
                g.node_tys.remove(&node);
            }
        }
    }
    for n in g.nodes.iter_mut() {
        for arg in n.args.values_mut() {
            if let Arg::Sub(sub) = arg {
                bind(std::sync::Arc::make_mut(&mut sub.graph), interfaces);
            }
        }
    }
    let names: Vec<String> = g.defs.keys().cloned().collect();
    for name in names {
        if let Some(body) = g.defs.get_mut(&name) {
            bind(std::sync::Arc::make_mut(&mut body.graph), interfaces);
        }
    }
    // The nodes the table just described have to be re-read; everything below
    // them follows from that.
    crate::types::record_derived(g);
}
