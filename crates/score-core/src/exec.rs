//! Execution: a worklist over the graph. A node fires when every input has a value.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use crate::ast::{Arg, BinOp, Body, Expr, Graph, Guard, Node, SubGraph};
use crate::journal::{Answer as Journaled, Park, Record, Scope, Yield};
use crate::methods::{Answer, Methods};
use crate::ops;
use crate::value::{Ty, Value, type_of};

/// A step that fired and is waiting for its answer: everything needed to deliver
/// the value when it arrives, frozen at the park (ADR-0016).
#[derive(Debug, Clone)]
struct Held {
    frame: usize,
    node: String,
    key: String,
    marks: Vec<u64>,
    drain: Option<((String, String), usize)>,
}

/// What a run is waiting for, as the host sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub token: u64,
    pub frame: usize,
    pub node: String,
    /// The host's own name for the wait, as the method gave it.
    pub key: String,
}

#[derive(Debug)]
pub struct Run {
    pub values: BTreeMap<(String, String), Value>,
    pub order: Vec<String>,
    /// Nodes that never became ready: an arm a branch did not select, or a dead path.
    pub skipped: Vec<String>,
    /// Nodes still holding an arrival they could not use when the run settled —
    /// a `collect` short of its `n`, a `zip` with one side, a step with some
    /// ports fed and one empty. Not an error (a run ends when nothing fires),
    /// but the reason a program that printed nothing printed nothing.
    pub waiting: Vec<(String, String)>,
    /// One entry per firing, in the order the nodes fired.
    pub entries: Vec<Entry>,
    /// Steps that fired and are still waiting for an answer. Empty for a run
    /// that finished; a run with any of these stopped rather than settled.
    pub suspended: Vec<Waiting>,
    /// Values the run handed to the outside: one per `yield` firing, in order.
    pub yields: Vec<crate::journal::Yield>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Order of writing, as the host saw it. Two hosts may disagree on it.
    pub seq: usize,
    /// Which frame fired, and where the node sits in that frame's graph: the key
    /// a resume replays by, because it does not depend on who finished first.
    pub frame: usize,
    pub node: String,
    pub op: String,
    pub port: String,
    pub value: Value,
}

pub fn run(g: &Graph, trace: bool) -> Result<Run, String> {
    run_with(g, trace, &BTreeMap::new())
}

/// The run a caller asked for, with the program's entry bound. A program that
/// declares an `input` and does not get one is refused: the declared type is a
/// promise about what a run means, and running without it would be running a
/// different program.
pub fn run_with(g: &Graph, trace: bool, inputs: &BTreeMap<String, Value>) -> Result<Run, String> {
    let seed = input_seed(g, inputs)?;
    run_from(g, trace, &seed, 0)
}

/// The seed an entry produces: one slot per declared input, checked against the
/// declared type. A missing value or a wrong type is refused here, before the
/// run, because a program's entry is a promise about what the run means.
pub fn input_seed(
    g: &Graph,
    inputs: &BTreeMap<String, Value>,
) -> Result<BTreeMap<(String, String), Value>, String> {
    // What the program declares, in order: an unknown name is usually a typo
    // in the name the caller typed, and saying which names exist is the fix.
    let declared: Vec<&str> = g
        .nodes
        .iter()
        .filter(|n| n.op == "input")
        .map(|n| n.name.as_str())
        .collect();
    for name in inputs.keys() {
        if !declared.contains(&name.as_str()) {
            if declared.is_empty() {
                return Err(format!(
                    "`{name}` is not this program's input; it declares none"
                ));
            }
            let takes = declared
                .iter()
                .map(|d| format!("`{d}`"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "this program has no input `{name}`; it takes {takes}"
            ));
        }
    }
    let mut seed: BTreeMap<(String, String), Value> = BTreeMap::new();
    for n in &g.nodes {
        if n.op != "input" {
            continue;
        }
        let v = inputs.get(&n.name).ok_or_else(|| {
            placed(
                &n.name,
                n.line,
                "is this program's input; this run gives it no value",
            )
        })?;
        if let Some(t) = g.node_tys.get(&n.name) {
            // The value comes from the command line, but the promise about its
            // shape is written in the file: a refusal names the path *and* the
            // line the `input` was declared on, the same way a run's failures do.
            admits(g, t, v, &n.name).map_err(|e| placed(&n.name, n.line, &e))?;
        }
        seed.insert((n.name.clone(), n.out_port.clone()), v.clone());
    }
    Ok(seed)
}

/// What a resumed run was given: the journal's entry, with anything supplied
/// now folded in. They have to agree — a resume continues that run, so a
/// different entry would be a different run with the same history.
pub fn merge_inputs(
    journal: &BTreeMap<String, Value>,
    given: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, String> {
    let mut out = journal.clone();
    for (k, v) in given {
        if let Some(old) = out.get(k)
            && old != v
        {
            return Err(format!(
                "the journal ran with `{k}` = {old}, and this resume gives {v}"
            ));
        }
        out.insert(k.clone(), v.clone());
    }
    Ok(out)
}

/// Whether a value from outside can stand in for a declared type. The entry is
/// where the static half meets dynamic data, so this is the one place a check
/// is made against a shape rather than a tag: a `struct` name is admitted when
/// the object has exactly its fields, each admitted in turn, and a sum is not
/// admitted at all — its tag does not survive the crossing.
fn admits(g: &Graph, ty: &Ty, v: &Value, path: &str) -> Result<(), String> {
    // No depth cap: the walk is bounded by the declared type, which is finite,
    // and a value deeper than its type is either dynamic (`Record`, `Dyn`) or
    // already wrong. A cap here would stop checking quietly, which is the one
    // thing this function exists to prevent.
    match ty {
        Ty::Named(name) if g.structs.contains_key(name.as_str()) => {
            let fields = &g.structs[name.as_str()];
            let Value::Record(given) = v else {
                return Err(format!(
                    "`{path}` is {name} here, and this run gives it {}",
                    type_of(v).name()
                ));
            };
            for (f, ft) in fields {
                let Some(fv) = given.get(f) else {
                    return Err(format!(
                        "`{path}.{f}` is missing: `{name}` declares it as {}",
                        ft.name()
                    ));
                };
                admits(g, ft, fv, &format!("{path}.{f}"))?;
            }
            for f in given.keys() {
                if !fields.iter().any(|(d, _)| d == f) {
                    return Err(format!("`{path}.{f}` is not a field of `{name}`"));
                }
            }
            Ok(())
        }
        // A list is walked element by element: `List<Int>` was admitted for
        // `List<Any>` before, which let `["a"]` in and had it fail mid-run
        // where the program promised it could not.
        Ty::List(item) => {
            let Value::List(items) = v else {
                return Err(format!(
                    "`{path}` is {} here, and this run gives it {}",
                    ty.name(),
                    type_of(v).name()
                ));
            };
            for (i, it) in items.iter().enumerate() {
                admits(g, item, it, &format!("{path}[{i}]"))?;
            }
            Ok(())
        }
        // A variant crosses the way the journal writes it — `{"variant":…,
        // "fields":{…}}` — so the tag does survive, which is what the refusal
        // here used to claim it could not. The tag has to belong to this sum and
        // the fields have to be the ones that variant declares.
        Ty::Named(name) if g.ctors.values().any(|c| c.sum == *name) => {
            let Value::Variant { tag, fields } = v else {
                return Err(format!(
                    "`{path}` is the sum `{name}` here, and this run gives it {}",
                    type_of(v).name()
                ));
            };
            let ctor = match g.ctors.get(tag) {
                Some(c) if c.sum == *name => c,
                Some(other) => {
                    return Err(format!(
                        "`{path}` is the sum `{name}`, and this run gives the variant `{tag}`, which belongs to `{}`",
                        other.sum
                    ));
                }
                None => {
                    return Err(format!(
                        "`{path}` is the sum `{name}`, and no variant is called `{tag}`"
                    ));
                }
            };
            for (f, ft) in &ctor.fields {
                let Some(fv) = fields.get(f) else {
                    return Err(format!(
                        "`{path}.{f}` is missing: `{name}.{tag}` declares it as {}",
                        ft.name()
                    ));
                };
                admits(g, ft, fv, &format!("{path}.{f}"))?;
            }
            for f in fields.keys() {
                if !ctor.fields.iter().any(|(d, _)| d == f) {
                    return Err(format!("`{path}.{f}` is not a field of `{name}.{tag}`"));
                }
            }
            Ok(())
        }
        Ty::Named(name) => Err(format!(
            "`{path}` is `{name}`, which this program does not declare"
        )),
        other if crate::value::accepts(other, &type_of(v)) => Ok(()),
        other => Err(format!(
            "`{path}` is {} here, and this run gives it {}",
            other.name(),
            type_of(v).name()
        )),
    }
}

/// A call this frame fired and has not heard back about: the frame running it,
/// and the output slots it owes.
type Owed = (String, Vec<u64>, Vec<(String, (String, String))>);

/// One frame per running graph: the top-level program, or a def body being run
/// for a call. State that used to live per run lives per frame now, because the
/// How many arrivals one input slot may hold behind the value its node has not
/// used yet, when a caller asks for a ceiling: past this the producer is
/// outrunning its consumer. Not a limit the engine imposes — `Limits::backlog`
/// is `None` unless the caller sets it.
pub const BACKLOG_LIMIT: usize = 1024;

/// same body can be running several times at once (recursion).
struct Frame {
    /// Stable for the life of the frame, unlike its position in the stack: the
    /// journal names firings by it, so it must not shift when frames come and go.
    id: usize,
    g: Arc<Graph>,
    values: BTreeMap<(String, String), Value>,
    stamps: BTreeMap<(String, String), u64>,
    /// Arrivals that reached a slot whose value the node has not used yet.
    /// A port takes any number of in-edges: each arrival is its own turn.
    backlog: BTreeMap<(String, String), VecDeque<Value>>,
    /// The stamp each input slot had when its node last fired. A slot whose
    /// value is older than this has been consumed and may be overwritten.
    consumed: BTreeMap<(String, String), u64>,
    fired: BTreeMap<String, Vec<u64>>,
    seeded: BTreeSet<String>,
    /// Arrivals whose port is a decision the run cannot make yet: an arm's
    /// condition reads a node that has not produced a value. The value waits
    /// here — on the edge, where the condition lives — until every arm out of
    /// that port can be decided. Nothing else in the frame moves for it.
    parked: Vec<((String, String), Value)>,
    /// Where the current pass has got to. A pass fires nodes in order, so a
    /// node fired early does not jump ahead of the ones after it in the same
    /// round — that is what keeps a ring's downstream nodes seeing each turn.
    cursor: usize,
    fired_in_pass: bool,
    /// Calls this frame has fired that have not come back: the call node, the
    /// frame running it, and the output slots it owes. A frame may owe several —
    /// nothing here says a call has to block the caller. A node is neither done
    /// nor re-fireable while this frame owes it: the marks it fired with are the
    /// key a returning value is matched against.
    awaiting: BTreeMap<usize, Owed>,
    /// Who made this frame, and with which call node: the path a yielded value
    /// names, and the only thing that says where a frame sits in the run.
    parent: Option<(usize, String)>,
    /// How many calls deep this frame is: the root is 0. A frame's place in the
    /// call chain, not how many frames happen to be alive — those part company
    /// as soon as a caller runs ahead of its callee.
    depth: usize,
    order: Vec<String>,
    /// Who answers the steps. Carried on the frame rather than passed down every
    /// call, because a def's body runs in a frame of its own and must still see
    /// the same table its caller saw.
    methods: Arc<Methods>,
}

impl Frame {
    /// Hand a value to its port's arms, or park it when a condition reads a
    /// node that has not produced a value yet.
    fn deliver_on(
        &mut self,
        src: &(String, String),
        v: &Value,
        limits: &Limits,
    ) -> Result<(), String> {
        match choose_arms(&self.g, src, &self.values)? {
            Some(chosen) => deliver_chosen(
                &self.g,
                &chosen,
                v,
                &mut self.values,
                &mut self.stamps,
                &mut self.backlog,
                &self.consumed,
                limits,
            ),
            None => {
                self.parked.push((src.clone(), v.clone()));
                Ok(())
            }
        }
    }

    fn new(
        id: usize,
        depth: usize,
        g: Arc<Graph>,
        seed: &BTreeMap<(String, String), Value>,
        methods: Arc<Methods>,
    ) -> Self {
        let values: BTreeMap<(String, String), Value> = seed.clone();
        let mut stamps: BTreeMap<(String, String), u64> = BTreeMap::new();
        let mut seeded: BTreeSet<String> = BTreeSet::new();
        for (node, port) in seed.keys() {
            stamps.insert((node.clone(), port.clone()), 1);
            seeded.insert(node.clone());
        }
        let mut f = Frame {
            id,
            parent: None,
            g,
            values,
            stamps,
            backlog: BTreeMap::new(),
            consumed: BTreeMap::new(),
            fired: BTreeMap::new(),
            seeded,
            parked: Vec::new(),
            cursor: 0,
            fired_in_pass: false,
            awaiting: BTreeMap::new(),
            depth,
            order: Vec::new(),
            methods,
        };
        // A seeded node is not a node to run: it is state. It runs again only
        // if something lands on it, which the marks will then show.
        let shared = Arc::clone(&f.g);
        settle_seeded(&shared, &mut f);
        f
    }
}

enum Action {
    Fire {
        name: String,
        op: String,
        slot: (String, String),
        inputs: BTreeMap<String, Value>,
        subs: BTreeMap<String, SubGraph>,
        /// For `collect`: the values this firing takes, already gathered. The
        /// batch is read off the frame's queue and nothing else, so it is part
        /// of the step, not something only the frame can answer.
        batch: Option<Vec<Value>>,
        marks: Vec<u64>,
        ports: Vec<String>,
        /// For `collect`: the input slot and how many queued values the batch
        /// took, so the ones it used leave the backlog.
        drain: Option<((String, String), usize)>,
    },
    Call {
        name: String,
        op: String,
        marks: Vec<u64>,
        inputs: BTreeMap<String, Value>,
        body: Body,
    },
}

/// The input ports of a node: an operator's declared ones, a def's parameters,
/// or — for a constructor or a variadic operator — whatever its
/// arguments and edges name.
fn ins_of(g: &Graph, op: &str, methods: &Methods) -> Option<Vec<String>> {
    // A variadic operator takes its arguments as fields, so its ports are
    // whatever the node names.
    if ops::is_variadic(op) {
        return None;
    }
    if let Some(sig) = ops::signature(op) {
        return Some(sig.ins.iter().map(|(p, _)| (*p).to_string()).collect());
    }
    if let Some((ins, _)) = g.sigs.get(op) {
        return Some(ins.iter().map(|(p, _)| p.clone()).collect());
    }
    // A method that declares its parameters: those are the ports, whether or not
    // the node wrote them as arguments (an edge may feed a declared port). A
    // declaration with no parameters says nothing — ports come from the node.
    methods
        .interface(op)
        .map(|i| {
            i.params
                .iter()
                .map(|p| p.name.clone())
                .collect::<Vec<String>>()
        })
        .filter(|ports| !ports.is_empty())
}

/// Whether the language itself answers `op`: an operator, a constructor, a
/// struct, or a def. Anything else is this run's bindings' business.
pub(crate) fn is_program_op(root: &Graph, op: &str) -> bool {
    ops::signature(op).is_some()
        || root.ctors.contains_key(op)
        || root.structs.contains_key(op)
        || root.sigs.contains_key(op)
}

/// A node that names another node's value reads it when it fires — and a
/// firing is a look at what is *there*, not a queue. So a producer may not
/// replace a slot while a ready reader still owes a look at the value on it:
/// that is how a run loses a turn, and how a journal stops describing the run
/// (the read would have to be inferred from a slot that has already moved on).
///
/// The deferral is only offered to a reader that can fire now. A reader still
/// short of another input misses the value, which is what "a name is the last
/// value its node produced" means.
fn defers_to_a_reader(f: &Frame, node: &Node) -> bool {
    if node.op == "param" {
        return false;
    }
    for other in &f.g.nodes {
        if other.name == node.name || other.op == "param" {
            continue;
        }
        if f.awaiting.values().any(|v| v.0 == other.name) {
            continue;
        }
        let names_it = other.args.values().any(|arg| match arg {
            Arg::Ref(src) => src == &node.name,
            _ => false,
        });
        if !names_it {
            continue;
        }
        let ports = ports_of(&f.g, other, &f.methods);
        let reads = marks_of(&f.g, f, other, &ports);
        if f.fired.get(&other.name) == Some(&reads) {
            // Its look at this value is already taken.
            continue;
        }
        if can_fire(f, other, &ports) {
            return true;
        }
    }
    false
}

/// Whether a node has everything it reads, with no plan to run it: the
/// question `defers_to_a_reader` asks about someone else.
fn can_fire(f: &Frame, node: &Node, ports: &[String]) -> bool {
    for port in ports {
        match node.args.get(port) {
            Some(Arg::Lit(_)) | Some(Arg::Sub(_)) => {}
            Some(Arg::Ref(src)) => {
                let Some(n) = f.g.node(src) else { return false };
                if !f.values.contains_key(&(src.clone(), n.out_port.clone())) {
                    return false;
                }
            }
            None => {
                let slot = (node.name.clone(), port.clone());
                if !f.values.contains_key(&slot) && ops::optional(&node.op).contains(&port.as_str())
                {
                    continue;
                }
                if !f.values.contains_key(&slot) {
                    return false;
                }
            }
        }
    }
    true
}

fn next_action(f: &Frame, root: &Graph, from: usize) -> Result<Option<(usize, Action)>, String> {
    for (i, node) in f.g.nodes.iter().enumerate().skip(from) {
        if f.awaiting.values().any(|v| v.0 == node.name) {
            continue;
        }
        // What an operator is, is a question about the program, not about the
        // body it was written in: a frame's graph is a def body or a clone, and
        // carries the declarations that were above it when it was read. A body
        // that calls a def written below it — mutual recursion — is a call to a
        // def the run knows perfectly well.
        let mut ports: Vec<String> = ins_of(root, &node.op, &f.methods)
            .unwrap_or_else(|| node.args.keys().cloned().collect());
        // A container's arguments past its own ports are parameters of its
        // def: they are awaited like any other input.
        for k in node.args.keys() {
            if !ports.contains(k) {
                ports.push(k.clone());
            }
        }
        // An operation the language does not own (a host method) declares nothing,
        // so an EDGE into it names its port: `a -> b<n|>` makes `n` an input `b`
        // waits for. For an operator this adds nothing — `validate` refuses an edge
        // into a port the node does not have.
        for edge in &f.g.edges {
            if edge.to.0 == node.name && !ports.contains(&edge.to.1) {
                ports.push(edge.to.1.clone());
            }
        }
        let mut inputs: BTreeMap<String, Value> = BTreeMap::new();
        let mut subs: BTreeMap<String, SubGraph> = BTreeMap::new();
        let mut marks: Vec<u64> = Vec::new();
        let mut wired: Vec<String> = Vec::new();
        let mut ready = true;
        for port in &ports {
            match node.args.get(port) {
                Some(Arg::Sub(sub)) => {
                    subs.insert(port.clone(), (**sub).clone());
                    marks.push(0);
                }
                Some(Arg::Lit(v)) => {
                    inputs.insert(port.clone(), v.clone());
                    marks.push(0);
                }
                Some(Arg::Ref(r)) => {
                    let rn = f.g.node(r).ok_or_else(|| format!("unknown node `{r}`"))?;
                    let key = (r.clone(), rn.out_port.clone());
                    match f.values.get(&key) {
                        Some(v) => {
                            marks.push(f.stamps.get(&key).copied().unwrap_or(0));
                            inputs.insert(port.clone(), v.clone());
                        }
                        None => {
                            ready = false;
                            break;
                        }
                    }
                }
                None => {
                    let key = (node.name.clone(), port.clone());
                    // An optional port with nothing on it is not waited for:
                    // the operator supplies its default.
                    if !f.values.contains_key(&key)
                        && ops::optional(&node.op).contains(&port.as_str())
                    {
                        continue;
                    }
                    wired.push(port.clone());
                    match f.values.get(&key) {
                        Some(v) => {
                            marks.push(f.stamps.get(&key).copied().unwrap_or(0));
                            inputs.insert(port.clone(), v.clone());
                        }
                        None => {
                            ready = false;
                            break;
                        }
                    }
                }
            }
        }
        // `zip` is the one node whose readiness the kernel overrides: it fires
        // only when every input that arrived is still unused, so two producers
        // pair up instead of one of them being reused with a stale value.
        if ready && node.op == "zip" {
            for port in &wired {
                let slot = (node.name.clone(), port.clone());
                let used = f.consumed.get(&slot).copied().unwrap_or(0)
                    == f.stamps.get(&slot).copied().unwrap_or(0);
                if used {
                    ready = false;
                    break;
                }
            }
        }
        if !ready || f.fired.get(&node.name) == Some(&marks) {
            continue;
        }
        // A producer whose value a ready reader has not looked at yet goes
        // after that reader, not before it: see `defers_to_a_reader`.
        if defers_to_a_reader(f, node) {
            continue;
        }
        if let Some(body) = root.defs.get(&node.op) {
            return Ok(Some((
                i,
                Action::Call {
                    name: node.name.clone(),
                    op: node.op.clone(),
                    marks,
                    inputs,
                    body: body.clone(),
                },
            )));
        }
        // `collect` gathers n arrivals before it fires once: whether it is ready
        // is a question about the queue, but the batch itself is assembled at
        // commit, like every other value.
        let mut drain: Option<((String, String), usize)> = None;
        let mut batch: Option<Vec<Value>> = None;
        if node.op == "collect" {
            let n = match inputs.get("n") {
                Some(Value::Int(n)) if *n > 0 => *n as usize,
                _ => {
                    return Err(if node.line == 0 {
                        format!("`{}`: `collect` needs a positive `n`", node.name)
                    } else {
                        format!(
                            "`{}` (line {}): `collect` needs a positive `n`",
                            node.name, node.line
                        )
                    });
                }
            };
            let islot = (node.name.clone(), "x".to_string());
            let unused = f.consumed.get(&islot).copied().unwrap_or(0)
                != f.stamps.get(&islot).copied().unwrap_or(0);
            let mut queued = usize::from(unused);
            if let Some(q) = f.backlog.get(&islot) {
                queued += q.len();
            }
            if queued < n {
                continue;
            }
            let mut taken: Vec<Value> = Vec::new();
            if unused && let Some(v) = f.values.get(&islot) {
                taken.push(v.clone());
            }
            if let Some(q) = f.backlog.get(&islot) {
                taken.extend(q.iter().cloned());
            }
            taken.truncate(n);
            batch = Some(taken);
            drain = Some((islot, n - usize::from(unused)));
        }
        return Ok(Some((
            i,
            Action::Fire {
                name: node.name.clone(),
                op: node.op.clone(),
                slot: (node.name.clone(), node.out_port.clone()),
                inputs,
                subs,
                batch,
                marks,
                ports,
                drain,
            },
        )));
    }
    Ok(None)
}

fn eval_node(
    g: &Graph,
    methods: &Methods,
    node: &Node,
    inputs: &BTreeMap<String, Value>,
    subs: &BTreeMap<String, SubGraph>,
) -> Result<Produced, String> {
    if !subs.is_empty() {
        let borrowed: BTreeMap<&str, &SubGraph> =
            subs.iter().map(|(k, v)| (k.as_str(), v)).collect();
        let borrowed_inputs: BTreeMap<&str, Value> = inputs
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        let (v, batch) = run_container(&node.op, &borrowed, &borrowed_inputs, methods)?;
        return Ok(Produced {
            answer: Answer::Value(v),
            batch,
        });
    }
    if g.ctors.contains_key(&node.op) {
        return Ok(Produced {
            answer: Answer::Value(Value::Variant {
                tag: node.op.clone(),
                fields: inputs.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            }),
            batch: None,
        });
    }
    if g.structs.contains_key(&node.op) {
        return Ok(Produced {
            answer: Answer::Value(Value::Record(
                inputs.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            )),
            batch: None,
        });
    }
    let borrowed: BTreeMap<&str, Value> = inputs
        .iter()
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    // Not a constructor, not a struct, not a body: the table stack answers. The
    // language's own operators are one of its layers, so there is nothing to
    // distinguish here — `len` and `recall` are the same kind of question.
    // The caller places the error (the drive loop adds the node and its line), so
    // the table's own words arrive unedited — including a container's
    // "`map` on `xs[1]`", which already says where it was.
    methods.invoke(&node.op, &borrowed).map(|answer| Produced {
        answer,
        batch: None,
    })
}

/// Start a run from values already in hand: each one goes onto its slot and
/// along its edges, so downstream nodes see the inputs they would have seen.
pub fn run_from(
    g: &Graph,
    trace: bool,
    seed: &BTreeMap<(String, String), Value>,
    seq_base: usize,
) -> Result<Run, String> {
    run_from_methods(g, trace, seed, seq_base, &Methods::std())
}

/// A run with ceilings the caller asked for (ADR-0012 §5): the engine has none
/// of its own, so a graph that would otherwise hang is stopped by the caller's
/// numbers, and the error names them.
pub fn run_limited(g: &Graph, trace: bool, limits: Limits) -> Result<Run, String> {
    let mut inst = Instance::new(
        Arc::new(g.clone()),
        &BTreeMap::new(),
        Arc::new(Methods::std()),
        0,
    )?;
    inst.limits(limits);
    inst.run(trace, None)
}

/// A run with the table stack it was given: every step — an operator or
/// something the caller brought — is answered by the first layer that claims the
/// name. Whether every name is answered is not score's question; the caller owns
/// the stack, so the caller answers for it.
pub fn run_with_methods(
    g: &mut Graph,
    trace: bool,
    inputs: &BTreeMap<String, Value>,
    methods: &Methods,
) -> Result<Run, String> {
    // What the table declares is part of what the graph is: a program run against
    // `methods` has the types those layers name, so a caller that reads the graph
    // afterwards sees the same thing the check saw.
    crate::interface::bind(g, &methods.interfaces());
    let seed = input_seed(g, inputs)?;
    run_from_methods(g, trace, &seed, 0, methods)
}

pub fn run_from_methods(
    g: &Graph,
    trace: bool,
    seed: &BTreeMap<(String, String), Value>,
    seq_base: usize,
    methods: &Methods,
) -> Result<Run, String> {
    // Types do not change what a run does, so this entry — seed in hand, no
    // table to describe the graph with — drives it as it stands. Frames own the
    // graph they run on, so this path pays one deep copy per run; a container
    // hands its template over by `Arc` and pays nothing.
    run_live(
        Arc::new(g.clone()),
        trace,
        seed,
        seq_base,
        methods,
        &mut |_| {},
        true,
    )
}

/// The same run, reporting each firing the moment it happens: a caller writing a
/// journal can put the entry on disk before the next step, so a run that is
/// killed halfway leaves what it did rather than nothing.
pub fn run_from_methods_live(
    g: &mut Graph,
    trace: bool,
    seed: &BTreeMap<(String, String), Value>,
    seq_base: usize,
    methods: &Methods,
    on_entry: &mut dyn FnMut(&Record),
) -> Result<Run, String> {
    crate::interface::bind(g, &methods.interfaces());
    run_live(
        Arc::new(g.clone()),
        trace,
        seed,
        seq_base,
        methods,
        on_entry,
        true,
    )
}

fn run_live(
    g: Arc<Graph>,
    trace: bool,
    seed: &BTreeMap<(String, String), Value>,
    seq_base: usize,
    methods: &Methods,
    on_entry: &mut dyn FnMut(&Record),
    // Whether a step may wait here. A container's body may not (ADR-0016 §9).
    wait: bool,
) -> Result<Run, String> {
    for (node, port) in seed.keys() {
        let n = g.node(node).ok_or_else(|| {
            format!("the journal has `{node}`, which is not a node of this graph")
        })?;
        if n.out_port != *port {
            return Err(format!(
                "the journal has `{node}.{port}`, but this graph has `{node}.{}`",
                n.out_port
            ));
        }
    }
    let mut instance = Instance::new(g, seed, Arc::new(methods.clone()), seq_base)?;
    instance.wait = wait;
    instance.run(trace, Some(on_entry))
}

/// Resume from a journal: its entries are replayed in order — each value goes
/// back on its slot and along the edges it went along the first time — so a slot
/// still holding arrivals its node had not taken keeps holding them. Nothing is
/// evaluated; every value comes from the file. Putting the values back without
/// their deliveries is what lost a `collect`'s queue: the batch it had already
/// taken was state, and the arrivals waiting behind it were not.
///
/// `inputs` is what the run was given at its entry (`--in`, and the header's
/// copy of it). Those are not firings, so the journal does not carry them; they
/// go in first, which is where they went the first time.
pub fn resume(
    g: &Graph,
    trace: bool,
    entries: &[Entry],
    inputs: &BTreeMap<(String, String), Value>,
    seq_base: usize,
) -> Result<Run, String> {
    let records: Vec<Record> = entries.iter().cloned().map(Record::Fired).collect();
    resume_with(g, trace, &records, inputs, seq_base, &Methods::std())
}

/// The same, with the table stack the run was started with: a replay puts values
/// back, so nothing is called — but the run continues afterwards, and what it
/// continues with must be the caller's stack, not the language's.
pub fn resume_with(
    g: &Graph,
    trace: bool,
    records: &[Record],
    inputs: &BTreeMap<(String, String), Value>,
    seq_base: usize,
    methods: &Methods,
) -> Result<Run, String> {
    resume_with_live(g, trace, records, inputs, seq_base, methods, &mut |_| {})
}

/// The same, reporting each firing as it happens; replay is not a firing, so
/// what comes through the sink is what this run itself did.
pub fn resume_with_live(
    g: &Graph,
    trace: bool,
    records: &[Record],
    inputs: &BTreeMap<(String, String), Value>,
    seq_base: usize,
    methods: &Methods,
    on_entry: &mut dyn FnMut(&Record),
) -> Result<Run, String> {
    let back = rebuild(g, records, inputs, methods)?;
    Instance::with_frame(back.graph, back.frame, seq_base, back.held, back.yields)
        .run(trace, Some(on_entry))
}

/// Replay a journal into a run that has not been driven: what a host needs when
/// it means to answer a wait, or to step the run itself instead of handing it a
/// loop. Nothing is evaluated — every value comes from the records.
pub fn resume_instance(
    g: &Graph,
    records: &[Record],
    inputs: &BTreeMap<(String, String), Value>,
    seq_base: usize,
    methods: &Methods,
) -> Result<Instance, String> {
    let back = rebuild(g, records, inputs, methods)?;
    Ok(Instance::with_frame(
        back.graph,
        back.frame,
        seq_base,
        back.held,
        back.yields,
    ))
}

/// The frame a journal puts back, with the steps it says are waiting and the
/// values it says left the run.
/// What a journal puts back: the frame, the steps it says are waiting, and the
/// values it says left the run.
struct Rebuilt {
    graph: Arc<Graph>,
    frame: Frame,
    held: BTreeMap<u64, Held>,
    yields: Vec<crate::journal::Yield>,
}

fn rebuild(
    g: &Graph,
    records: &[Record],
    inputs: &BTreeMap<(String, String), Value>,
    methods: &Methods,
) -> Result<Rebuilt, String> {
    let shared = Arc::new(g.clone());
    let mut f = Frame::new(
        0,
        0,
        Arc::clone(&shared),
        &BTreeMap::new(),
        Arc::new(methods.clone()),
    );
    for (slot, v) in inputs {
        if f.values.contains_key(slot) {
            continue;
        }
        f.values.insert(slot.clone(), v.clone());
        *f.stamps.entry(slot.clone()).or_insert(0) += 1;
        f.seeded.insert(slot.0.clone());
        f.deliver_on(slot, v, &Limits::none())?;
    }
    settle_seeded(&shared, &mut f);
    let mut held: BTreeMap<u64, Held> = BTreeMap::new();
    let mut yields: Vec<crate::journal::Yield> = Vec::new();
    for r in records {
        replay(&shared, &mut f, r, &mut held, &mut yields)?;
    }
    // No cursor to set: `replay` already put back what each node fired with and
    // what it read, so a node the journal covers cannot fire again. Where the
    // host stopped in its pass is not information the next host needs — and
    // after a parallel run there is no such place to point at.
    Ok(Rebuilt {
        graph: shared,
        frame: f,
        held,
        yields,
    })
}

/// One recorded firing, put back where it was: the value lands on the node's
/// slot, its inputs are marked used, a `collect`'s batch comes off the queue,
/// and the value is handed to whatever its edges let through — in the same
/// order, with the same guards, as when it fired.
fn replay(
    g: &Graph,
    f: &mut Frame,
    r: &Record,
    held: &mut BTreeMap<u64, Held>,
    yields: &mut Vec<crate::journal::Yield>,
) -> Result<(), String> {
    match r {
        Record::Fired(e) => replay_fired(g, f, e),
        // A segment's first record: the frame it describes takes the place of the
        // one replay had built, so the segment stands on its own (ADR-0012 §5).
        // Nothing before it is consulted, which is the whole point of writing it.
        Record::From(snap) => {
            f.values.clear();
            f.stamps.clear();
            f.backlog.clear();
            f.consumed.clear();
            f.fired.clear();
            f.seeded.clear();
            f.parked.clear();
            f.order.clear();
            for ((node, port), v, stamp) in &snap.values {
                let slot = (node.clone(), port.clone());
                f.values.insert(slot.clone(), v.clone());
                f.stamps.insert(slot, *stamp);
            }
            for ((node, port), q) in &snap.backlog {
                let slot = (node.clone(), port.clone());
                f.backlog.insert(slot, q.iter().cloned().collect());
            }
            for ((node, port), stamp) in &snap.consumed {
                f.consumed.insert((node.clone(), port.clone()), *stamp);
            }
            for (node, marks) in &snap.fired {
                f.fired.insert(node.clone(), marks.clone());
            }
            for node in &snap.seeded {
                f.seeded.insert(node.clone());
            }
            for ((node, port), v) in &snap.parked {
                f.parked.push(((node.clone(), port.clone()), v.clone()));
            }
            f.cursor = snap.cursor;
            f.fired_in_pass = snap.fired_in_pass;
            // `order` is not restored: it is what *this* run fired, which is what
            // `ok (N steps)` counts. A segment carries the state, not the report.
            held.clear();
            for h in &snap.held {
                held.insert(
                    h.token,
                    Held {
                        frame: f.id,
                        node: h.node.clone(),
                        key: h.key.clone(),
                        marks: h.marks.clone(),
                        drain: h
                            .drain
                            .as_ref()
                            .map(|(node, port, n)| ((node.clone(), port.clone()), *n)),
                    },
                );
            }
            Ok(())
        }
        // A step that fired and waited: put the wait back, and leave the node
        // unfired — the answer will be the firing that delivers a value.
        Record::Park(q) => {
            let node = g
                .node(&q.node)
                .ok_or_else(|| format!("the journal has `{}`, which is not a node", q.node))?;
            let drain = drain_of(f, node);
            held.insert(
                q.token,
                Held {
                    frame: q.frame,
                    node: q.node.clone(),
                    key: q.key.clone(),
                    marks: q.marks.clone(),
                    drain,
                },
            );
            f.order.push(q.node.clone());
            f.fired_in_pass = true;
            Ok(())
        }
        // The answer: exactly the firing the park stood in for.
        Record::Answer(a) => {
            let h = held.remove(&a.token).ok_or_else(|| {
                format!(
                    "the journal answers token {}, and no step is waiting for it",
                    a.token
                )
            })?;
            let node = g
                .node(&h.node)
                .ok_or_else(|| format!("the journal has `{}`, which is not a node", h.node))?;
            let ports = ports_of(g, node, &f.methods);
            deliver(
                f,
                &h.node,
                &node.out_port,
                h.marks,
                &ports,
                &h.drain,
                &a.value,
                &Limits::none(),
            )
        }
        // A value that left the run: it goes back to the outside, not to a port.
        Record::Yield(y) => {
            yields.push(y.clone());
            Ok(())
        }
    }
}

/// The `collect` drain a firing takes: the `n` it declares, less the one arrival
/// that was already on the slot.
fn drain_of(f: &Frame, node: &Node) -> Option<((String, String), usize)> {
    if node.op != "collect" {
        return None;
    }
    let n = match node.args.get("n") {
        Some(Arg::Lit(Value::Int(n))) if *n > 0 => *n as usize,
        _ => return None,
    };
    let islot = (node.name.clone(), "x".to_string());
    let unused = f.consumed.get(&islot).copied().unwrap_or(0)
        != f.stamps.get(&islot).copied().unwrap_or(0);
    Some((islot, n - usize::from(unused)))
}

fn replay_fired(g: &Graph, f: &mut Frame, e: &Entry) -> Result<(), String> {
    let node = g.node(&e.node).ok_or_else(|| {
        format!(
            "the journal has `{}`, which is not a node of this graph",
            e.node
        )
    })?;
    if node.out_port != e.port {
        return Err(format!(
            "the journal has `{}.{}`, but this graph has `{}.{}`",
            e.node, e.port, e.node, node.out_port
        ));
    }
    let node = node.clone();
    let ports = ports_of(g, &node, &f.methods);
    // `collect` eats `n` arrivals per firing: the `n` it declares, less the one
    // that was already sitting on the slot.
    let mut drain: Option<((String, String), usize)> = None;
    if node.op == "collect" {
        let n = match node.args.get("n") {
            Some(Arg::Lit(Value::Int(n))) if *n > 0 => *n as usize,
            _ => {
                return Err(format!("`{}`: `collect` needs a positive `n`", node.name));
            }
        };
        let islot = (node.name.clone(), "x".to_string());
        let unused = f.consumed.get(&islot).copied().unwrap_or(0)
            != f.stamps.get(&islot).copied().unwrap_or(0);
        drain = Some((islot, n - usize::from(unused)));
    }
    // What the node fired with: the same marks the kernel computes for it. A
    // value that lands afterwards makes them differ, which is what lets a
    // resumed run carry on — including a consumer that reads by name rather
    // than over an edge.
    let marks = marks_of(g, f, &node, &ports);
    let slot = (e.node.clone(), e.port.clone());
    f.values.insert(slot.clone(), e.value.clone());
    *f.stamps.entry(slot.clone()).or_insert(0) += 1;
    f.seeded.insert(e.node.clone());
    f.fired.insert(e.node.clone(), marks);
    mark_consumed(&e.node, &ports, &f.stamps, &mut f.consumed);
    if let Some((islot, k)) = &drain
        && let Some(q) = f.backlog.get_mut(islot)
    {
        for _ in 0..*k {
            q.pop_front();
        }
    }
    f.deliver_on(&slot, &e.value, &Limits::none())?;
    promote(&e.node, &mut f.values, &mut f.stamps, &mut f.backlog);
    Ok(())
}

/// The input ports a node awaits: an operator's declared ones, a def's
/// parameters, or whatever its arguments and edges name.
fn ports_of(g: &Graph, node: &Node, methods: &Methods) -> Vec<String> {
    let mut ports: Vec<String> =
        ins_of(g, &node.op, methods).unwrap_or_else(|| node.args.keys().cloned().collect());
    for k in node.args.keys() {
        if !ports.contains(k) {
            ports.push(k.clone());
        }
    }
    // An operation the language does not own (a host method) declares no ports, so
    // the ones an EDGE names are its ports too: `a -> b<n|>` says `b` receives on `n`.
    // For an operator this adds nothing — an edge into a port it does not have is
    // refused by `validate` long before a run exists.
    for edge in &g.edges {
        if edge.to.0 == node.name && !ports.contains(&edge.to.1) {
            ports.push(edge.to.1.clone());
        }
    }
    ports
}

/// The marks a node fires with: one stamp per port, read the way the kernel
/// reads them — from the node the argument names, or from the slot on the node
/// itself. A seeded node records the marks it had when it was seeded, so a
/// value arriving afterwards makes it fire again while an unchanged one does
/// not.
fn marks_of(g: &Graph, f: &Frame, node: &Node, ports: &[String]) -> Vec<u64> {
    let mut marks: Vec<u64> = Vec::with_capacity(ports.len());
    for port in ports {
        match node.args.get(port) {
            Some(Arg::Ref(r)) => marks.push(
                g.node(r)
                    .and_then(|rn| f.stamps.get(&(r.clone(), rn.out_port.clone())).copied())
                    .unwrap_or(0),
            ),
            Some(Arg::Lit(_)) | Some(Arg::Sub(_)) => marks.push(0),
            // An optional port with nothing on it is not waited for, so it is
            // not one of the marks the kernel compares.
            None => {
                let slot = (node.name.clone(), port.clone());
                if !f.values.contains_key(&slot) && ops::optional(&node.op).contains(&port.as_str())
                {
                    continue;
                }
                marks.push(f.stamps.get(&slot).copied().unwrap_or(0));
            }
        }
    }
    marks
}

/// Record what each seeded node had on its ports, so that only a later arrival
/// makes it run.
fn settle_seeded(g: &Graph, f: &mut Frame) {
    for node in &g.nodes {
        if !f.seeded.contains(&node.name) {
            continue;
        }
        let marks = marks_of(g, f, node, &ports_of(g, node, &f.methods));
        f.fired.insert(node.name.clone(), marks);
    }
}

/// One firing's effect on its frame: the value lands on the node's slot, its
/// inputs are marked read, a `collect`'s batch comes off the queue, and the value
/// goes along the edges the guards let it through. Live firings, answers to a
/// park, and a replay's answer all come here — one rule, three callers.
#[allow(clippy::too_many_arguments)]
fn deliver(
    f: &mut Frame,
    name: &str,
    port: &str,
    marks: Vec<u64>,
    ports: &[String],
    drain: &Option<((String, String), usize)>,
    out: &Value,
    limits: &Limits,
) -> Result<(), String> {
    let slot = (name.to_string(), port.to_string());
    f.values.insert(slot.clone(), out.clone());
    *f.stamps.entry(slot.clone()).or_insert(0) += 1;
    f.fired.insert(name.to_string(), marks);
    mark_consumed(name, ports, &f.stamps, &mut f.consumed);
    if let Some((islot, k)) = drain
        && let Some(q) = f.backlog.get_mut(islot)
    {
        for _ in 0..*k {
            q.pop_front();
        }
    }
    f.order.push(name.to_string());
    f.fired_in_pass = true;
    f.deliver_on(&slot, out, limits)?;
    promote(name, &mut f.values, &mut f.stamps, &mut f.backlog);
    Ok(())
}

/// What each node is still holding, and for what: counted in arrivals, since an
/// arrival the node already took is gone. A node holding nothing is not
/// waiting — it simply never came up.
fn waiting(g: &Graph, f: &Frame) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for node in &g.nodes {
        let ports = ports_of(g, node, &f.methods);
        let mut held = 0usize;
        let mut empty: Vec<String> = Vec::new();
        for port in &ports {
            let slot = (node.name.clone(), port.clone());
            let queued = f.backlog.get(&slot).map_or(0, |q| q.len());
            let on_slot = usize::from(
                f.values.contains_key(&slot)
                    && f.consumed.get(&slot).copied().unwrap_or(0)
                        != f.stamps.get(&slot).copied().unwrap_or(0),
            );
            held += queued + on_slot;
            // A port with nothing on it is what the node is short of — but an
            // argument is not automatically a value: `add(b: q)` reads a node
            // that may never have fired, and calling that port supplied left the
            // line saying "holding an arrival" with no word about `b`.
            if queued + on_slot == 0 {
                let supplied = match node.args.get(port.as_str()) {
                    None => false,
                    Some(Arg::Ref(src)) => g
                        .node(src)
                        .is_some_and(|n| f.values.contains_key(&(src.clone(), n.out_port.clone()))),
                    Some(Arg::Lit(_)) | Some(Arg::Sub(_)) => true,
                };
                if !supplied {
                    empty.push(port.clone());
                }
            }
        }
        if held == 0 {
            continue;
        }
        let reason = if node.op == "collect" {
            // The count a `collect` wants is a literal or another node's value,
            // and a run that is *about* to say how many arrivals are missing
            // knows both: `has 1 of ?` sent the reader looking for a number the
            // frame was holding all along.
            let n = match node.args.get("n") {
                Some(Arg::Lit(Value::Int(n))) if *n > 0 => Some(*n as usize),
                Some(Arg::Ref(src)) => match f.values.get(&(src.clone(), "out".to_string())) {
                    Some(Value::Int(n)) if *n > 0 => Some(*n as usize),
                    _ => None,
                },
                _ => None,
            };
            match n {
                Some(n) => format!("`collect` has {held} of {n}"),
                None => format!("`collect` has {held}, and the count it wants has not arrived"),
            }
        } else if !empty.is_empty() {
            format!(
                "waiting on {}",
                empty
                    .iter()
                    .map(|p| format!("`{p}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            "holding an arrival".to_string()
        };
        out.push((node.name.clone(), reason));
    }
    out
}

/// Run until nothing more can fire, handing each def body's outputs back to the
/// call that is waiting for them.
/// One firing a phase has already decided on: which frame, which node, and what
/// the node will be given. It borrows nothing, so a host can hand it to a worker
/// that knows nothing about the run.
pub struct Step {
    frame: usize,
    action: Action,
    g: Arc<Graph>,
    methods: Arc<Methods>,
}

/// The steps one frame had ready at the same moment. They do not read each
/// other's writes, so the order they were found in is the order they are
/// committed in — the order a single pass would have taken them.
pub struct Phase {
    steps: Vec<Step>,
}

impl Phase {
    /// How many steps the host has to run before it can commit.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The steps themselves, for a host that means to answer them elsewhere.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// The nodes this phase will fire, in commit order. A host uses this to
    /// decide where each step goes; it cannot answer any of them from here.
    pub fn nodes(&self) -> impl Iterator<Item = &str> {
        self.steps.iter().map(|s| s.action.node())
    }
}

/// What one step produced: the value it fires with, and — when the step was a
/// container whose body yielded — the batch those yields make. A container is
/// one step (ADR-0014), so its body's yields leave with that one firing, as one
/// `Yield` whose value is a list.
pub struct Produced {
    pub answer: Answer,
    pub batch: Option<Value>,
}

impl Step {
    /// What this step produces, answered from the step alone — the graph, the
    /// methods and the values it was handed. A host may call this on any thread;
    /// merging the answer is `submit`'s job.
    pub fn value(&self) -> Result<Produced, String> {
        match &self.action {
            Action::Fire {
                name,
                inputs,
                subs,
                batch,
                ..
            } => {
                if let Some(batch) = batch {
                    return Ok(Produced {
                        answer: Answer::Value(Value::List(batch.clone())),
                        batch: None,
                    });
                }
                let node = self
                    .g
                    .node(name)
                    .ok_or_else(|| format!("`{name}` is not in this graph"))?;
                let line = node.line;
                eval_node(&self.g, &self.methods, node, inputs, subs).map_err(|e| {
                    if line == 0 {
                        format!("`{name}`: {e}")
                    } else {
                        format!("`{name}` (line {line}): {e}")
                    }
                })
            }
            // A call and a container are not values: they change what the frame
            // is doing, and only `submit` may do that.
            Action::Call { .. } => Ok(Produced {
                answer: Answer::Value(Value::Unit),
                batch: None,
            }),
        }
    }

    pub fn frame(&self) -> usize {
        self.frame
    }

    pub fn node(&self) -> &str {
        self.action.node()
    }

    /// The op the node names — what a host reads to decide whether this step is its
    /// own to answer (`call`, `send`) or the language's.
    pub fn op(&self) -> &str {
        match &self.action {
            Action::Fire { op, .. } | Action::Call { op, .. } => op,
        }
    }

    /// The values this step was handed, port by port, as the run gathered them.
    ///
    /// A host that answers a step itself needs this: answering IS producing the
    /// step's value, and a value is a function of what it was given. `value()` is the
    /// same reading with the method stack on top — a host step has no method here, so
    /// the host takes the ports and answers them its own way.
    pub fn inputs(&self) -> &BTreeMap<String, Value> {
        match &self.action {
            Action::Fire { inputs, .. } | Action::Call { inputs, .. } => inputs,
        }
    }
}

impl Action {
    fn node(&self) -> &str {
        match self {
            Action::Fire { name, .. } | Action::Call { name, .. } => name,
        }
    }
}

/// A run in progress: the frames, the sequence number, the firings so far, and
/// the entries they produced. Everything a run needs to go on lives here, so
/// nothing has to live on the Rust stack — that is what makes a run something a
/// host can hold, step, or put down and pick up.
/// What a run will not do. The engine imposes nothing of its own — how far a run
/// goes is the caller's decision (ADR-0012 §5) — so every limit here is one a
/// caller asked for, and none of them is on by default.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits {
    /// Stop with an error once the run has fired more than this many steps.
    pub steps: Option<usize>,
    /// Stop when the frame stack holds more than this many frames.
    pub frames: Option<usize>,
    /// How many values one input slot may hold behind the one its node used.
    pub backlog: Option<usize>,
}

impl Limits {
    /// Nothing: what the engine means by "no limit", and the default.
    pub fn none() -> Self {
        Limits::default()
    }
}

/// Where a driver stopped. A paused run is not a failed one: `finished` is the
/// whole difference, and `suspended` says the run is waiting rather than done.
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub fires: usize,
    pub finished: bool,
    pub suspended: usize,
}

pub struct Instance {
    /// The id the next frame gets. Frame 0 is the root; ids only grow.
    next_id: usize,
    root: Arc<Graph>,
    frames: BTreeMap<usize, Frame>,
    /// Where the current sweep has got to: frames are visited in id order, and
    /// a sweep that moved nothing is the end of the run.
    sweep: usize,
    /// Whether anything fired or converged since this sweep began.
    moved: bool,
    /// Frames whose phase table is out in a host's hands. One frame never has
    /// two: the second claim would hand out the same steps again.
    claimed: BTreeSet<usize>,
    /// Steps waiting for an answer, by token, and the same ones by where they
    /// sit: a node in here does not fire again until its answer arrives.
    held: BTreeMap<u64, Held>,
    at_held: BTreeMap<(usize, String), u64>,
    /// Whether a step here may wait. A container's body may not: it is not a
    /// frame, and its records have nowhere to be kept (ADR-0016 §9).
    wait: bool,
    /// The limits this caller asked for; `Limits::none()` unless it asked.
    limits: Limits,
    seq: usize,
    fires: usize,
    entries: Vec<Entry>,
    /// Values this run handed to the outside (ADR-0016): what this run's
    /// `yield` steps fired, plus what a replay put back from the records.
    yields: Vec<crate::journal::Yield>,
}

impl Instance {
    /// A frame by id, not by position: position is a stack accident.
    fn frame(&self, id: usize) -> &Frame {
        self.frames.get(&id).expect("a frame the run knows")
    }

    fn frame_mut(&mut self, id: usize) -> &mut Frame {
        self.frames.get_mut(&id).expect("a frame the run knows")
    }

    /// A run about to start: one frame, holding what the entry was given.
    pub fn new(
        root: Arc<Graph>,
        seed: &BTreeMap<(String, String), Value>,
        methods: Arc<Methods>,
        seq_base: usize,
    ) -> Result<Self, String> {
        let mut frame = Frame::new(0, 0, Arc::clone(&root), seed, methods);
        for (slot, v) in seed {
            frame.deliver_on(slot, v, &Limits::none())?;
        }
        Ok(Instance {
            next_id: 1,
            root,
            frames: BTreeMap::from([(frame.id, frame)]),
            sweep: 0,
            moved: false,
            claimed: BTreeSet::new(),
            held: BTreeMap::new(),
            at_held: BTreeMap::new(),
            wait: true,
            limits: Limits::none(),
            seq: seq_base,
            fires: 0,
            entries: Vec::new(),
            yields: Vec::new(),
        })
    }

    /// A run whose frame the caller has already put back together (a resume),
    /// with the steps the journal says are waiting and the values it says were
    /// yielded.
    fn with_frame(
        root: Arc<Graph>,
        frame: Frame,
        seq_base: usize,
        held: BTreeMap<u64, Held>,
        yields: Vec<crate::journal::Yield>,
    ) -> Self {
        let at_held = held
            .iter()
            .map(|(token, h)| ((h.frame, h.node.clone()), *token))
            .collect();
        Instance {
            next_id: 1,
            root,
            frames: BTreeMap::from([(frame.id, frame)]),
            sweep: 0,
            moved: false,
            claimed: BTreeSet::new(),
            held,
            at_held,
            wait: true,
            limits: Limits::none(),
            seq: seq_base,
            fires: 0,
            entries: Vec::new(),
            yields,
        }
    }

    /// Drive the run to its end: the loop over the frames, unchanged — what
    /// moved is where its state lives.
    pub fn run(
        mut self,
        trace: bool,
        mut sink: Option<&mut dyn FnMut(&Record)>,
    ) -> Result<Run, String> {
        // A host that keeps nothing still gets a sink: the loop is the same either
        // way, and a branch per firing is a cost the run does not need.
        let mut quiet = |_: &Record| {};
        let out: &mut dyn FnMut(&Record) = match sink.as_mut() {
            Some(s) => &mut **s,
            None => &mut quiet,
        };
        self.drive(trace, out)?;

        let root = self.frames.remove(&0).expect("the root frame");
        let skipped: Vec<String> = root
            .g
            .nodes
            .iter()
            .filter(|n| !root.fired.contains_key(&n.name) && !root.seeded.contains(&n.name))
            .map(|n| n.name.clone())
            .collect();
        let waiting = waiting(&root.g, &root);
        let suspended = self.suspended();
        Ok(Run {
            values: root.values,
            order: root.order,
            skipped,
            waiting,
            entries: self.entries,
            suspended,
            yields: self.yields,
        })
    }

    /// The root frame as a record: what a segment of a rotating journal starts
    /// with (ADR-0012 §5). It is written only when the frame is the whole state —
    /// no phase out in a host's hands, no call still open — because a segment
    /// that began inside a call could not be resumed on its own.
    pub fn snapshot(&self) -> Result<crate::journal::Snapshot, String> {
        if !self.claimed.is_empty() {
            return Err("a phase is still out in a host's hands".to_string());
        }
        if self.frames.len() > 1 {
            return Err("a call is still open: the root frame is not the whole state".to_string());
        }
        let f = self
            .frames
            .get(&0)
            .ok_or_else(|| "there is no root frame to write down".to_string())?;
        if !f.awaiting.is_empty() {
            return Err("a call is still owed a value".to_string());
        }
        Ok(crate::journal::Snapshot {
            seq: self.seq,
            values: f
                .values
                .iter()
                .map(|(slot, v)| (slot.clone(), v.clone(), *f.stamps.get(slot).unwrap_or(&0)))
                .collect(),
            backlog: f
                .backlog
                .iter()
                .filter(|(_, q)| !q.is_empty())
                .map(|(slot, q)| (slot.clone(), q.iter().cloned().collect()))
                .collect(),
            consumed: f.consumed.clone().into_iter().collect(),
            fired: f.fired.clone().into_iter().collect(),
            seeded: f.seeded.iter().cloned().collect(),
            parked: f.parked.clone(),
            cursor: f.cursor,
            fired_in_pass: f.fired_in_pass,
            held: self
                .held
                .iter()
                .map(|(token, h)| crate::journal::HeldIn {
                    token: *token,
                    node: h.node.clone(),
                    key: h.key.clone(),
                    marks: h.marks.clone(),
                    drain: h.drain.as_ref().map(|(slot, n)| (slot.0.clone(), slot.1.clone(), *n)),
                })
                .collect(),
        })
    }

    /// How many steps this instance has fired: what a driver's budget is counted
    /// against when it drives phase by phase.
    pub fn fires(&self) -> usize {
        self.fires
    }

    /// Ask for limits. The engine has none of its own (ADR-0012 §5): a caller
    /// that wants a ceiling says so here, and gets an error rather than a hang.
    pub fn limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    /// Drive at most `budget` firings, then hand the run back. This is how a
    /// host decides how long a run goes: `None` drives to the end (which is
    /// `run`), a number stops where the caller asked and leaves the instance in
    /// hand — to go on, to be dropped, or for the journal to carry.
    pub fn run_at_most(
        &mut self,
        budget: Option<usize>,
        trace: bool,
        sink: &mut dyn FnMut(&Record),
    ) -> Result<Progress, String> {
        loop {
            if let Some(budget) = budget
                && self.fires >= budget
            {
                break;
            }
            let Some(phase) = self.claim(sink)? else {
                return Ok(Progress {
                    fires: self.fires,
                    finished: self.held.is_empty(),
                    suspended: self.held.len(),
                });
            };
            self.submit(phase, trace, sink)?;
        }
        Ok(Progress {
            fires: self.fires,
            finished: false,
            suspended: self.held.len(),
        })
    }

    /// Run to the end, one phase at a time.
    fn drive(&mut self, trace: bool, sink: &mut dyn FnMut(&Record)) -> Result<(), String> {
        while let Some(phase) = self.claim(sink)? {
            self.submit(phase, trace, sink)?;
        }
        Ok(())
    }

    /// One firing, committed: the value lands on the node's slot, its inputs are
    /// marked used, a `collect`'s batch comes off the queue, and the value is
    /// handed to whatever its edges let through.
    #[allow(clippy::too_many_arguments)]
    fn fire(
        &mut self,
        idx: usize,
        name: &str,
        op: &str,
        port: &str,
        marks: Vec<u64>,
        ports: &[String],
        drain: &Option<((String, String), usize)>,
        out: Value,
        batch: Option<Value>,
        trace: bool,
        sink: &mut dyn FnMut(&Record),
    ) -> Result<(), String> {
        if trace {
            let depth = self.frame(idx).depth;
            println!("{}{} ({}) -> {}", "  ".repeat(depth), name, op, out);
        }
        if idx == 0 {
            self.seq += 1;
            let e = Entry {
                seq: self.seq,
                frame: idx,
                node: name.to_string(),
                op: op.to_string(),
                port: port.to_string(),
                value: out.clone(),
            };
            sink(&Record::Fired(e.clone()));
            self.entries.push(e);
        }
        // The tee's second door, and there are two ways through it: a `yield`
        // step hands out its own value, and a container hands out the batch its
        // body yielded (one step, one batch — ADR-0014). The engine writes both:
        // operators are pure, and the journal is the engine's.
        if op == "yield" {
            self.yield_out(idx, out.clone(), sink);
        }
        if let Some(batch) = batch {
            self.yield_out(idx, batch, sink);
        }
        let limits = self.limits;
        deliver(
            self.frame_mut(idx),
            name,
            port,
            marks,
            ports,
            drain,
            &out,
            &limits,
        )?;
        self.fires += 1;
        if let Some(n) = self.limits.steps
            && self.fires > n
        {
            return Err(format!("the run passed the {n} steps it was given"));
        }
        Ok(())
    }

    /// One value leaves the run (ADR-0012 §1). A body's run has nowhere to hand
    /// it — its sink is a discard — so it keeps it on `Run.yields` instead, and
    /// the container that ran it turns the lot into one batch.
    fn yield_out(&mut self, idx: usize, value: Value, sink: &mut dyn FnMut(&Record)) {
        self.seq += 1;
        let y = Yield {
            seq: self.seq,
            frame: idx,
            scope: self.scope_of(idx),
            value,
        };
        if self.wait {
            sink(&Record::Yield(y.clone()));
        }
        self.yields.push(y);
    }

    /// A step that fired and will have its value later (ADR-0016). Nothing is
    /// delivered and nothing is marked read: the park is the record, the answer
    /// will be a firing under the same node, and until it arrives this node does
    /// not fire again.
    #[allow(clippy::too_many_arguments)]
    fn park(
        &mut self,
        idx: usize,
        name: &str,
        key: String,
        marks: Vec<u64>,
        drain: Option<((String, String), usize)>,
        trace: bool,
        sink: &mut dyn FnMut(&Record),
    ) -> Result<(), String> {
        if !self.wait {
            return Err(format!(
                "`{name}` cannot wait inside a container body: a body is not a frame"
            ));
        }
        self.seq += 1;
        let token = self.seq as u64;
        if trace {
            let depth = self.frame(idx).depth;
            println!("{}{} (waiting) -> {}", "  ".repeat(depth), name, key);
        }
        sink(&Record::Park(Park {
            seq: self.seq,
            frame: idx,
            node: name.to_string(),
            token,
            key: key.clone(),
            marks: marks.clone(),
        }));
        self.held.insert(
            token,
            Held {
                frame: idx,
                node: name.to_string(),
                key,
                marks,
                drain,
            },
        );
        self.at_held.insert((idx, name.to_string()), token);
        let f = self.frame_mut(idx);
        f.order.push(name.to_string());
        f.fired_in_pass = true;
        self.fires += 1;
        Ok(())
    }

    /// Answer a step that is waiting: the value is what its firing would have
    /// produced, delivered now. A token nobody is waiting for is refused by name
    /// — a second answer to the same wait cannot silently replace the first.
    pub fn answer(
        &mut self,
        token: u64,
        value: Value,
        trace: bool,
        sink: &mut dyn FnMut(&Record),
    ) -> Result<(), String> {
        let held = self
            .held
            .remove(&token)
            .ok_or_else(|| format!("no step is waiting for token {token}"))?;
        self.at_held.remove(&(held.frame, held.node.clone()));
        self.seq += 1;
        sink(&Record::Answer(Journaled {
            seq: self.seq,
            token,
            value: value.clone(),
        }));
        let (op, port, ports) = {
            let f = self.frame(held.frame);
            let node = f
                .g
                .node(&held.node)
                .ok_or_else(|| format!("`{}` is not in this graph", held.node))?;
            (
                node.op.clone(),
                node.out_port.clone(),
                ports_of(&f.g, node, &f.methods),
            )
        };
        self.fire(
            held.frame,
            &held.node,
            &op,
            &port,
            held.marks,
            &ports,
            &held.drain,
            value,
            // An answered step is a value, not a body's yields.
            None,
            trace,
            sink,
        )
    }

    /// Where a frame sits in the run, as a yielded value names it: the root, or
    /// the chain of call nodes that made it (ADR-0012 §1). A body's runs are not
    /// frames, so no element index is ever anything but 0 here.
    fn scope_of(&self, frame: usize) -> Scope {
        let mut path: Vec<(String, usize)> = Vec::new();
        let mut at = frame;
        while let Some(f) = self.frames.get(&at) {
            let Some((up, call)) = &f.parent else {
                break;
            };
            path.push((call.clone(), 0));
            at = *up;
        }
        if path.is_empty() {
            Scope::Root
        } else {
            path.reverse();
            Scope::In(path)
        }
    }

    /// The steps that are waiting, in token order: what a host has to answer
    /// before this run can go on.
    pub fn suspended(&self) -> Vec<Waiting> {
        self.held
            .iter()
            .map(|(token, h)| Waiting {
                token: *token,
                frame: h.frame,
                node: h.node.clone(),
                key: h.key.clone(),
            })
            .collect()
    }

    /// The steps a frame has ready right now, in the order it would have taken
    /// them. A step holds what its node will be given, so committing it later is
    /// the same as doing it now — which is what makes a phase something a host
    /// can run elsewhere. A call ends the phase: the frame that made it is
    /// waiting on its body.
    ///
    /// The sink is here, not only on `submit`, because collecting can itself
    /// finish a call and write its entry down. A buffer for that would be a
    /// second account of what the run did: one a host driving its own loop could
    /// not drain, and one that cost the run its last entry whenever a call was
    /// the last thing to come back.
    pub fn claim(&mut self, sink: &mut dyn FnMut(&Record)) -> Result<Option<Phase>, String> {
        let mut spins = 0usize;
        loop {
            spins += 1;
            if spins > 10_000 {
                let state: Vec<String> = self
                    .frames
                    .iter()
                    .map(|(id, f)| {
                        format!(
                            "frame {id}: awaiting {:?}, cursor {}",
                            f.awaiting.keys().collect::<Vec<_>>(),
                            f.cursor
                        )
                    })
                    .collect();
                return Err(format!(
                    "claim cannot settle: claimed {:?}; sweep {}; {}",
                    self.claimed,
                    self.sweep,
                    state.join("; ")
                ));
            }
            // A sweep visits every frame once, in id order. A frame that owes a
            // call is not out of the sweep: it may have other nodes ready, and
            // that is exactly what "a call does not block its caller" means.
            let next = self
                .frames
                .range(self.sweep..)
                .map(|(id, _)| *id)
                .find(|id| !self.claimed.contains(id));
            let Some(idx) = next else {
                // Round the ring. If anything moved while it ran, go round
                // again — and a new sweep reads each frame from its top, so a
                // node that was not ready when the last sweep passed it gets
                // looked at again; otherwise its frame would look converged.
                self.sweep = 0;
                if self.moved {
                    self.moved = false;
                    continue;
                }
                return Ok(None);
            };
            self.sweep = idx + 1;
            let limits = self.limits;
            resolve_parked(self.frame_mut(idx), &limits)?;
            let mut steps = Vec::new();
            let mut from = self.frame_mut(idx).cursor;
            loop {
                let found = {
                    let f = self.frame(idx);
                    next_action(f, &self.root, from)?
                };
                let Some((at, action)) = found else {
                    break;
                };
                from = at + 1;
                // A node waiting for its answer is not ready to fire, whatever
                // its ports say: the value it would have produced has not
                // arrived, and firing again would be a second call for one wait.
                if let Action::Fire { name, .. } = &action
                    && self.at_held.contains_key(&(idx, name.clone()))
                {
                    continue;
                }
                // A call or a container needs work of its own before anything
                // downstream of it can go: the phase ends here, so whatever else
                // this frame had ready goes into the next phase, in order.
                let waits = matches!(action, Action::Call { .. });
                steps.push(Step {
                    frame: idx,
                    action,
                    g: Arc::clone(&self.frame(idx).g),
                    methods: Arc::clone(&self.frame(idx).methods),
                });
                if waits {
                    break;
                }
            }
            if !steps.is_empty() {
                self.frame_mut(idx).cursor = from;
                self.frame_mut(idx).fired_in_pass = true;
                self.claimed.insert(idx);
                self.moved = true;
                return Ok(Some(Phase { steps }));
            }
            if self.claimed.contains(&idx) {
                // Its table is out: the host has it, and until it comes back
                // this frame is neither done nor runnable.
                continue;
            }
            if !self.frame_mut(idx).fired_in_pass {
                // A pass from the top found nothing. Before calling the frame
                // done, one more look: the rest of the sweep may hand it a
                // value (a call coming back, another frame landing something),
                // and a node the cursor went past before its value arrived has
                // to be read from the top to be seen.
                if !self.frame(idx).awaiting.is_empty() {
                    // Not finished — waiting on a call. The frames it owes
                    // still get their turn in this sweep.
                    self.frame_mut(idx).fired_in_pass = true;
                    continue;
                }
                if idx == 0 {
                    return Ok(None);
                }
                // The frame has converged: hand each declared output to the
                // call node that is waiting in the parent.
                let child = self.frames.remove(&idx).expect("a child frame");
                // The parent is the frame that was waiting on this one, found by
                // the call it owes rather than by position.
                let parent_id = self
                    .frames
                    .iter()
                    .find(|(_, f)| f.awaiting.contains_key(&child.id))
                    .map(|(id, _)| *id)
                    .expect("a frame below the root is awaited");
                let (call_node, owed_marks, outs) = self.frames[&parent_id]
                    .awaiting
                    .get(&child.id)
                    .expect("the call that was awaited")
                    .clone();
                self.frames
                    .get_mut(&parent_id)
                    .expect("the parent frame")
                    .awaiting
                    .remove(&child.id);
                // The parent is the frame the call was written in: the root is
                // frame 0, not "whatever is left after the pop". A run may owe
                // several calls at once, so "one frame left" is a stack
                // accident, not the root.
                let at_root = parent_id == 0;
                let limits = self.limits;
                let parent = self.frames.get_mut(&parent_id).expect("the parent frame");
                // The call node is written in the parent's graph, so that is
                // where its line comes from — a failure of the call itself
                // ("the body produced no `out`") has to say where to look.
                let call_line = parent.g.node(&call_node).map_or(0, |n| n.line);
                let mut landed: Vec<(String, Value)> = Vec::new();
                for (out_name, (node, port)) in &outs {
                    let v = child
                        .values
                        .get(&(node.clone(), port.clone()))
                        .cloned()
                        .or_else(|| {
                            child
                                .values
                                .iter()
                                .find(|((n, _), _)| n == node)
                                .map(|(_, v)| v.clone())
                        })
                        .ok_or_else(|| {
                            placed(
                                &call_node,
                                call_line,
                                &format!("the body produced no `{out_name}`"),
                            )
                        })?;
                    landed.push((out_name.clone(), v));
                }
                parent.fired.insert(call_node.clone(), owed_marks);
                parent.order.push(call_node.clone());
                for (out_name, v) in landed {
                    // The call node's port is the def's declared output, and a
                    // variant coming back through it is still that output.
                    let slot = (call_node.clone(), out_name);
                    // Only the root frame is journaled: a body's own firings
                    // are the call's business, and a journal entry naming a
                    // node that is not in the program could never be resumed.
                    if at_root {
                        self.seq += 1;
                        // The operator a call node has is the def's name, which
                        // is what a resume compares against: writing "call"
                        // here made every program with a def in it unresumable.
                        let real_op = parent
                            .g
                            .node(&call_node)
                            .map(|n| n.op.clone())
                            .unwrap_or_else(|| "call".to_string());
                        // The frame the call node is written in — not "the root"
                        // by assumption. Only root firings are journaled today,
                        // so this is 0 for now; the day a nested firing is
                        // written down, its key must already be right.
                        let e = Entry {
                            seq: self.seq,
                            frame: parent_id,
                            node: call_node.clone(),
                            op: real_op,
                            port: slot.1.clone(),
                            value: v.clone(),
                        };
                        sink(&Record::Fired(e.clone()));
                        self.entries.push(e);
                    }
                    parent.values.insert(slot.clone(), v.clone());
                    *parent.stamps.entry(slot.clone()).or_insert(0) += 1;
                    parent.deliver_on(&slot, &v, &limits)?;
                }
                parent.cursor = 0;
                parent.fired_in_pass = false;
                self.moved = true;
            } else {
                // Back to the top for another pass. This is a reason to go round
                // the sweep again even though nothing fired in this visit: the
                // pass the frame was in is over, and the next one may find a
                // node whose value only arrived after the cursor went past it.
                self.frame_mut(idx).cursor = 0;
                self.frame_mut(idx).fired_in_pass = false;
                self.moved = true;
            }
        }
    }

    /// Apply a phase: the firings happen here, in the order the phase lists them.
    /// `seq` is handed out here too, so a journal does not depend on which worker
    /// produced which value.
    pub fn submit(
        &mut self,
        phase: Phase,
        trace: bool,
        sink: &mut dyn FnMut(&Record),
    ) -> Result<(), String> {
        let n = phase.steps.len();
        self.submit_values(phase, vec![None; n], trace, sink)
    }

    /// Merge a phase whose steps someone else answered: `values[i]` is the value
    /// of `steps[i]`, or `None` to let this call compute it. A worker pool fills
    /// the vector with what its threads returned; a serial host passes `None`
    /// everywhere and gets the same journal.
    pub fn submit_values(
        &mut self,
        phase: Phase,
        values: Vec<Option<Answer>>,
        trace: bool,
        sink: &mut dyn FnMut(&Record),
    ) -> Result<(), String> {
        if let Some(step) = phase.steps.first() {
            self.claimed.remove(&step.frame);
        }
        for (i, step) in phase.steps.into_iter().enumerate() {
            let idx = step.frame;
            let produced = match values.get(i) {
                // A host that answered the step itself produced a value, not a
                // body's yields: a container it answered hands no batch out.
                Some(Some(v)) => Produced {
                    answer: v.clone(),
                    batch: None,
                },
                _ => step.value()?,
            };
            let action = step.action;
            match action {
                Action::Fire {
                    name,
                    op,
                    slot,
                    inputs: _,
                    subs: _,
                    batch: _,
                    marks,
                    ports,
                    drain,
                } => {
                    let out = match produced.answer {
                        Answer::Value(v) => v,
                        // The step fired and will have its value later: it
                        // leaves a park behind and nothing is delivered yet.
                        Answer::Pending { key } => {
                            self.park(idx, &name, key, marks, drain, trace, sink)?;
                            continue;
                        }
                    };
                    self.fire(
                        idx,
                        &name,
                        &op,
                        &slot.1,
                        marks,
                        &ports,
                        &drain,
                        out,
                        produced.batch,
                        trace,
                        sink,
                    )?;
                }
                Action::Call {
                    name,
                    op,
                    marks,
                    inputs,
                    body,
                } => {
                    let mut seed_child: BTreeMap<(String, String), Value> = BTreeMap::new();
                    for (node, port) in &body.params {
                        let v = inputs
                            .get(port)
                            .cloned()
                            .ok_or_else(|| format!("`{op}` is missing its `{port}` argument"))?;
                        seed_child.insert((node.clone(), port.clone()), v);
                    }
                    {
                        let f = self.frame_mut(idx);
                        if let Some(ins) = ins_of(&f.g, &op, &f.methods) {
                            mark_consumed(&name, &ins, &f.stamps, &mut f.consumed);
                        }
                        promote(&name, &mut f.values, &mut f.stamps, &mut f.backlog);
                    }
                    if let Some(n) = self.limits.frames
                        && self.frames.len() > n
                    {
                        return Err(format!(
                            "`{op}` went more than {n} frames deep; the recursion is not terminating"
                        ));
                    }
                    let id = self.next_id;
                    self.next_id += 1;
                    let depth = self.frame(idx).depth + 1;
                    let mut child = Frame::new(
                        id,
                        depth,
                        Arc::clone(&body.graph),
                        &seed_child,
                        Arc::clone(&self.frame(idx).methods),
                    );
                    child.parent = Some((idx, name.clone()));
                    let f = self.frame_mut(idx);
                    f.awaiting
                        .insert(id, (name, marks.clone(), body.outs.clone()));
                    self.frames.insert(id, child);
                }
            }
        }
        Ok(())
    }
}

/// One element's run, with whatever its body yielded added to the batch.
fn take_element(
    sub: &SubGraph,
    seed: &BTreeMap<(String, String), Value>,
    op: &str,
    at: usize,
    methods: &Methods,
    batch: &mut Vec<Value>,
) -> Result<Run, String> {
    let run = run_element(sub, seed, op, at, methods)?;
    batch.extend(run.yields.iter().map(|y| y.value.clone()));
    Ok(run)
}

/// The batch that leaves with the container's firing: nothing yielded means the
/// container hands nothing out, which is not the same as handing out an empty
/// list — the list is still there on `out`.
fn with_batch(v: Value, batch: Vec<Value>) -> (Value, Option<Value>) {
    if batch.is_empty() {
        (v, None)
    } else {
        (v, Some(Value::List(batch)))
    }
}

/// Run a template once, and say which element if it fails: a failure inside a
/// body is about one value out of many, and "the body failed" leaves the reader
/// to find which one.
fn run_element(
    sub: &SubGraph,
    seed: &BTreeMap<(String, String), Value>,
    op: &str,
    at: usize,
    methods: &Methods,
) -> Result<Run, String> {
    run_live(
        Arc::clone(&sub.graph),
        false,
        seed,
        0,
        methods,
        &mut |_| {},
        // A body is not a frame: a step there has no journal to be parked in.
        false,
    )
    .map_err(|e| format!("`{op}` on `xs[{at}]`: {e}"))
}

fn run_container(
    op: &str,
    subs: &BTreeMap<&str, &SubGraph>,
    inputs: &BTreeMap<&str, Value>,
    methods: &Methods,
) -> Result<(Value, Option<Value>), String> {
    // A container is one step, so what its body yields leaves as one batch: the
    // values, in element order, handed out with this one firing (ADR-0014).
    let mut batch: Vec<Value> = Vec::new();
    let sub = subs
        .get("f")
        .ok_or_else(|| format!("`{op}` needs a def as `f`"))?;
    let xs = match inputs.get("xs") {
        Some(Value::List(items)) => items,
        _ => return Err(format!("`{op}` needs a list in `xs`")),
    };
    // Everything the call site bound past `xs` / `acc` is a parameter of the
    // body: the body sees it as an ordinary parameter node.
    let mut extras: Vec<((String, String), Value)> = Vec::new();
    for n in &sub.graph.nodes {
        if n.op != "param" || n.name == "xs" || n.name == "acc" {
            continue;
        }
        if let Some(v) = inputs.get(n.name.as_str()) {
            extras.push(((n.name.clone(), n.out_port.clone()), v.clone()));
        }
    }
    match op {
        "map" => {
            let mut out = Vec::with_capacity(xs.len());
            for (at, item) in xs.iter().enumerate() {
                let mut seed = BTreeMap::new();
                seed.insert(sub.inputs[0].clone(), item.clone());
                for (slot, v) in &extras {
                    seed.insert(slot.clone(), v.clone());
                }
                let run = take_element(sub, &seed, op, at, methods, &mut batch)?;
                out.push(
                    run.values.get(&sub.output).cloned().ok_or_else(|| {
                        format!("`{op}`: the body produced no `{}`", sub.output.0)
                    })?,
                );
            }
            Ok(with_batch(Value::List(out), batch))
        }
        "fold" => {
            let mut acc = inputs
                .get("acc")
                .cloned()
                .ok_or_else(|| "`fold` needs `acc`".to_string())?;
            for (at, item) in xs.iter().enumerate() {
                let mut seed = BTreeMap::new();
                seed.insert(sub.inputs[0].clone(), acc.clone());
                seed.insert(sub.inputs[1].clone(), item.clone());
                for (slot, v) in &extras {
                    seed.insert(slot.clone(), v.clone());
                }
                let run = take_element(sub, &seed, op, at, methods, &mut batch)?;
                acc =
                    run.values.get(&sub.output).cloned().ok_or_else(|| {
                        format!("`fold`: the body produced no `{}`", sub.output.0)
                    })?;
            }
            Ok(with_batch(acc, batch))
        }
        "sort_by" => {
            // A stable sort on a key the body computes for each element: the
            // list keeps its own order wherever two keys are equal.
            let mut keyed: Vec<(Value, Value)> = Vec::with_capacity(xs.len());
            for (at, item) in xs.iter().enumerate() {
                let mut seed = BTreeMap::new();
                seed.insert(sub.inputs[0].clone(), item.clone());
                for (slot, v) in &extras {
                    seed.insert(slot.clone(), v.clone());
                }
                let run = take_element(sub, &seed, op, at, methods, &mut batch)?;
                let k =
                    run.values.get(&sub.output).cloned().ok_or_else(|| {
                        format!("`sort_by`: the body produced no `{}`", sub.output.0)
                    })?;
                keyed.push((k, item.clone()));
            }
            let mut ints = true;
            let mut texts = true;
            for (k, _) in &keyed {
                match k {
                    Value::Int(_) => texts = false,
                    Value::Text(_) => ints = false,
                    other => {
                        return Err(format!(
                            "`sort_by` wants an Int or a Text key, got {}",
                            type_of(other).name()
                        ));
                    }
                }
            }
            if !ints && !texts {
                return Err(
                    "`sort_by` keys mix Int and Text: a list cannot be ordered two ways"
                        .to_string(),
                );
            }
            keyed.sort_by(|a, b| match (&a.0, &b.0) {
                (Value::Int(x), Value::Int(y)) => x.cmp(y),
                (Value::Text(x), Value::Text(y)) => x.cmp(y),
                _ => std::cmp::Ordering::Equal,
            });
            Ok(with_batch(
                Value::List(keyed.into_iter().map(|(_, v)| v).collect()),
                batch,
            ))
        }
        "group_by" => {
            // Groups in the order their key first showed up, items in the
            // order they came: a policy wants its own order back, not a
            // dictionary's.
            let mut groups: Vec<(Value, Vec<Value>)> = Vec::new();
            for (at, item) in xs.iter().enumerate() {
                let mut seed = BTreeMap::new();
                seed.insert(sub.inputs[0].clone(), item.clone());
                for (slot, v) in &extras {
                    seed.insert(slot.clone(), v.clone());
                }
                let run = take_element(sub, &seed, op, at, methods, &mut batch)?;
                let k = run.values.get(&sub.output).cloned().ok_or_else(|| {
                    format!("`group_by`: the body produced no `{}`", sub.output.0)
                })?;
                match k {
                    Value::Int(_) | Value::Text(_) => {}
                    other => {
                        return Err(format!(
                            "`group_by` wants an Int or a Text key, got {}",
                            type_of(&other).name()
                        ));
                    }
                }
                match groups.iter_mut().find(|(seen, _)| *seen == k) {
                    Some((_, items)) => items.push(item.clone()),
                    None => groups.push((k, vec![item.clone()])),
                }
            }
            let out = groups
                .into_iter()
                .map(|(k, items)| {
                    let mut g: BTreeMap<String, Value> = BTreeMap::new();
                    g.insert("key".to_string(), k);
                    g.insert("items".to_string(), Value::List(items));
                    Value::Record(g)
                })
                .collect();
            Ok(with_batch(Value::List(out), batch))
        }
        "filter" | "any" | "all" => {
            let mut kept = Vec::new();
            let mut any_hit = false;
            let mut all_hit = true;
            for (at, item) in xs.iter().enumerate() {
                let mut seed = BTreeMap::new();
                seed.insert(sub.inputs[0].clone(), item.clone());
                for (slot, v) in &extras {
                    seed.insert(slot.clone(), v.clone());
                }
                let run = take_element(sub, &seed, op, at, methods, &mut batch)?;
                let v =
                    run.values.get(&sub.output).cloned().ok_or_else(|| {
                        format!("`{op}`: the body produced no `{}`", sub.output.0)
                    })?;
                let hit = match v {
                    Value::Bool(b) => b,
                    other => {
                        return Err(format!(
                            "`{op}` wants a Bool from the body, got {}",
                            type_of(&other).name()
                        ));
                    }
                };
                if hit {
                    any_hit = true;
                    kept.push(item.clone());
                } else {
                    all_hit = false;
                }
            }
            match op {
                "filter" => Ok(with_batch(Value::List(kept), batch)),
                "any" => Ok(with_batch(Value::Bool(any_hit), batch)),
                _ => Ok(with_batch(Value::Bool(all_hit), batch)),
            }
        }
        other => Err(format!("`{other}` does not run a def per element")),
    }
}

/// Record that a node has used the values on these input slots: anything
/// arriving afterwards is a new turn rather than an overwrite.
fn mark_consumed(
    node: &str,
    ports: &[String],
    stamps: &BTreeMap<(String, String), u64>,
    consumed: &mut BTreeMap<(String, String), u64>,
) {
    for p in ports {
        let slot = (node.to_string(), p.clone());
        if let Some(s) = stamps.get(&slot) {
            consumed.insert(slot, *s);
        }
    }
}

/// After a node fires, whatever arrived while it was waiting moves into the
/// slot it just consumed — one arrival per turn, in the order it landed.
fn promote(
    node: &str,
    values: &mut BTreeMap<(String, String), Value>,
    stamps: &mut BTreeMap<(String, String), u64>,
    backlog: &mut BTreeMap<(String, String), VecDeque<Value>>,
) {
    for ((n, p), q) in backlog.iter_mut() {
        if n == node
            && let Some(v) = q.pop_front()
        {
            let slot = (n.clone(), p.clone());
            values.insert(slot.clone(), v);
            *stamps.entry(slot).or_insert(0) += 1;
        }
    }
}

/// Hand a value to every edge leaving `src` that its guard lets through.
///
/// A port takes any number of in-edges. When a value lands on a slot whose
/// value the node has not used yet, it waits in the backlog instead of
/// overwriting it, so every arrival gets its own turn.
/// Which arms a value takes. `None` means the question is not answerable yet:
/// at least one arm's condition reads a value that has not arrived, and a port
/// with any guard is one decision — so no arm can be chosen until all of them
/// can be.
fn choose_arms(
    g: &Graph,
    src: &(String, String),
    values: &BTreeMap<(String, String), Value>,
) -> Result<Option<Vec<usize>>, String> {
    let ids: Vec<usize> = g
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| &e.from == src)
        .map(|(i, _)| i)
        .collect();
    if ids.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let exclusive = ids
        .iter()
        .any(|i| matches!(g.edges[*i].guard, Guard::When(_) | Guard::Fallback));
    if !exclusive {
        return Ok(Some(ids));
    }
    let mut chosen: Vec<usize> = Vec::new();
    for i in &ids {
        if let Guard::When(expr) = &g.edges[*i].guard {
            // A condition is read here, so this is where its arithmetic can
            // fail — and the failure has to say which node and which line,
            // like every other run-time failure.
            let at = g.edges[*i].line;
            let Some(v) = eval(g, expr, &src.0, values).map_err(|e| placed(&src.0, at, &e))? else {
                return Ok(None);
            };
            if truthy(&v).map_err(|e| placed(&src.0, at, &e))? {
                chosen.push(*i);
                break;
            }
        }
    }
    if chosen.is_empty()
        && let Some(i) = ids
            .iter()
            .find(|i| matches!(g.edges[**i].guard, Guard::Fallback))
    {
        chosen.push(*i);
    }
    Ok(Some(chosen))
}

#[allow(clippy::too_many_arguments)]
fn deliver_chosen(
    g: &Graph,
    chosen: &[usize],
    v: &Value,
    values: &mut BTreeMap<(String, String), Value>,
    stamps: &mut BTreeMap<(String, String), u64>,
    backlog: &mut BTreeMap<(String, String), VecDeque<Value>>,
    consumed: &BTreeMap<(String, String), u64>,
    limits: &Limits,
) -> Result<(), String> {
    for i in chosen {
        let edge = &g.edges[*i];
        let slot = edge.to.clone();
        let used =
            consumed.get(&slot).copied().unwrap_or(0) == stamps.get(&slot).copied().unwrap_or(0);
        if values.contains_key(&slot) && !used {
            let limit = backlog_limit(g, &slot, limits);
            let q = backlog.entry(slot.clone()).or_default();
            if let Some(limit) = limit.filter(|l| q.len() >= *l) {
                return Err(format!(
                    "`{}.{}` already holds {} values its node has not used (limit {limit}): the producer runs ahead of its consumer",
                    slot.0,
                    slot.1,
                    q.len()
                ));
            }
            q.push_back(v.clone());
        } else {
            values.insert(slot.clone(), v.clone());
            *stamps.entry(slot).or_insert(0) += 1;
        }
    }
    Ok(())
}

/// Retry every arrival whose guard had no answer. A value parks on its edge and
/// is retried whenever anything new lands anywhere in this frame — that is what
/// makes "the condition may read another node" cost nothing in the journal: the
/// decision is a function of the values present, and replay reproduces them in
/// the same order.
fn resolve_parked(f: &mut Frame, limits: &Limits) -> Result<(), String> {
    if f.parked.is_empty() {
        return Ok(());
    }
    let parked = std::mem::take(&mut f.parked);
    for (src, v) in parked {
        match choose_arms(&f.g, &src, &f.values)? {
            Some(chosen) => {
                deliver_chosen(
                    &f.g,
                    &chosen,
                    &v,
                    &mut f.values,
                    &mut f.stamps,
                    &mut f.backlog,
                    &f.consumed,
                    limits,
                )?;
            }
            None => f.parked.push((src, v)),
        }
    }
    Ok(())
}

/// A slot's bound. A `collect` that declares it wants more than the default is
/// waiting on purpose, not falling behind, so its own `n` raises the ceiling.
fn backlog_limit(g: &Graph, slot: &(String, String), limits: &Limits) -> Option<usize> {
    // No limit asked for, none given: a run that grows a queue forever is the
    // caller's to stop, and a `collect` with an `n` asks for a different thing —
    // how many values it means to gather, not how many it will hold.
    let asked = limits.backlog?;
    let Some(node) = g.node(&slot.0) else {
        return Some(asked);
    };
    if node.op != "collect" {
        return Some(asked);
    }
    match node.args.get("n") {
        Some(Arg::Lit(Value::Int(n))) if *n > 0 => Some((*n as usize).max(asked)),
        _ => Some(asked),
    }
}

/// Where a run-time failure happened: the node's name and the line it is
/// written on, which is what a reader has to grep for. A node made by the
/// parser always has a line; one built by hand in a test may not, and a
/// fabricated line number is worse than none.
fn placed(name: &str, line: usize, e: &str) -> String {
    if line == 0 {
        format!("`{name}`: {e}")
    } else {
        format!("`{name}` (line {line}): {e}")
    }
}

/// Answer a condition, or say it cannot be answered yet. A name is a port of
/// the node the arrow leaves, or a node of the graph — the second is what lets
/// an edge wait on another node's value, and it is why this returns `Option`:
/// that node may not have produced one.
fn eval(
    g: &Graph,
    e: &Expr,
    src: &str,
    values: &BTreeMap<(String, String), Value>,
) -> Result<Option<Value>, String> {
    match e {
        Expr::Lit(v) => Ok(Some(v.clone())),
        Expr::Local(name) => {
            if let Some(v) = values.get(&(src.to_string(), name.clone())) {
                return Ok(Some(v.clone()));
            }
            match g.node(name) {
                Some(n) => Ok(values.get(&(name.clone(), n.out_port.clone())).cloned()),
                None => Err(format!(
                    "`{name}` is neither a port of `{src}` nor a node of this graph: a condition reads a port of the node the arrow leaves, or another node by name"
                )),
            }
        }
        Expr::Not(x) => match eval(g, x, src, values)? {
            Some(v) => Ok(Some(Value::Bool(!truthy(&v)?))),
            None => Ok(None),
        },
        Expr::Variant(name) => Err(format!(
            "`{name}` is a variant name: it only reads on the right of `|=`, where the left side says which sum it belongs to"
        )),
        Expr::Bin(BinOp::IsVariant, a, b) => {
            let Some(a) = eval(g, a, src, values)? else {
                return Ok(None);
            };
            let Expr::Variant(want) = &**b else {
                return Err("`|=` wants a variant name on its right".to_string());
            };
            match a {
                Value::Variant { tag, .. } => Ok(Some(Value::Bool(&tag == want))),
                other => Err(format!(
                    "`|=` tests a sum, got {}: `{want}` is a case of a declared `enum`",
                    type_of(&other).name()
                )),
            }
        }
        Expr::Bin(op, a, b) => {
            let (Some(a), Some(b)) = (eval(g, a, src, values)?, eval(g, b, src, values)?) else {
                return Ok(None);
            };
            Ok(Some(bin(*op, &a, &b)?))
        }
    }
}

fn truthy(v: &Value) -> Result<bool, String> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => Err(format!(
            "a condition must be Bool, got {}",
            type_of(other).name()
        )),
    }
}

fn bin(op: BinOp, a: &Value, b: &Value) -> Result<Value, String> {
    use BinOp::*;
    match (op, a, b) {
        (Add, Value::Int(x), Value::Int(y)) => x
            .checked_add(*y)
            .map(Value::Int)
            .ok_or_else(|| format!("`+` overflows: {x} + {y}")),
        (Sub, Value::Int(x), Value::Int(y)) => x
            .checked_sub(*y)
            .map(Value::Int)
            .ok_or_else(|| format!("`-` overflows: {x} - {y}")),
        (Mul, Value::Int(x), Value::Int(y)) => x
            .checked_mul(*y)
            .map(Value::Int)
            .ok_or_else(|| format!("`*` overflows: {x} * {y}")),
        (Div, Value::Int(_), Value::Int(0)) => Err("division by zero".to_string()),
        (Div, Value::Int(x), Value::Int(y)) => x
            .checked_div(*y)
            .map(Value::Int)
            .ok_or_else(|| format!("`/` overflows: {x} / {y}")),
        (Eq, x, y) => Ok(Value::Bool(x == y)),
        (Ne, x, y) => Ok(Value::Bool(x != y)),
        (Lt, Value::Int(x), Value::Int(y)) => Ok(Value::Bool(x < y)),
        (Le, Value::Int(x), Value::Int(y)) => Ok(Value::Bool(x <= y)),
        (Gt, Value::Int(x), Value::Int(y)) => Ok(Value::Bool(x > y)),
        (Ge, Value::Int(x), Value::Int(y)) => Ok(Value::Bool(x >= y)),
        (Lt, Value::Text(x), Value::Text(y)) => Ok(Value::Bool(x < y)),
        (Le, Value::Text(x), Value::Text(y)) => Ok(Value::Bool(x <= y)),
        (Gt, Value::Text(x), Value::Text(y)) => Ok(Value::Bool(x > y)),
        (Ge, Value::Text(x), Value::Text(y)) => Ok(Value::Bool(x >= y)),
        (And, Value::Bool(x), Value::Bool(y)) => Ok(Value::Bool(*x && *y)),
        (Or, Value::Bool(x), Value::Bool(y)) => Ok(Value::Bool(*x || *y)),
        // The types were not known when the guard was read — that is the only
        // way to get here — so the sentence is the one the reading would have
        // used, built in one place. `+` on two texts used to concatenate here
        // while the same guard over a known Text was refused on its line.
        _ => Err(op.sides_error(&type_of(a).name(), &type_of(b).name())),
    }
}
