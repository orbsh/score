//! Parser: line-grouped tokens into a graph.
//!
//! The chain state is `(head, current)`: a line starting with `->` continues `current`,
//! `-->` and `-[expr]->` restart from `head`.
//!
//! `def` bodies are parsed into their own graph and inlined at the call site, so the
//! graph that leaves this module has no subgraphs in it.

use std::collections::{BTreeMap, BTreeSet};

use score_core::ast::{
    Arg, Attrs, BinOp, Body, Ctor, Edge, Expr, Graph, Guard, Node, Signature, SubGraph,
};
use crate::lexer::{Tok, lex, spelled};
use score_core::ops;
use score_core::ops::Sig;
use score_core::types::known_ty;
use score_core::value::{Ty, Value, accepts, type_of};

/// What a def promises. Its body lives in `Graph.defs`, once, shared by every
/// call — a call is a node, not an expansion.
struct Def {
    params: Vec<(String, Ty)>,
    outs: Vec<(String, Ty)>,
}

/// Read a program.
///
/// The parser does not decide whether a name exists. An operator is a method and
/// a method is a name in some layer of the run's table, so the text is read the
/// same way either way: the step's ports are the ones it names, and whether
/// anything answers it is the run's question, asked at the firing.
pub fn parse(src: &str) -> Result<Graph, String> {
    // A byte order mark is the file's encoding, not its text: an editor on
    // another platform writes one, and reading it as a name is not a mistake
    // the program made.
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let toks = lex(src)?;
    let mut lines: Vec<Vec<Tok>> = Vec::new();
    // The line each group came from, in the file's own numbering. A program is
    // read line by line, but blank and comment-only lines carry no token and
    // are dropped, so counting groups would lie about where an error is.
    let mut where_: Vec<usize> = Vec::new();
    let mut cur: Vec<Tok> = Vec::new();
    let mut cur_line = 0usize;
    for (line, tok) in toks {
        if cur_line != 0 && line != cur_line && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            where_.push(cur_line);
        }
        cur_line = line;
        cur.push(tok);
    }
    if !cur.is_empty() {
        lines.push(cur);
        where_.push(cur_line);
    }

    let mut decls = Decls::default();
    read_declarations(&lines, &where_, &mut decls);
    // The defs the pre-read put in: the line that declares one fills in the
    // body rather than reporting a second declaration.
    decls.pre = decls.defs.keys().cloned().collect();
    let mut consts: BTreeMap<String, Value> = BTreeMap::new();
    let mut g = parse_lines(
        &lines,
        &where_,
        &mut decls,
        &mut consts,
        None,
        &BTreeMap::new(),
        None,
    )?;
    g.consts = consts;
    debug_assert_eq!(g.ctors, decls.ctors);
    debug_assert_eq!(g.structs, decls.structs);
    g.decl_attrs = decls.attrs;
    g.sigs = decls
        .defs
        .iter()
        .map(|(name, d)| (name.clone(), (d.params.clone(), d.outs.clone())))
        .collect();
    // Now that every body is in `g.defs`, the clones that were waiting for one
    // can be built — with the whole table in hand, which is also the table a
    // clone inside a body wants.
    resolve_pending(&mut g, decls.pending_subs)?;
    // What the checker worked out goes on the graph, so the listing shows the
    // same types the checks used.
    score_core::types::record_derived(&mut g);
    Ok(g)
}

/// Build the `map` bodies that named a def written below them,
/// and put each clone on the node that asked for it: in the program, or in the
/// body the node belongs to.
///
/// A clone copies a body, so the body has to be finished before it is copied —
/// including the copies it wants itself. The jobs go in rounds: one whose body
/// still has a copy waiting is left for the next round. What no round can
/// finish is a body that wants a copy of itself, and that is refused here
/// rather than run as an empty clone.
fn resolve_pending(g: &mut Graph, jobs: Vec<PendingSub>) -> Result<(), String> {
    let mut waiting = jobs;
    loop {
        let unfinished: BTreeSet<String> = waiting.iter().filter_map(|j| j.owner.clone()).collect();
        let (ready, rest): (Vec<PendingSub>, Vec<PendingSub>) = waiting
            .into_iter()
            .partition(|j| !unfinished.contains(&j.def));
        if ready.is_empty() {
            waiting = rest;
            break;
        }
        for job in ready {
            let body = g.defs.get(&job.def).ok_or_else(|| {
                format!(
                    "`{}` names `{}` as a def, but that name has no body",
                    job.op, job.def
                )
            })?;
            let sub = subgraph_from(body, &g.defs, &g.sigs, &job.prefix, &job.op, &job.def)?;
            let graph = match &job.owner {
                None => &mut *g,
                Some(owner) => {
                    let body = g
                        .defs
                        .get_mut(owner)
                        .ok_or_else(|| format!("`{}` names a body that is not there", job.op))?;
                    // A body's graph is shared with every frame that runs it;
                    // at parse time nothing else holds it yet, so this is a
                    // borrow, not a copy.
                    std::sync::Arc::make_mut(&mut body.graph)
                }
            };
            let node = graph
                .nodes
                .iter_mut()
                .find(|n| n.name == job.node)
                .ok_or_else(|| format!("`{}` is not a node of `{}`", job.node, job.prefix))?;
            node.args.insert(job.port, Arg::Sub(Box::new(sub)));
        }
        waiting = rest;
    }
    if let Some(job) = waiting.first() {
        return Err(format!(
            "`{}` in `{}` copies `{}`, and `{}` is a body that asks for a copy of itself: a container copies its body, so that has no bottom",
            job.op, job.prefix, job.def, job.def
        ));
    }
    Ok(())
}

/// Names a program declares before its graph: subgraphs, sum constructors and
/// structs. All three are visible inside a `def` body, so they travel together.
#[derive(Default)]
struct Decls {
    defs: BTreeMap<String, Def>,
    /// Every `def` in the file, by the line it is written on — headers read off
    /// the whole file before a line is walked, and used for one thing only: an
    /// error about a name that is a def declared further down can say so
    /// instead of denying the def exists.
    ahead: BTreeMap<String, usize>,
    /// The defs whose header the pre-read put in `defs`, so the line that
    /// declares one fills in the body instead of reporting it as a second
    /// declaration.
    pre: BTreeSet<String>,
    /// Where each `const` and each step is written. A value has to be above the
    /// line that reads it — that is the one ordering rule left — so a name that
    /// is read too early can say where its line is instead of being reported as
    /// a name that does not exist.
    const_lines: BTreeMap<String, usize>,
    /// Where each step is written and which scope it is written in: `None` for the
    /// program, `Some(def)` for a def's body. Both halves matter — a name read too
    /// early has to be moved up, while a name from another scope can never be read
    /// here at all, and the two used to come back with the same sentence.
    steps: BTreeMap<String, (usize, Option<String>)>,
    /// The program's entry: its name and the line it is declared on. A body does
    /// not see it — a body reads its parameters — and that used to be found by
    /// validation, which could only say the node was unknown.
    entry: Option<(String, usize)>,
    /// A `map` body whose def is written below the line that
    /// names it. The body is cloned as the line is read, and a clone needs the
    /// body, so the job waits until the file has been read and every body is
    /// there. `owner` is the def body the node lives in; `None` is the program.
    pending_subs: Vec<PendingSub>,
    ctors: BTreeMap<String, Ctor>,
    structs: BTreeMap<String, Vec<(String, Ty)>>,
    attrs: BTreeMap<String, Attrs>,
}

struct PendingSub {
    owner: Option<String>,
    node: String,
    port: String,
    prefix: String,
    op: String,
    def: String,
}

/// `@doc("…")` / `@tag(x)` written in front of an element. An attribute is a
/// compile-time tag: it never becomes a value and never changes what a run
/// does, so it stays out of the fingerprint.
fn parse_attrs(toks: &[Tok]) -> Result<(Attrs, usize), String> {
    let mut out = BTreeMap::new();
    let mut i = 0usize;
    while matches!(toks.get(i), Some(Tok::At)) {
        i += 1;
        let name = match toks.get(i) {
            Some(Tok::Ident(n)) => n.clone(),
            other => return Err(format!("`@` needs a name, got {}", spelled(other))),
        };
        i += 1;
        let mut value = None;
        if matches!(toks.get(i), Some(Tok::LParen)) {
            i += 1;
            match toks.get(i) {
                Some(Tok::Str(s)) => {
                    value = Some(s.clone());
                    i += 1;
                }
                Some(Tok::Ident(s)) if s != "true" && s != "false" => {
                    value = Some(s.clone());
                    i += 1;
                }
                Some(Tok::RParen) => {}
                other => {
                    return Err(format!("`@{name}` takes one value, got {}", spelled(other)));
                }
            }
            if !matches!(toks.get(i), Some(Tok::RParen)) {
                return Err(format!("`@{name}` takes one value"));
            }
            i += 1;
        }
        if !matches!(name.as_str(), "doc" | "tag") {
            return Err(format!(
                "unknown attribute `@{name}`; known attributes are `@doc` and `@tag`"
            ));
        }
        if out.contains_key(&name) {
            return Err(format!("`@{name}` is given twice on one element"));
        }
        out.insert(name, value);
    }
    Ok((out, i))
}

/// Two attributes of one name on one element: the second used to replace the
/// first without a word, so a `@doc` written twice kept whichever came last.
fn merge_attrs(into: &mut Attrs, from: Attrs) -> Result<(), String> {
    for (name, value) in from {
        if into.contains_key(&name) {
            return Err(format!("`@{name}` is given twice on one element"));
        }
        into.insert(name, value);
    }
    Ok(())
}

/// The `def` headers of a whole file, by name: (line). Only names and lines are
/// read here — a malformed header is left for the pass that parses it, so this
/// can never turn a good program into a bad one.
/// Read the declarations of the whole file before any line is walked: the def
/// headers (so a call may name a def written below it), the structs and the
/// sums (so a value may be built from a type written below it), and the line
/// each of them sits on. Bodies are not read here — a body belongs to the line
/// that declares it — and neither are `const`s, which are values.
fn read_declarations(lines: &[Vec<Tok>], where_: &[usize], decls: &mut Decls) {
    let mut depth = 0usize;
    // Which def's body these lines belong to, and the header whose `{` has not
    // been read yet. A step's name is only readable in its own scope, so the
    // scope travels with the line it is written on.
    let mut body_of: Option<String> = None;
    let mut opening: Option<String> = None;
    for (i, line) in lines.iter().enumerate() {
        if depth == 0 {
            match line.first() {
                Some(Tok::Def) => {
                    if let Some(Tok::Ident(name)) = line.get(1) {
                        decls.ahead.entry(name.clone()).or_insert(where_[i]);
                        opening = Some(name.clone());
                    }
                    // A header that does not read is left to the line that
                    // declares it: that pass knows which line to blame and what
                    // else is wrong.
                    if let Ok((name, params, outs)) = parse_def_header(&line[1..]) {
                        decls.defs.entry(name).or_insert(Def { params, outs });
                    }
                }
                // A type written below the value built from it. A declaration
                // that does not read is the declaring line's business.
                Some(Tok::Ident(word)) if word == "struct" => {
                    if let Ok((name, fields, _)) = read_struct(lines, i) {
                        decls.structs.entry(name).or_insert(fields);
                    }
                }
                Some(Tok::Ident(word)) if word == "enum" => {
                    if let Ok((name, variants, _)) = read_enum(lines, i) {
                        for (tag, fields) in variants {
                            decls.ctors.entry(tag).or_insert(Ctor {
                                sum: name.clone(),
                                fields,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        // `const K = …` and `x = …` are values: where they are is all a reader
        // needs to be told when one is read too early.
        match (line.first(), line.get(1)) {
            (Some(Tok::Const), Some(Tok::Ident(n))) => {
                decls.const_lines.entry(n.clone()).or_insert(where_[i]);
            }
            (Some(Tok::Ident(n)), Some(Tok::Eq)) => {
                decls
                    .steps
                    .entry(n.clone())
                    .or_insert((where_[i], body_of.clone()));
            }
            // The entry is the one node a body cannot see even though it is
            // declared above it.
            (Some(Tok::Input), Some(Tok::Ident(n))) if depth == 0 => {
                decls.entry.get_or_insert((n.clone(), where_[i]));
            }
            _ => {}
        }
        for t in line {
            match t {
                Tok::LBrace => {
                    depth += 1;
                    if depth == 1 && opening.is_some() {
                        body_of = opening.take();
                    }
                }
                Tok::RBrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        body_of = None;
                    }
                }
                _ => {}
            }
        }
    }
}

/// A def is read before it is used: the file is walked front to back, so a call
/// has to sit below the def it names. Saying where the def is written turns a
/// dead end into one line to move.
fn later(defs: &Decls, name: &str) -> String {
    match defs.ahead.get(name) {
        Some(line) => format!(
            " — `{name}` is on line {line}, but that line does not read as a def header; a call needs the parameters from it"
        ),
        None => String::new(),
    }
}

// Eight parameters, and a struct for them would be a second copy of the walk
// that already exists: every caller passes its own state down, and the only
// thing that changes here is one policy flag.
#[allow(clippy::too_many_arguments)]
fn parse_lines(
    lines: &[Vec<Tok>],
    where_: &[usize],
    defs: &mut Decls,
    consts: &mut BTreeMap<String, Value>,
    params: Option<&[(String, Ty)]>,
    outer: &BTreeMap<String, Body>,
    scope: Option<&str>,
) -> Result<Graph, String> {
    // Bodies declared before this scope are visible while it is read: a body
    // is parsed before its own graph inherits `defs`, so without them a body
    // could not name a def declared outside it.
    let mut g = Graph {
        defs: outer.clone(),
        ..Graph::default()
    };
    if let Some(ps) = params {
        for (name, ty) in ps {
            // A parameter is a name in the body's graph, so it is held to the
            // same namespace as everything else: `def f(add: Int)` would give
            // the body two things called `add`, and `add(…)` would reach the
            // operator while `add` alone reads the parameter.
            if let Some(h) = held(&g, defs, consts, name) {
                return Err(taken(name, &h, "a parameter"));
            }
            g.nodes.push(Node {
                name: name.clone(),
                op: "param".to_string(),
                args: BTreeMap::new(),
                out_port: name.clone(),
                line: 0,
            });
            // A parameter's type is the def's declaration. Without it the body
            // would read `Dyn`, and every check on a parameter — including
            // inside the body — would pass.
            g.node_tys.insert(name.clone(), ty.clone());
        }
    }

    let mut head: Option<(String, String)> = None;
    let mut current: Option<(String, String)> = None;
    let mut auto = 0usize;

    let mut pending: Attrs = BTreeMap::new();
    let mut i = 0usize;
    while i < lines.len() {
        // Every error a line can produce is labelled with the line it came
        // from: a program is read line by line, and an error that names no
        // place is a complaint about the whole file.
        let here = where_[i];
        let read = (|| -> Result<(), String> {
            let (line_attrs, off) = parse_attrs(&lines[i])?;
            let line = &lines[i][off..];
            if line.is_empty() {
                // Attributes on a line of their own decorate whatever comes next.
                merge_attrs(&mut pending, line_attrs)?;
                i += 1;
                return Ok(());
            }
            let mut attrs = std::mem::take(&mut pending);
            merge_attrs(&mut attrs, line_attrs)?;
            let first_node = g.nodes.len();
            let first_edge = g.edges.len();
            match line[0].clone() {
                Tok::Const => {
                    let name = match line.get(1) {
                        Some(Tok::Ident(n)) => n.clone(),
                        _ => return Err("`const` needs a name".to_string()),
                    };
                    if !matches!(line.get(2), Some(Tok::Eq)) {
                        return Err(format!("`const {name}` needs `=`"));
                    }
                    // A const may hold a negative number or a number whose
                    // digits alone are one past `i64::MAX`; both need the sign
                    // joined, which is what `literal_at` does.
                    let value = if matches!(
                        line.get(3),
                        Some(Tok::LBracket)
                            | Some(Tok::LBrace)
                            | Some(Tok::Minus)
                            | Some(Tok::IntOutOfRange(_))
                    ) {
                        let (v, next) = literal_at(line, 3, consts)?;
                        if next != line.len() {
                            return Err(format!("`const {name}` takes one value"));
                        }
                        v
                    } else {
                        literal(line.get(3))
                            .ok_or_else(|| format!("`const {name}` needs a literal"))?
                    };
                    if consts.contains_key(&name) {
                        return Err(format!("`const {name}` is declared twice"));
                    }
                    if let Some(h) = held(&g, defs, consts, &name) {
                        return Err(taken(&name, &h, "a const"));
                    }
                    consts.insert(name, value);
                }
                // `input total: Int` declares this program's entry: one value, of a
                // declared type, that the run supplies.
                // The node exists so edges can leave it, but nothing makes it: its
                // value is what the run was given, so a run without it is refused
                // rather than run on a guess.
                Tok::Input => {
                    if params.is_some() {
                        return Err("a def body cannot declare an `input`".to_string());
                    }
                    if g.nodes.iter().any(|n| n.op == "input") {
                        return Err(
                            "this program already declares an input; a program has one entry"
                                .to_string(),
                        );
                    }
                    let name = match line.get(1) {
                        Some(Tok::Ident(n)) => n.clone(),
                        _ => return Err("`input` needs a name".to_string()),
                    };
                    if let Some(h) = held(&g, defs, consts, &name) {
                        return Err(taken(&name, &h, "the entry"));
                    }
                    if !matches!(line.get(2), Some(Tok::Colon)) {
                        return Err(format!("`input {name}` needs `: Type`"));
                    }
                    let (ty, next) = parse_ty(line, 3)?;
                    if next != line.len() {
                        return Err(format!(
                            "`input {name}`: unexpected {}",
                            spelled(line.get(next))
                        ));
                    }
                    g.node_tys.insert(name.clone(), ty);
                    g.nodes.push(Node {
                        name,
                        op: "input".to_string(),
                        args: BTreeMap::new(),
                        out_port: "out".to_string(),
                        line: 0,
                    });
                }
                Tok::Def => {
                    if params.is_some() {
                        return Err("a `def` cannot be nested".to_string());
                    }
                    let (name, def_params, def_outs) = parse_def_header(&line[1..])?;
                    // Two declarations of one name, or a def wearing a step's
                    // name, makes every use of that name a guess — and the
                    // second declaration used to win without a word.
                    // The pre-read put this name's signature in, so the check
                    // for a second declaration is whether the pre-read is still
                    // holding it.
                    if defs.defs.contains_key(&name) && !defs.pre.remove(&name) {
                        return Err(format!("`def {name}` is declared twice"));
                    }
                    // The pre-read put this def's own signature in `defs`, so a hit there is
                    // this line, not a collision.
                    if let Some(h) =
                        held(&g, defs, consts, &name).filter(|h| !matches!(h, Held::Def))
                    {
                        return Err(taken(&name, &h, "a def"));
                    }
                    // The signature goes in before the body is read: a body may
                    // call its own def, and that is the whole point of a call node.
                    defs.defs.insert(
                        name.clone(),
                        Def {
                            params: def_params.clone(),
                            outs: def_outs.clone(),
                        },
                    );
                    g.sigs
                        .insert(name.clone(), (def_params.clone(), def_outs.clone()));
                    let mut j = i + 1;
                    while j < lines.len() && !(lines[j].len() == 1 && lines[j][0] == Tok::RBrace) {
                        j += 1;
                    }
                    if j == lines.len() {
                        return Err(format!("`def {name}` has no closing `}}`"));
                    }
                    let mark = defs.pending_subs.len();
                    let body = parse_lines(
                        &lines[i + 1..j],
                        &where_[i + 1..j],
                        defs,
                        consts,
                        Some(&def_params),
                        &g.defs,
                        Some(name.as_str()),
                    )?;
                    // Every deferred clone made while that body was read lives
                    // in that body's graph, so it is the owner of them all.
                    for job in &mut defs.pending_subs[mark..] {
                        job.owner = Some(name.clone());
                    }
                    let decorated = std::mem::take(&mut attrs);
                    if !decorated.is_empty() {
                        defs.attrs.insert(name.clone(), decorated);
                    }
                    let outs = def_outs
                        .iter()
                        .map(|(o, _)| {
                            let slot = body
                                .node(o)
                                .map(|n| (n.name.clone(), n.out_port.clone()))
                                .ok_or_else(|| {
                                format!("`def {name}` never binds its output `{o}`")
                            })?;
                            Ok((o.clone(), slot))
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    let mut graph = body;
                    // A parameter is written in the header, not the body, so a
                    // complaint about one points at the `def` line.
                    for n in &mut graph.nodes {
                        if n.line == 0 {
                            n.line = here;
                        }
                    }
                    // A body resolves calls by name at run time, so it carries the
                    // signatures and bodies visible where it was written.
                    graph.sigs = g.sigs.clone();
                    graph.defs = g.defs.clone();
                    // The body names the types the program declared, so it carries
                    // them too: a parameter typed `Line` is a real type here, not
                    // a name validate has to guess about.
                    graph.ctors = g.ctors.clone();
                    graph.structs = g.structs.clone();
                    let body = Body {
                        params: def_params
                            .iter()
                            .map(|(p, _)| (p.clone(), p.clone()))
                            .collect(),
                        outs,
                        graph: std::sync::Arc::new(graph),
                    };
                    // A call is a node like any other, so its signature has to be
                    // readable while the rest of the program is still being parsed.
                    g.defs.insert(name, body);
                    i = j;
                }
                Tok::LBrace | Tok::RBrace => {
                    return Err("unexpected brace at the top level".to_string());
                }
                Tok::Arrow | Tok::Branch | Tok::CondOpen => {
                    apply_arrow(
                        &mut g,
                        line,
                        &head,
                        &mut current,
                        &mut Walk {
                            consts,
                            defs,
                            auto: &mut auto,
                            scope,
                        },
                    )?;
                }
                Tok::Ident(word) if word == "enum" => {
                    let name = match line.get(1) {
                        Some(Tok::Ident(n)) => n.clone(),
                        _ => return Err("`enum` needs a name".to_string()),
                    };
                    if !matches!(line.get(2), Some(Tok::LBrace)) {
                        return Err(format!("`enum {name}` needs `{{`"));
                    }
                    if let Some(h) = held(&g, defs, consts, &name) {
                        return Err(taken(&name, &h, "an enum"));
                    }
                    let (_, variants, j) = read_enum(lines, i)?;
                    for (tag, fields) in variants {
                        let ctor = Ctor {
                            sum: name.clone(),
                            fields,
                        };
                        // The graph owns the declarations from the moment they are
                        // read: both passes read types through `types::known_ty`,
                        // which asks the graph, not the parser's own tables.
                        if let Some(same) = g.ctors.get(&tag) {
                            return Err(format!("`{tag}` is already a variant of `{}`", same.sum));
                        }
                        if let Some(h) = held(&g, defs, consts, &tag) {
                            return Err(taken(&tag, &h, "a variant"));
                        }
                        g.ctors.insert(tag.clone(), ctor.clone());
                        defs.ctors.insert(tag, ctor);
                    }
                    let decorated = std::mem::take(&mut attrs);
                    if !decorated.is_empty() {
                        defs.attrs.insert(name, decorated);
                    }
                    i = j;
                }
                Tok::Ident(word) if word == "struct" => {
                    let name = match line.get(1) {
                        Some(Tok::Ident(n)) => n.clone(),
                        _ => return Err("`struct` needs a name".to_string()),
                    };
                    if !matches!(line.get(2), Some(Tok::LBrace)) {
                        return Err(format!("`struct {name}` needs `{{`"));
                    }
                    let (_, fields, j) = read_struct(lines, i)?;
                    if g.structs.contains_key(&name) {
                        return Err(format!("`struct {name}` is declared twice"));
                    }
                    if let Some(h) = held(&g, defs, consts, &name) {
                        return Err(taken(&name, &h, "a struct"));
                    }
                    g.structs.insert(name.clone(), fields.clone());
                    defs.structs.insert(name.clone(), fields);
                    let decorated = std::mem::take(&mut attrs);
                    if !decorated.is_empty() {
                        defs.attrs.insert(name, decorated);
                    }
                    i = j;
                }
                Tok::Ident(name) => match line.get(1) {
                    Some(Tok::Eq) => {
                        // `b = a` reads as "another name for a", which this
                        // language does not have — and it used to be accepted
                        // and dropped, so the program quietly lost the line and
                        // complained later about a node nobody could see. An
                        // alias is a name for a wire; a step is what the
                        // journal, the renderer and a resume can key on.
                        if let Some(target) = alias_target(&line[2..]) {
                            return Err(format!(
                                "`{name} = {target}` names a value without making a step, and a name here is a step: write `{name} = id(v: {target})`"
                            ));
                        }
                        let (step, used) = parse_step(
                            &mut g,
                            &line[2..],
                            &mut Walk {
                                consts,
                                defs,
                                auto: &mut auto,
                                scope,
                            },
                            Some(name.clone()),
                            None,
                        )?;
                        if used != line[2..].len() {
                            // `w = a -> f` reads as "assign the chain", which the
                            // grammar does not have: an assignment is one call,
                            // and a chain is a line of its own.
                            if matches!(
                                line.get(2 + used),
                                Some(Tok::Arrow) | Some(Tok::Branch) | Some(Tok::CondOpen)
                            ) {
                                return Err(format!(
                                    "`{name} = ` takes one call, not a chain: assign the first step (`{name} = …`) and give the chain a line of its own"
                                ));
                            }
                            return Err(format!("trailing tokens after the call to `{name}`"));
                        }
                        head = Some((step.name.clone(), step.out_port.clone()));
                        current = head.clone();
                    }
                    Some(Tok::LParen) | Some(Tok::Lt) => {
                        let (step, used) = parse_step(
                            &mut g,
                            line,
                            &mut Walk {
                                consts,
                                defs,
                                auto: &mut auto,
                                scope,
                            },
                            None,
                            None,
                        )?;
                        if used != line.len() {
                            return Err(format!(
                                "trailing tokens after the call to `{}`",
                                step.name
                            ));
                        }
                        head = Some((step.name.clone(), step.out_port.clone()));
                        current = head.clone();
                    }
                    Some(Tok::Arrow) | Some(Tok::Branch) | Some(Tok::CondOpen) => {
                        let node = g
                            .node(&name)
                            .ok_or_else(|| format!("unknown node `{name}`"))?;
                        let pair = (name.clone(), node.out_port.clone());
                        head = Some(pair.clone());
                        current = Some(pair);
                        apply_arrow(
                            &mut g,
                            &line[1..],
                            &head,
                            &mut current,
                            &mut Walk {
                                consts,
                                defs,
                                auto: &mut auto,
                                scope,
                            },
                        )?;
                    }
                    None => {
                        let node = g
                            .node(&name)
                            .ok_or_else(|| format!("unknown node `{name}`"))?;
                        let pair = (name.clone(), node.out_port.clone());
                        head = Some(pair.clone());
                        current = Some(pair);
                    }
                    other => {
                        return Err(format!(
                            "unexpected token after `{name}`: {}",
                            spelled(other)
                        ));
                    }
                },
                other => {
                    return Err(format!(
                        "unexpected start of line: {}",
                        spelled(Some(&other))
                    ));
                }
            }
            if !attrs.is_empty() {
                if g.nodes.len() == first_node {
                    return Err("an attribute decorated nothing on this line".to_string());
                }
                let target = g.nodes[first_node].name.clone();
                g.node_attrs.insert(target, attrs);
            }
            // Whatever this line built was written here, so an error about it
            // can point at the line rather than at a name the reader has to
            // grep for.
            for n in &mut g.nodes[first_node..] {
                if n.line == 0 {
                    n.line = here;
                }
            }
            for e in &mut g.edges[first_edge..] {
                if e.line == 0 {
                    e.line = here;
                }
            }
            i += 1;
            Ok(())
        })();
        // A body is read by a nested call that already labelled its own lines;
        // labelling again would read "line 2: line 3: ...".
        read.map_err(|e| {
            if e.starts_with("line ") {
                e
            } else {
                format!("line {here}: {e}")
            }
        })?;
    }
    if !pending.is_empty() {
        return Err("an attribute decorated nothing".to_string());
    }
    Ok(g)
}

/// What a step of the walk reads besides its own line: the `const` values, the
/// declarations read so far, the counter unnamed steps take their number from,
/// and the body this line is written in (`None` is the program). They travel
/// together because every step of the walk needs all four, and because the scope
/// is what decides whether a name that is not here is a typo, a line to move, or
/// another scope's business.
struct Walk<'a> {
    consts: &'a BTreeMap<String, Value>,
    defs: &'a mut Decls,
    auto: &'a mut usize,
    scope: Option<&'a str>,
}

fn apply_arrow(
    g: &mut Graph,
    toks: &[Tok],
    head: &Option<(String, String)>,
    current: &mut Option<(String, String)>,
    walk: &mut Walk,
) -> Result<(), String> {
    match toks.first() {
        Some(Tok::Arrow) => {
            let start = current.clone().ok_or("`->` has no path to continue")?;
            *current = Some(run_steps(
                g,
                &toks[1..],
                start,
                walk,
                FirstEdge {
                    guard: Guard::Always,
                },
            )?);
        }
        Some(Tok::Branch) => {
            let start = head.clone().ok_or("`-->` has no head")?;
            *current = Some(run_steps(
                g,
                &toks[1..],
                start,
                walk,
                FirstEdge {
                    guard: Guard::Always,
                },
            )?);
        }
        Some(Tok::CondOpen) => {
            let close = toks
                .iter()
                .position(|t| *t == Tok::CondClose)
                .ok_or("a bracket is not closed with `]->`")?;
            let start = head.clone().ok_or("this edge has no head")?;
            let guard = parse_bracket(&toks[1..close], walk.consts)?;
            *current = Some(run_steps(
                g,
                &toks[close + 1..],
                start,
                walk,
                FirstEdge { guard },
            )?);
        }
        other => return Err(format!("expected an arrow, got {}", spelled(other))),
    }
    Ok(())
}

struct Step {
    name: String,
    out_port: String,
    in_port: Option<String>,
    inlined: bool,
}

/// The brackets after `-` hold a condition: `-[out > 5]->` is an arm and
/// `-[*]->` is the fallback. A back edge is an arm like any other — what makes
/// it a ring is that it closes a cycle, which validate checks.
fn parse_bracket(toks: &[Tok], consts: &BTreeMap<String, Value>) -> Result<Guard, String> {
    if let [Tok::Ident(key), Tok::Colon, ..] = toks
        && key == "budget"
    {
        return Err(
            "`budget` is gone: a ring ends on its condition — write `-[out < 3]->`".to_string(),
        );
    }
    if toks == [Tok::Star] {
        return Ok(Guard::Fallback);
    }
    Ok(Guard::When(parse_expr(toks, consts)?))
}

struct FirstEdge {
    guard: Guard,
}

fn run_steps(
    g: &mut Graph,
    toks: &[Tok],
    start: (String, String),
    walk: &mut Walk,
    first: FirstEdge,
) -> Result<(String, String), String> {
    if toks.is_empty() {
        return Err("an arrow needs a step after it".to_string());
    }
    let mut src = start;
    let mut rest = toks;
    let mut first_step = true;
    loop {
        let (step, used) = parse_step(g, rest, walk, None, Some(&src))?;
        if !step.inlined {
            let in_port = step.in_port.clone().ok_or_else(|| {
                format!(
                    "`{}` needs an explicit entry port: write `<in|out>`",
                    step.name
                )
            })?;
            let guard = if first_step {
                first.guard.clone()
            } else {
                Guard::Always
            };
            g.edges.push(Edge {
                from: src.clone(),
                to: (step.name.clone(), in_port),
                guard,
                line: 0,
            });
        }
        src = (step.name.clone(), step.out_port.clone());
        rest = &rest[used..];
        first_step = false;
        if rest.is_empty() {
            break;
        }
        match rest[0] {
            Tok::Arrow => rest = &rest[1..],
            // `-->` is a line's first token: it forks from the group's head, and
            // a step is not the place to go back to the head from.
            Tok::Branch => {
                return Err(
                    "`-->` begins a line: it goes back to the head of the group, and cannot continue a step — write the fork on its own line"
                        .to_string(),
                );
            }
            ref other => {
                return Err(format!(
                    "unexpected token after a step: {}",
                    spelled(Some(other))
                ));
            }
        }
    }
    Ok(src)
}

/// The name an assignment would alias, when the right-hand side is a name
/// followed by nothing or by a port spec — the shape that used to be dropped.
fn alias_target(toks: &[Tok]) -> Option<String> {
    let name = match toks.first() {
        Some(Tok::Ident(n)) => n.clone(),
        _ => return None,
    };
    match toks.get(1) {
        None => Some(name),
        Some(Tok::Lt) => {
            // `<in|out>` carries no call of its own: skip to after the `>`.
            let close = toks.iter().position(|t| *t == Tok::Gt)?;
            if toks.get(close + 1).is_none() {
                Some(name)
            } else {
                None
            }
        }
        // A call: `b = f(x: 1)`.
        _ => None,
    }
}

/// Where a name already lives. A program's names — an operator's, a step's, a
/// def's, a type's, a variant's, a const's, the entry's — are one namespace, and
/// a declaration that took a name already in it used to be settled by whichever
/// table was read first: the file said two things and the machine picked one
/// without a word. Every declaring line asks this, and says what it hit.
enum Held {
    Operator,
    Step,
    Input,
    Param,
    Def,
    Struct,
    Variant(String),
    Enum,
    Const,
}

impl Held {
    fn words(&self) -> String {
        match self {
            Held::Operator => "an operator".to_string(),
            Held::Step => "a step".to_string(),
            Held::Input => "this program's input".to_string(),
            Held::Param => "a parameter".to_string(),
            Held::Def => "a def".to_string(),
            Held::Struct => "a struct".to_string(),
            Held::Variant(sum) => format!("a variant of `{sum}`"),
            Held::Enum => "an enum".to_string(),
            Held::Const => "a const".to_string(),
        }
    }
}

/// What already holds `name`. A container sits beside the operator table instead of
/// in it, and its name is just as taken; a def's own signature is already in
/// `defs` when its body is read, so that site rules itself out.
fn held(g: &Graph, defs: &Decls, consts: &BTreeMap<String, Value>, name: &str) -> Option<Held> {
    if ops::signature(name).is_some() {
        return Some(Held::Operator);
    }
    if defs.defs.contains_key(name) {
        return Some(Held::Def);
    }
    if g.structs.contains_key(name) {
        return Some(Held::Struct);
    }
    if let Some(ctor) = g.ctors.get(name) {
        return Some(Held::Variant(ctor.sum.clone()));
    }
    if g.ctors.values().any(|c| c.sum == name) {
        return Some(Held::Enum);
    }
    if consts.contains_key(name) {
        return Some(Held::Const);
    }
    match g.node(name) {
        Some(n) if n.op == "input" => Some(Held::Input),
        Some(n) if n.op == "param" => Some(Held::Param),
        Some(_) => Some(Held::Step),
        None => None,
    }
}

/// The def that declares `name` as a parameter, if one does. A parameter is a
/// name inside its own body only, so a name that is not a node here but is
/// somebody's parameter is a scope question rather than an unknown name — and
/// saying so beats the two things that used to happen: validation's `unknown
/// node`, and a container's clone failing with a message about prefixes.
fn param_owner<'a>(decls: &'a Decls, name: &str) -> Option<&'a str> {
    decls
        .defs
        .iter()
        .find(|(_, d)| d.params.iter().any(|(p, _)| p == name))
        .map(|(n, _)| n.as_str())
}

/// The sentence a declaration gets when the name it wants is taken. `kind`
/// carries its own article, because `an enum` is not `a enum`.
fn taken(name: &str, held: &Held, kind: &str) -> String {
    format!(
        "`{name}` is already {}; {kind} cannot take that name",
        held.words()
    )
}

fn parse_step(
    g: &mut Graph,
    toks: &[Tok],
    walk: &mut Walk,
    hint: Option<String>,
    entry: Option<&(String, String)>,
) -> Result<(Step, usize), String> {
    let mut i = 0usize;
    let mut binding = hint;
    if binding.is_none()
        && let (Some(Tok::Ident(n)), Some(Tok::Eq)) = (toks.first(), toks.get(1))
    {
        binding = Some(n.clone());
        i = 2;
    }
    let op = match toks.get(i) {
        Some(Tok::Ident(n)) => n.clone(),
        other => return Err(format!("expected an operator, got {}", spelled(other))),
    };
    i += 1;
    let joined = ops::signature(&op).is_none() && g.node(&op).is_some();
    let name = match binding.take() {
        Some(n) => n,
        // A chain step that names a node already made joins it and makes no
        // node of its own, so it takes no number: `a -> c<v|>` between two
        // unnamed steps used to leave a gap (`print_1`, then `print_3`).
        None if joined => op.clone(),
        None => {
            *walk.auto += 1;
            format!("{op}_{}", *walk.auto)
        }
    };

    let mut spec_in = None;
    let mut spec_out = None;
    if matches!(toks.get(i), Some(Tok::Lt)) {
        i += 1;
        if matches!(toks.get(i), Some(Tok::Pipe)) {
            i += 1;
        } else {
            match toks.get(i) {
                Some(Tok::Ident(n)) => {
                    spec_in = Some(n.clone());
                    i += 1;
                }
                other => return Err(format!("expected an input port, got {}", spelled(other))),
            }
            match toks.get(i) {
                Some(Tok::Pipe) => i += 1,
                other => {
                    return Err(format!(
                        "expected `|` in the port spec, got {}",
                        spelled(other)
                    ));
                }
            }
        }
        if !matches!(toks.get(i), Some(Tok::Gt)) {
            match toks.get(i) {
                Some(Tok::Ident(n)) => {
                    spec_out = Some(n.clone());
                    i += 1;
                }
                other => return Err(format!("expected an output port, got {}", spelled(other))),
            }
        }
        match toks.get(i) {
            Some(Tok::Gt) => i += 1,
            other => {
                return Err(format!(
                    "expected `>` to close the port spec, got {}",
                    spelled(other)
                ));
            }
        }
    }

    let mut args: BTreeMap<String, Arg> = BTreeMap::new();
    if matches!(toks.get(i), Some(Tok::LParen)) {
        i += 1;
        loop {
            if matches!(toks.get(i), Some(Tok::RParen)) {
                i += 1;
                break;
            }
            let port = match toks.get(i) {
                Some(Tok::Ident(n)) => n.clone(),
                other => return Err(format!("expected an argument name, got {}", spelled(other))),
            };
            // A node does not decide whether it runs: the edge that carries its
            // value does. That is one mechanism instead of two, and the waiting
            // happens where the condition is written.
            if port == "when" {
                return Err(
                    "`when` is gone: gate the edge that feeds the node instead — `less -[more]-> rest<n|>`, with `more` a Bool"
                        .to_string(),
                );
            }
            if !matches!(toks.get(i + 1), Some(Tok::Colon)) {
                return Err(format!("expected `:` after `{port}`"));
            }
            i += 2;
            let (arg, next) = arg_value(g, toks, i, walk)?;
            i = next;
            if args.contains_key(&port) {
                return Err(format!("`{port}` is given twice"));
            }
            args.insert(port.clone(), arg);
            match toks.get(i) {
                Some(Tok::Comma) => i += 1,
                Some(Tok::RParen) => {
                    i += 1;
                    break;
                }
                // `print(value: to_text(v: x))` is the shape everyone writes
                // first. An argument is a name or a literal, and nesting is what
                // edges are for, so say that instead of complaining about a
                // bracket: the reader is one node away from what they meant.
                Some(Tok::LParen) => {
                    let called = match toks.get(i - 1) {
                        Some(Tok::Ident(n)) => n.clone(),
                        _ => port.clone(),
                    };
                    return Err(format!(
                        "an argument is a name or a literal, not a call: give `{called}` a node of its own (`x = {called}(…)`) and pass `{port}: x`"
                    ));
                }
                // `when: n > 1` — a comparison written in an argument. The
                // language has no expressions in this position, and a condition
                // is not an argument anyway: it goes on the edge.
                Some(op @ (Tok::Gt | Tok::Ge | Tok::Lt | Tok::Le | Tok::EqEq | Tok::Ne)) => {
                    let compare = match op {
                        Tok::Gt => ">",
                        Tok::Ge => ">=",
                        Tok::Lt => "<",
                        Tok::Le => "<=",
                        Tok::EqEq => "==",
                        _ => "!=",
                    };
                    return Err(format!(
                        "an argument is a name or a literal, not a comparison: a condition is written on the edge (`x -[out {compare} 1]-> y`)"
                    ));
                }
                other => return Err(format!("expected `,` or `)`, got {}", spelled(other))),
            }
        }
    }

    if let Some(def) = walk.defs.defs.get(&op) {
        let params = def.params.clone();
        let outs = def.outs.clone();
        // The entry port comes from the port spec, or from the single parameter.
        let entry_port = match &spec_in {
            Some(p) => Some(p.clone()),
            None if params.len() == 1 => Some(params[0].0.clone()),
            None => None,
        };
        let mut chained: Option<(String, (String, String))> = None;
        if let (Some(p), Some(slot)) = (&entry_port, entry) {
            if args.contains_key(p) {
                return Err(format!(
                    "`{op}.{p}` has both an argument and a chained value"
                ));
            }
            if !params.iter().any(|(name, _)| name == p) {
                return Err(format!("`{op}` has no input `{p}`"));
            }
            chained = Some((p.clone(), slot.clone()));
        }
        for given in args.keys() {
            if !params.iter().any(|(n, _)| n == given) {
                return Err(format!("`{op}` has no input `{given}`"));
            }
        }
        // Argument types are checked here, the same way an operator's are: a
        // call is a node, so what feeds its ports is decided at this site.
        let by_name: BTreeMap<&str, &Node> = g.nodes.iter().map(|n| (n.name.as_str(), n)).collect();
        for (param, want) in &params {
            let got = match args.get(param) {
                Some(Arg::Lit(v)) => Some(type_of(v)),
                Some(Arg::Sub(_)) => Some(Ty::Dyn),
                Some(Arg::Ref(r)) => {
                    let rn = by_name
                        .get(r.as_str())
                        .ok_or_else(|| format!("unknown node `{r}`"))?;
                    Some(known_ty(g, &by_name, rn, 0))
                }
                None => None,
            };
            if let Some(got) = got
                && !accepts(want, &got)
            {
                return Err(format!(
                    "`{op}.{param}` wants {}, got {}",
                    want.name(),
                    got.name()
                ));
            }
        }
        let out_port = match spec_out {
            Some(o) => {
                if !outs.iter().any(|(name, _)| *name == o) {
                    return Err(format!("`{op}` has no output `{o}`"));
                }
                o
            }
            None if outs.len() == 1 => outs[0].0.clone(),
            None => {
                let names: Vec<&str> = outs.iter().map(|(o, _)| o.as_str()).collect();
                return Err(format!(
                    "`{op}` has several outputs ({}); pick one with `<|name>`",
                    names.join(", ")
                ));
            }
        };
        if let Some((port, slot)) = chained {
            g.edges.push(Edge {
                from: slot,
                to: (name.clone(), port),
                guard: Guard::Always,
                line: 0,
            });
        }
        g.nodes.push(Node {
            name: name.clone(),
            op: op.clone(),
            args,
            out_port: out_port.clone(),
            line: 0,
        });
        return Ok((
            Step {
                name,
                out_port,
                in_port: None,
                inlined: true,
            },
            i,
        ));
    }

    if ops::signature(&op).is_none()
        && let Some(node) = g.node(&op)
    {
        let out_port = node.out_port.clone();
        let node_op = node.op.clone();
        // The target may be a call to a def as well as a builtin: a def's
        // entry ports are its parameters, not an entry in the operator table.
        let in_port = match ops::signature(&node_op) {
            Some(sig) => spec_in.or_else(|| ops::default_in(sig).map(str::to_string)),
            // A call node built earlier in the text has its body in `g.defs`
            // only after the def is parsed; the declarations read so far always
            // have the signature.
            None => match g.defs.get(&node_op) {
                Some(body) => spec_in.or_else(|| match body.params.as_slice() {
                    [(p, _)] => Some(p.clone()),
                    _ => None,
                }),
                None => match walk.defs.defs.get(&node_op) {
                    Some(decl) => spec_in.or_else(|| match decl.params.as_slice() {
                        [(p, _)] => Some(p.clone()),
                        _ => None,
                    }),
                    None => {
                        // An EXPLICIT entry port is the host's answer: the language
                        // does not ask whether an operation exists (a method table
                        // answers names it has never seen), so `a -> b<n|>` says
                        // which port `b` receives and there is nothing here to
                        // check. The errors below are for the case where the
                        // reader named no port and there is nothing to go on.
                        if spec_in.is_some() {
                            return Ok((
                                Step {
                                    name: op,
                                    out_port,
                                    in_port: spec_in,
                                    inlined: false,
                                },
                                i,
                            ));
                        }
                        // An edge into a node whose op is not an operator is a
                        // mistake about that node, not about the operator table:
                        // a constructor and a struct are built from their fields,
                        // and a `match` takes its value in `on:`. Saying "not an
                        // operator" sent the reader looking for a typo in a name
                        // that was spelled right.
                        if g.ctors.contains_key(&node_op) {
                            return Err(format!(
                                "`{op}` is a `{node_op}`: a constructor is built from its fields (`{op} = {node_op}(…)`), so it takes no input edge"
                            ));
                        }
                        if g.structs.contains_key(&node_op) {
                            return Err(format!(
                                "`{op}` is a `{node_op}`: a struct is built from its fields (`{op} = {node_op}(…)`), so it takes no input edge"
                            ));
                        }
                        if node_op == "match" {
                            return Err(format!(
                                "`{op}` is a `match`: what it matches on is an argument (`on: …`), and a match takes no input edge"
                            ));
                        }
                        return Err(format!(
                            "`{node_op}` is not an operator{}",
                            later(walk.defs, &node_op)
                        ));
                    }
                },
            },
        };
        return Ok((
            Step {
                name: op,
                out_port,
                in_port,
                inlined: false,
            },
            i,
        ));
    }

    if let Some(ctor) = walk.defs.ctors.get(&op) {
        check_fields(g, &op, &ctor.fields, &args)?;
        g.nodes.push(Node {
            name: name.clone(),
            op: op.clone(),
            args,
            out_port: op.clone(),
            line: 0,
        });
        return Ok((
            Step {
                name,
                out_port: op,
                in_port: None,
                inlined: false,
            },
            i,
        ));
    }

    if let Some(fields) = walk.defs.structs.get(&op) {
        check_fields(g, &op, fields, &args)?;
        g.nodes.push(Node {
            name: name.clone(),
            op: op.clone(),
            args,
            out_port: "out".to_string(),
            line: 0,
        });
        return Ok((
            Step {
                name,
                out_port: "out".to_string(),
                in_port: None,
                inlined: false,
            },
            i,
        ));
    }

    if op == "match" {
        return Err(
            "`match` is gone: test the cases on the edges — `s -[out |= Circle]-> a<value|>`, and a port that tests cases with `|=` accounts for all of them (or takes one `[*]` arm)"
                .to_string(),
        );
    }

    let container_arity = ops::container(&op).map(|c| c.arity);
    let mut container_extras: Vec<String> = Vec::new();
    if let Some(want) = container_arity {
        let sub = match args.get("f") {
            Some(Arg::Ref(target)) => {
                // The arity and the extra parameters are in the header, which is
                // read for the whole file before any line is walked — so a body
                // written below the line that names it is still checkable here.
                let decl = walk.defs.defs.get(target).ok_or_else(|| {
                    format!(
                        "`{op}` needs a def as `f`; `{target}` is not one{}",
                        later(walk.defs, target)
                    )
                })?;
                if decl.params.len() < want {
                    return Err(format!(
                        "`{op}` wants a def of at least {want} parameter(s), `{target}` has {}",
                        decl.params.len()
                    ));
                }
                // Parameters past the element (and the accumulator, for `fold`)
                // are bound at the call site, by name: the body sees them as
                // ordinary parameters, so nothing is captured behind the
                // graph's back (84).
                container_extras = decl
                    .params
                    .iter()
                    .skip(want)
                    .map(|(n, _)| n.clone())
                    .collect();
                // The body is copied once the whole file has been read: a
                // body that is still being filled in — one that names a def
                // written below it — would be copied half-made.
                walk.defs.pending_subs.push(PendingSub {
                    owner: None,
                    node: name.clone(),
                    port: "f".to_string(),
                    prefix: name.clone(),
                    op: op.clone(),
                    def: target.clone(),
                });
                SubGraph {
                    def: target.clone(),
                    graph: std::sync::Arc::new(Graph::default()),
                    inputs: Vec::new(),
                    output: (String::new(), String::new()),
                }
            }
            _ => return Err(format!("`{op}` needs `f: <def>`")),
        };
        args.insert("f".to_string(), Arg::Sub(Box::new(sub)));
    }

    // A step the table does not have is read like a variadic op: the ports are
    // the ones the node names. `ins` stays empty on purpose — nothing in the text
    // can say what a step the language does not own takes, and nothing should
    // pretend to. Whether anything answers it is the table's question, at the
    // firing; the text is only asking.
    let loose_sig;
    let sig = match ops::signature(&op) {
        Some(sig) => sig,
        None => {
            loose_sig = Sig {
                ins: Vec::new(),
                outs: vec![("out", Ty::Dyn)],
            };
            &loose_sig
        }
    };
    // A container's extra parameters are ordinary named arguments at the call
    // site; anything else is a typo.
    if container_arity.is_some() {
        for k in args.keys() {
            if k == "f" || sig.ins.iter().any(|(p, _)| p == k) {
                continue;
            }
            if container_extras.contains(k) {
                if matches!(args[k], Arg::Sub(_)) {
                    return Err(format!("`{op}.{k}` takes a value, not a def"));
                }
                continue;
            }
            let mut takes = ops::port_names(&sig.ins);
            if !container_extras.is_empty() {
                takes.push_str(&format!(
                    ", plus `f`'s own ({})",
                    container_extras.join(", ")
                ));
            }
            return Err(format!("`{op}` has no port `{k}`; it takes {takes}"));
        }
        for e in &container_extras {
            if !args.contains_key(e) {
                return Err(format!(
                    "`{op}` needs `{e}: <value>` for a parameter of `f`"
                ));
            }
        }
    }
    let in_port = spec_in.or_else(|| ops::default_in(sig).map(str::to_string));
    let out_port = spec_out
        .or_else(|| ops::default_out(sig).map(str::to_string))
        .ok_or_else(|| format!("`{op}` has no default output port: write `<|port>`"))?;
    if let Some(existing) = g.node(&name) {
        // The entry is a node whose value no step makes, so a step that takes
        // its name is not a second binding of the same thing.
        return Err(if existing.op == "input" {
            format!("`{name}` is this program's input; a step cannot take that name")
        } else {
            format!("`{name}` is bound twice")
        });
    }
    if let Some(h) = held(g, walk.defs, walk.consts, &name) {
        return Err(taken(&name, &h, "a step"));
    }
    g.nodes.push(Node {
        name: name.clone(),
        op,
        args,
        out_port: out_port.clone(),
        line: 0,
    });
    Ok((
        Step {
            name,
            out_port,
            in_port,
            inlined: false,
        },
        i,
    ))
}

/// The tokens between a declaration's `{` and its matching `}`, which may be
/// on the opening line or many lines below. `None` when there is no match.
fn brace_body(lines: &[Vec<Tok>], start: usize, from: usize) -> Option<(Vec<Tok>, usize)> {
    let mut body: Vec<Tok> = Vec::new();
    let mut depth = 1usize;
    let mut i = start;
    let mut at = from;
    while i < lines.len() {
        let line = &lines[i];
        while at < line.len() {
            match line[at] {
                Tok::LBrace => {
                    depth += 1;
                    body.push(Tok::LBrace);
                }
                Tok::RBrace => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((body, i));
                    }
                    body.push(Tok::RBrace);
                }
                ref t => body.push(t.clone()),
            }
            at += 1;
        }
        i += 1;
        at = 0;
    }
    None
}

/// `struct Name { … }` → its name, its fields, and the line it ends on. Fields
/// are one per line, with or without commas; the whole declaration may also fit
/// on its line, where the commas are what separate them.
fn read_struct(lines: &[Vec<Tok>], i: usize) -> Result<(String, Fields, usize), String> {
    let line = &lines[i];
    let name = match line.get(1) {
        Some(Tok::Ident(n)) => n.clone(),
        _ => return Err("`struct` needs a name".to_string()),
    };
    if !matches!(line.get(2), Some(Tok::LBrace)) {
        return Err(format!("`struct {name}` needs `{{`"));
    }
    let tail = &line[3..];
    let mut fields: Fields = Vec::new();
    let mut j = i;
    if let Some(end) = tail.iter().position(|t| *t == Tok::RBrace) {
        fields = parse_fields(&tail[..end])?;
    } else {
        fields.extend(parse_fields(tail)?);
        j += 1;
        while j < lines.len() && !(lines[j].len() == 1 && lines[j][0] == Tok::RBrace) {
            fields.extend(parse_fields(&lines[j])?);
            j += 1;
        }
        if j == lines.len() {
            return Err(format!("`struct {name}` has no closing `}}`"));
        }
    }
    Ok((name, fields, j))
}

/// A struct's or a variant's fields.
type Fields = Vec<(String, Ty)>;

/// A variant's tag and its fields.
type Variant = (String, Fields);

/// `enum Name { A { x: Int } B }` → its name, its variants, and the line it ends
/// on. Variants are read as a token stream rather than line by line, so
/// `enum S { A { v: Int } B }` and one variant per line are the same
/// declaration. Reading is separate from registering so that the declarations
/// of the whole file can be read before any line is walked.
fn read_enum(lines: &[Vec<Tok>], i: usize) -> Result<(String, Vec<Variant>, usize), String> {
    let line = &lines[i];
    let name = match line.get(1) {
        Some(Tok::Ident(n)) => n.clone(),
        _ => return Err("`enum` needs a name".to_string()),
    };
    if !matches!(line.get(2), Some(Tok::LBrace)) {
        return Err(format!("`enum {name}` needs `{{`"));
    }
    let (body, j) =
        brace_body(lines, i, 3).ok_or_else(|| format!("`enum {name}` has no closing `}}`"))?;
    let mut variants: Vec<Variant> = Vec::new();
    let mut k = 0usize;
    while k < body.len() {
        let tag = match &body[k] {
            Tok::Ident(t) => t.clone(),
            other => {
                return Err(format!(
                    "`enum {name}`: expected a variant, got {}",
                    spelled(Some(other))
                ));
            }
        };
        k += 1;
        let mut fields: Vec<(String, Ty)> = Vec::new();
        if body.get(k) == Some(&Tok::LBrace) {
            let start = k + 1;
            let mut end = start;
            let mut depth = 1usize;
            while end < body.len() {
                match body[end] {
                    Tok::LBrace => depth += 1,
                    Tok::RBrace => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                end += 1;
            }
            if end >= body.len() {
                return Err(format!("`enum {name}.{tag}`: close its `}}`"));
            }
            fields = parse_fields(&body[start..end])?;
            k = end + 1;
        }
        variants.push((tag, fields));
    }
    if variants.is_empty() {
        return Err(format!("`enum {name}` has no variants"));
    }
    Ok((name, variants, j))
}

fn parse_fields(toks: &[Tok]) -> Result<Vec<(String, Ty)>, String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < toks.len() {
        let name = match toks.get(i) {
            Some(Tok::Ident(n)) => n.clone(),
            other => return Err(format!("expected a field name, got {}", spelled(other))),
        };
        if !matches!(toks.get(i + 1), Some(Tok::Colon)) {
            return Err(format!("field `{name}` needs `: Type`"));
        }
        let (ty, next) = parse_ty(toks, i + 2)?;
        if out.iter().any(|(f, _)| *f == name) {
            return Err(format!("`{name}` is declared twice in this shape"));
        }
        out.push((name, ty));
        i = next;
        match toks.get(i) {
            Some(Tok::Comma) => i += 1,
            None => break,
            Some(other) => {
                return Err(format!(
                    "expected `,` after a field, got {}",
                    spelled(Some(other))
                ));
            }
        }
    }
    Ok(out)
}

type DefSig = (String, Vec<(String, Ty)>, Vec<(String, Ty)>);

/// Clone a def body as a template for `map` / `fold`: names are prefixed, the
/// param nodes stay (the runtime seeds them), and nothing is wired to a caller.
fn check_fields(
    g: &Graph,
    op: &str,
    fields: &[(String, Ty)],
    args: &BTreeMap<String, Arg>,
) -> Result<(), String> {
    for (f, ty) in fields {
        let arg = args
            .get(f)
            .ok_or_else(|| format!("`{op}` needs `{f}: {}`", ty.name()))?;
        let got = match arg {
            Arg::Lit(v) => type_of(v),
            Arg::Sub(_) => Ty::Dyn,
            // What a value is worth is the question `types::known_ty` answers,
            // and asking it any other way gets a different answer: a struct
            // built inside a body names a `param`, whose port is not in the
            // operator table — its type is the def's declaration.
            Arg::Ref(r) => {
                let rn = g.node(r).ok_or_else(|| format!("unknown node `{r}`"))?;
                let by_name: BTreeMap<&str, &Node> =
                    g.nodes.iter().map(|n| (n.name.as_str(), n)).collect();
                score_core::types::known_ty(g, &by_name, rn, 0)
            }
        };
        if !accepts(ty, &got) {
            return Err(format!(
                "`{op}.{f}` wants {}, got {}",
                ty.name(),
                got.name()
            ));
        }
    }
    for a in args.keys() {
        if !fields.iter().any(|(f, _)| f == a) {
            return Err(format!("`{op}` has no field `{a}`"));
        }
    }
    Ok(())
}

fn subgraph_from(
    body: &Body,
    bodies: &BTreeMap<String, Body>,
    sigs: &BTreeMap<String, Signature>,
    prefix: &str,
    op: &str,
    def: &str,
) -> Result<score_core::ast::SubGraph, String> {
    if body.outs.len() != 1 {
        return Err(format!("`{op}` wants a def with exactly one output"));
    }
    let out_name = body.outs[0].0.clone();
    let mut rename: BTreeMap<String, String> = BTreeMap::new();
    for n in &body.graph.nodes {
        // Parameters keep their names: the runtime seeds them by name, and a
        // `match` arm takes the payload field of the same name.
        let renamed = if n.op == "param" {
            n.name.clone()
        } else {
            format!("{prefix}/{}", n.name)
        };
        rename.insert(n.name.clone(), renamed);
    }
    // A body may call another def, so the copy carries the same bodies and the
    // signatures that name them.
    let mut g = Graph {
        defs: bodies.clone(),
        sigs: sigs.clone(),
        ctors: body.graph.ctors.clone(),
        structs: body.graph.structs.clone(),
        ..Graph::default()
    };
    for (name, ty) in &body.graph.node_tys {
        if let Some(new_name) = rename.get(name) {
            g.node_tys.insert(new_name.clone(), ty.clone());
        }
    }
    for n in &body.graph.nodes {
        let mut args = BTreeMap::new();
        for (port, arg) in &n.args {
            let arg = match arg {
                Arg::Lit(v) => Arg::Lit(v.clone()),
                Arg::Ref(r) => Arg::Ref(
                    rename
                        .get(r)
                        .cloned()
                        .ok_or_else(|| format!("`{r}` is not a node of `{prefix}`"))?,
                ),
                Arg::Sub(sub) => Arg::Sub(sub.clone()),
            };
            args.insert(port.clone(), arg);
        }
        g.nodes.push(Node {
            name: rename[&n.name].clone(),
            op: n.op.clone(),
            args,
            out_port: n.out_port.clone(),
            line: n.line,
        });
    }
    for e in &body.graph.edges {
        g.edges.push(Edge {
            from: (rename[&e.from.0].clone(), e.from.1.clone()),
            to: (rename[&e.to.0].clone(), e.to.1.clone()),
            guard: e.guard.clone(),
            line: 0,
        });
    }

    let out_port = g
        .node(&rename[&out_name])
        .ok_or_else(|| format!("`{op}`: the body never binds its output `{out_name}`"))?
        .out_port
        .clone();
    Ok(score_core::ast::SubGraph {
        def: def.to_string(),
        graph: std::sync::Arc::new(g),
        inputs: body
            .params
            .iter()
            .map(|(node, port)| (rename[node].clone(), port.clone()))
            .collect(),
        output: (rename[&out_name].clone(), out_port),
    })
}

fn parse_def_header(toks: &[Tok]) -> Result<DefSig, String> {
    let mut i = 0usize;
    let name = match toks.get(i) {
        Some(Tok::Ident(n)) => n.clone(),
        other => return Err(format!("expected a def name, got {}", spelled(other))),
    };
    i += 1;
    let mut vars: Vec<String> = Vec::new();
    if matches!(toks.get(i), Some(Tok::Lt)) {
        i += 1;
        loop {
            match toks.get(i) {
                Some(Tok::Ident(v)) => {
                    let v = v.clone();
                    if vars.contains(&v) {
                        return Err(format!("`def {name}` declares `{v}` twice"));
                    }
                    vars.push(v);
                    i += 1;
                    match toks.get(i) {
                        Some(Tok::Comma) => i += 1,
                        Some(Tok::Gt) => {
                            i += 1;
                            break;
                        }
                        other => {
                            return Err(format!(
                                "`def {name}<…>` wants `,` or `>`, got {}",
                                spelled(other)
                            ));
                        }
                    }
                }
                other => {
                    return Err(format!(
                        "`def {name}<…>` wants a type variable, got {}",
                        spelled(other)
                    ));
                }
            }
        }
        if vars.is_empty() {
            return Err(format!("`def {name}<>` declares no type variable"));
        }
    }
    if !matches!(toks.get(i), Some(Tok::LParen)) {
        return Err(format!("`def {name}` needs a parameter list"));
    }
    i += 1;
    let mut params: Vec<(String, Ty)> = Vec::new();
    loop {
        match toks.get(i) {
            Some(Tok::RParen) => {
                i += 1;
                break;
            }
            Some(Tok::Ident(p)) => {
                let p = p.clone();
                if !matches!(toks.get(i + 1), Some(Tok::Colon)) {
                    return Err(format!("`def {name}`: `{p}` needs `: Type`"));
                }
                let (ty, next) = parse_ty_in(toks, i + 2, &vars)?;
                if params.iter().any(|(had, _)| *had == p) {
                    return Err(format!("`def {name}` declares `{p}` twice"));
                }
                params.push((p, ty));
                i = next;
                match toks.get(i) {
                    Some(Tok::Comma) => i += 1,
                    Some(Tok::RParen) => {
                        i += 1;
                        break;
                    }
                    other => {
                        return Err(format!(
                            "`def {name}`: expected `,` or `)`, got {}",
                            spelled(other)
                        ));
                    }
                }
            }
            other => {
                return Err(format!(
                    "`def {name}`: expected a parameter, got {}",
                    spelled(other)
                ));
            }
        }
    }
    if !matches!(toks.get(i), Some(Tok::Arrow)) {
        return Err(format!("`def {name}` needs `->` before its outputs"));
    }
    i += 1;
    if !matches!(toks.get(i), Some(Tok::LParen)) {
        return Err(format!("`def {name}` needs an output list"));
    }
    i += 1;
    let mut outs: Vec<(String, Ty)> = Vec::new();
    loop {
        match toks.get(i) {
            Some(Tok::RParen) => break,
            Some(Tok::Ident(o)) => {
                let o = o.clone();
                let ty = if matches!(toks.get(i + 1), Some(Tok::Colon)) {
                    let (t, next) = parse_ty_in(toks, i + 2, &vars)?;
                    i = next;
                    t
                } else {
                    i += 1;
                    // The header did not say: the dynamic type, which the
                    // body's exit then refines where it can.
                    Ty::Dyn
                };
                if params.iter().any(|(p, _)| *p == o) {
                    return Err(format!(
                        "`def {name}` uses `{o}` as both a parameter and the exit; the exit is a step of its own"
                    ));
                }
                outs.push((o, ty));
                match toks.get(i) {
                    Some(Tok::Comma) => i += 1,
                    Some(Tok::RParen) => break,
                    other => {
                        return Err(format!(
                            "`def {name}`: expected `,` or `)`, got {}",
                            spelled(other)
                        ));
                    }
                }
            }
            other => {
                return Err(format!(
                    "`def {name}`: expected an output name, got {}",
                    spelled(other)
                ));
            }
        }
    }
    // One exit. A def that needs to publish several things builds one value —
    // a record or a struct — and leaves through that, so a call site always
    // reads one port and the caller cannot pick a different view of the same
    // call. Branches inside the body fork from the entry, and they all come
    // back together before the exit; that is what makes a def a unit.
    match outs.len() {
        0 => {
            return Err(format!(
                "`def {name}` declares no exit; a def leaves through one"
            ));
        }
        1 => {}
        _ => {
            let names: Vec<&str> = outs.iter().map(|(o, _)| o.as_str()).collect();
            return Err(format!(
                "`def {name}` declares several exits ({}); a def has one — build a record or a struct and leave through that",
                names.join(", ")
            ));
        }
    }
    Ok((name, params, outs))
}

fn parse_ty(toks: &[Tok], i: usize) -> Result<(Ty, usize), String> {
    parse_ty_in(toks, i, &[])
}

/// The same, with the type variables a `def` header declared: an identifier in
/// that list is the variable, not a name the program declares.
fn parse_ty_in(toks: &[Tok], i: usize, vars: &[String]) -> Result<(Ty, usize), String> {
    let (first, mut next) = parse_ty_atom(toks, i, vars)?;
    let mut members = vec![first];
    while matches!(toks.get(next), Some(Tok::Pipe)) {
        let (t, after) = parse_ty_atom(toks, next + 1, vars)?;
        members.push(t);
        next = after;
    }
    if members.len() == 1 {
        Ok((members.pop().expect("one member"), next))
    } else {
        Ok((Ty::union(members), next))
    }
}

fn parse_ty_atom(toks: &[Tok], i: usize, vars: &[String]) -> Result<(Ty, usize), String> {
    let name = match toks.get(i) {
        Some(Tok::Ident(n)) => n.clone(),
        other => return Err(format!("expected a type, got {}", spelled(other))),
    };
    if name == "List" && matches!(toks.get(i + 1), Some(Tok::Lt)) {
        let (elem, next) = parse_ty_in(toks, i + 2, vars)?;
        if !matches!(toks.get(next), Some(Tok::Gt)) {
            return Err("`List<…>` needs a closing `>`".to_string());
        }
        return Ok((Ty::List(Box::new(elem)), next + 1));
    }
    let ty = match name.as_str() {
        "Int" => Ty::Int,
        "Text" => Ty::Text,
        "Bool" => Ty::Bool,
        "Unit" => Ty::Unit,
        // A bare `List` says nothing about its elements; that is the same
        // statement as `List<Any>`.
        "List" => Ty::List(Box::new(Ty::Dyn)),
        "Record" => Ty::Record,
        "Dyn" => Ty::Dyn,
        "Any" => {
            return Err(
                "`Any` is not a type here: a port either says what it carries, or says `Dyn` — the shape arrives with the value"
                    .to_string(),
            );
        }
        // A type variable the header declared, or a name the program declares
        // with `enum` or `struct` — validate checks that one exists.
        other if vars.iter().any(|v| v == other) => Ty::Var(other.to_string()),
        other => Ty::Named(other.to_string()),
    };
    Ok((ty, i + 1))
}

/// An argument's value: a name, a literal, or a list written out (`[1, 2]`).
/// There are no expressions in this position, so a list's elements are literals
/// too — nesting is the only structure a literal can have.
fn arg_value(g: &Graph, toks: &[Tok], i: usize, walk: &Walk) -> Result<(Arg, usize), String> {
    let tok = toks
        .get(i)
        .ok_or_else(|| "missing value for an argument".to_string())?;
    match tok {
        Tok::LBracket => {
            let (v, next) = list_literal(toks, i, walk.consts)?;
            Ok((Arg::Lit(v), next))
        }
        Tok::LBrace => {
            let (v, next) = record_literal(toks, i, walk.consts)?;
            Ok((Arg::Lit(v), next))
        }
        // A negative literal is a minus and a number in this position: there
        // are no expressions here, so a leading `-` can only be the sign of the
        // value. The digits alone may be one past `i64::MAX`, which is where
        // the smallest integer lives, so the sign is joined before the text is
        // read rather than applied after.
        Tok::Minus | Tok::Int(_) | Tok::IntOutOfRange(_) => match number_at(toks, i) {
            Some(Ok((n, next))) => Ok((Arg::Lit(Value::Int(n)), next)),
            Some(Err(e)) => Err(e),
            None => Err(format!("bad argument value {}", spelled(toks.get(i + 1)))),
        },
        Tok::Str(s) => Ok((Arg::Lit(Value::Text(s.clone())), i + 1)),
        Tok::Ident(n) if n == "true" => Ok((Arg::Lit(Value::Bool(true)), i + 1)),
        Tok::Ident(n) if n == "false" => Ok((Arg::Lit(Value::Bool(false)), i + 1)),
        Tok::Ident(n) => match walk.consts.get(n) {
            Some(v) => Ok((Arg::Lit(v.clone()), i + 1)),
            None => {
                // A name that is not a node here is either a typo, a value
                // written below, or a name from another scope — and a body is a
                // scope: its inside reads its parameters and the steps it writes,
                // not the program around it. The three used to get the same
                // sentence, which told a reader inside a body to move a line down
                // when moving it could never help.
                if g.node(n).is_none() {
                    if let Some(line) = walk.defs.const_lines.get(n) {
                        return Err(format!(
                            "`{n}` is a const on line {line}, and a const has to be written above the line that reads it"
                        ));
                    }
                    if let Some((line, owner)) = walk.defs.steps.get(n) {
                        match (owner.as_deref(), walk.scope) {
                            // the program, or the same body: written too early
                            (None, None) => {
                                return Err(format!(
                                    "`{n}` is a step on line {line}, and a step's value is read after it fires: the line that reads it goes below it"
                                ));
                            }
                            (Some(a), Some(b)) if a == b => {
                                return Err(format!(
                                    "`{n}` is a step on line {line}, and a step's value is read after it fires: the line that reads it goes below it"
                                ));
                            }
                            // outside the body that is reading it
                            (None, Some(inner)) => {
                                return Err(format!(
                                    "`{n}` is a step outside `{inner}`'s body (line {line}): a body reads its parameters, not the program around it"
                                ));
                            }
                            // a body's own names are its own
                            (Some(owner), _) => {
                                return Err(format!(
                                    "`{n}` is a step in `{owner}`'s body (line {line}), and a body's names are its own: nothing outside `{owner}` reads one"
                                ));
                            }
                        }
                    }
                    if let Some((entry, line)) = &walk.defs.entry
                        && entry == n
                        && walk.scope.is_some()
                    {
                        return Err(format!(
                            "`{n}` is this program's input (line {line}): a body reads its parameters, not the entry"
                        ));
                    }
                    // A parameter of some other def: a name inside that body and
                    // nowhere else. It used to be taken as a reference and fail
                    // later — `unknown node` from validation, or a container's
                    // clone saying `x` is not a node of `out`.
                    if let Some(owner) = param_owner(walk.defs, n)
                        && walk.scope != Some(owner)
                    {
                        return Err(match walk.scope {
                            Some(inner) => format!(
                                "`{n}` is a parameter of `{owner}`, not of `{inner}`: a body reads its own parameters, and the rest are bound at the call site"
                            ),
                            None => format!(
                                "`{n}` is a parameter of `{owner}`: a parameter is a name inside its body, and the program around it cannot read one"
                            ),
                        });
                    }
                }
                Ok((Arg::Ref(n.clone()), i + 1))
            }
        },
        other => Err(format!("bad argument value {}", spelled(Some(other)))),
    }
}

/// `[1, "a", [2, 3]]`, and `[]`. Elements are the same literals an argument
/// may be — a name inside a list would be a reference, and references are what
/// edges are for.
fn list_literal(
    toks: &[Tok],
    at: usize,
    consts: &BTreeMap<String, Value>,
) -> Result<(Value, usize), String> {
    let mut items: Vec<Value> = Vec::new();
    let mut i = at + 1;
    loop {
        match toks.get(i) {
            Some(Tok::RBracket) => return Ok((Value::List(items), i + 1)),
            None => return Err("a list is not closed: `]` is missing".to_string()),
            Some(_) => {
                let (v, next) = literal_at(toks, i, consts)?;
                items.push(v);
                i = next;
            }
        }
        match toks.get(i) {
            Some(Tok::Comma) => i += 1,
            Some(Tok::RBracket) => return Ok((Value::List(items), i + 1)),
            other => {
                return Err(format!(
                    "expected `,` or `]` in a list, got {}",
                    spelled(other)
                ));
            }
        }
    }
}

/// `{sku: "a", qty: 3}`, and `{}`. A field's value is a literal like any other,
/// so records and lists nest without a second grammar.
fn record_literal(
    toks: &[Tok],
    at: usize,
    consts: &BTreeMap<String, Value>,
) -> Result<(Value, usize), String> {
    let mut fields: BTreeMap<String, Value> = BTreeMap::new();
    let mut i = at + 1;
    loop {
        match toks.get(i) {
            Some(Tok::RBrace) => return Ok((Value::Record(fields), i + 1)),
            None => return Err("a record is not closed: `}` is missing".to_string()),
            Some(Tok::Ident(key)) => {
                let key = key.clone();
                if !matches!(toks.get(i + 1), Some(Tok::Colon)) {
                    return Err(format!("`{key}` needs `: <value>` in a record"));
                }
                let (v, next) = literal_at(toks, i + 2, consts)?;
                if fields.insert(key.clone(), v).is_some() {
                    return Err(format!("`{key}` is given twice in one record"));
                }
                i = next;
            }
            other => {
                return Err(format!(
                    "a record is `{{name: value}}`; expected a field name, got {}",
                    spelled(other)
                ));
            }
        }
        match toks.get(i) {
            Some(Tok::Comma) => i += 1,
            Some(Tok::RBrace) => return Ok((Value::Record(fields), i + 1)),
            other => {
                return Err(format!(
                    "expected `,` or `}}` in a record, got {}",
                    spelled(other)
                ));
            }
        }
    }
}

/// The value half of `arg_value`, for the places that want a value and not a
/// name: a list's elements, and `const`.
/// A number token with the sign in front of it, if there is one, at `i`.
///
/// The digits may be one past `i64::MAX`: `-9223372036854775808` is the smallest
/// integer in a 64-bit world and its magnitude has no positive twin, so the sign
/// is joined to the text and the whole is read, rather than negating a positive
/// value that does not exist. A run of digits too long for even that says which
/// end it fell off.
fn number_at(toks: &[Tok], i: usize) -> Option<Result<(i64, usize), String>> {
    let negative = matches!(toks.get(i), Some(Tok::Minus));
    let j = if negative { i + 1 } else { i };
    let digits = match toks.get(j) {
        Some(Tok::Int(n)) => n.to_string(),
        Some(Tok::IntOutOfRange(t)) => t.clone(),
        _ => return None,
    };
    let text = if negative {
        format!("-{digits}")
    } else {
        digits
    };
    Some(match text.parse::<i64>() {
        Ok(n) => Ok((n, j + 1)),
        Err(_) if negative => Err(format!(
            "`{text}` is too small: the smallest integer is -9223372036854775808"
        )),
        Err(_) => Err(format!(
            "`{text}` is too big: the largest integer is 9223372036854775807"
        )),
    })
}

fn literal_at(
    toks: &[Tok],
    i: usize,
    consts: &BTreeMap<String, Value>,
) -> Result<(Value, usize), String> {
    match toks.get(i) {
        Some(Tok::LBracket) => list_literal(toks, i, consts),
        Some(Tok::LBrace) => record_literal(toks, i, consts),
        Some(Tok::Minus) | Some(Tok::Int(_)) | Some(Tok::IntOutOfRange(_)) => {
            match number_at(toks, i) {
                Some(Ok((n, next))) => Ok((Value::Int(n), next)),
                Some(Err(e)) => Err(e),
                None => Err(format!("bad value {}", spelled(toks.get(i + 1)))),
            }
        }
        Some(Tok::Str(s)) => Ok((Value::Text(s.clone()), i + 1)),
        Some(Tok::Ident(n)) if n == "true" => Ok((Value::Bool(true), i + 1)),
        Some(Tok::Ident(n)) if n == "false" => Ok((Value::Bool(false), i + 1)),
        Some(Tok::Ident(n)) => match consts.get(n) {
            Some(v) => Ok((v.clone(), i + 1)),
            None => Err(format!(
                "`{n}` is not a value here: a name is not a literal"
            )),
        },
        other => Err(format!("bad value {}", spelled(other))),
    }
}

fn literal(tok: Option<&Tok>) -> Option<Value> {
    match tok {
        Some(Tok::Int(n)) => Some(Value::Int(*n)),
        Some(Tok::Str(s)) => Some(Value::Text(s.clone())),
        Some(Tok::Ident(n)) if n == "true" => Some(Value::Bool(true)),
        Some(Tok::Ident(n)) if n == "false" => Some(Value::Bool(false)),
        _ => None,
    }
}

fn parse_expr(toks: &[Tok], consts: &BTreeMap<String, Value>) -> Result<Expr, String> {
    let mut p = ExprParser {
        t: toks,
        i: 0,
        consts,
    };
    let e = p.or()?;
    if p.i != toks.len() {
        return Err(format!(
            "unexpected token in a condition: {}",
            spelled(toks.get(p.i))
        ));
    }
    Ok(e)
}

struct ExprParser<'a> {
    t: &'a [Tok],
    i: usize,
    consts: &'a BTreeMap<String, Value>,
}

impl ExprParser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        if self.peek() == Some(tok) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut left = self.and()?;
        while self.eat(&Tok::Or) {
            let right = self.and()?;
            left = Expr::Bin(BinOp::Or, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut left = self.cmp()?;
        while self.eat(&Tok::And) {
            let right = self.cmp()?;
            left = Expr::Bin(BinOp::And, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn cmp(&mut self) -> Result<Expr, String> {
        let mut left = self.add()?;
        loop {
            // `x |= Circle` is not an arithmetic comparison: the right side is
            // a case name, not a value.
            if self.eat(&Tok::PipeEq) {
                let name = match self.peek() {
                    Some(Tok::Ident(n)) => n.clone(),
                    other => {
                        return Err(format!("`|=` wants a variant name, got {}", spelled(other)));
                    }
                };
                self.i += 1;
                left = Expr::Bin(
                    BinOp::IsVariant,
                    Box::new(left),
                    Box::new(Expr::Variant(name)),
                );
                continue;
            }
            let op = match self.peek() {
                Some(Tok::EqEq) => BinOp::Eq,
                Some(Tok::Ne) => BinOp::Ne,
                Some(Tok::Lt) => BinOp::Lt,
                Some(Tok::Le) => BinOp::Le,
                Some(Tok::Gt) => BinOp::Gt,
                Some(Tok::Ge) => BinOp::Ge,
                _ => break,
            };
            self.i += 1;
            let right = self.add()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn add(&mut self) -> Result<Expr, String> {
        let mut left = self.mul()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Plus) => BinOp::Add,
                Some(Tok::Minus) => BinOp::Sub,
                _ => break,
            };
            self.i += 1;
            let right = self.mul()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn mul(&mut self) -> Result<Expr, String> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Star) => BinOp::Mul,
                Some(Tok::Slash) => BinOp::Div,
                _ => break,
            };
            self.i += 1;
            let right = self.unary()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat(&Tok::Bang) {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        if self.eat(&Tok::Minus) {
            let e = self.unary()?;
            return Ok(Expr::Bin(
                BinOp::Sub,
                Box::new(Expr::Lit(Value::Int(0))),
                Box::new(e),
            ));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.peek().cloned() {
            Some(Tok::Int(n)) => {
                self.i += 1;
                Ok(Expr::Lit(Value::Int(n)))
            }
            Some(Tok::Str(s)) => {
                self.i += 1;
                Ok(Expr::Lit(Value::Text(s)))
            }
            Some(Tok::Ident(n)) => {
                self.i += 1;
                match n.as_str() {
                    "true" => Ok(Expr::Lit(Value::Bool(true))),
                    "false" => Ok(Expr::Lit(Value::Bool(false))),
                    _ => match self.consts.get(&n) {
                        Some(v) => Ok(Expr::Lit(v.clone())),
                        None => Ok(Expr::Local(n)),
                    },
                }
            }
            Some(Tok::LParen) => {
                self.i += 1;
                let e = self.or()?;
                if !self.eat(&Tok::RParen) {
                    return Err("expected `)` in a condition".to_string());
                }
                Ok(e)
            }
            // A condition is a value: `out >` or `-[->]` has nothing on one
            // side, and `None` is not a word to show a reader.
            None => {
                Err("a condition ends early: an operator needs a value on both sides".to_string())
            }
            Some(Tok::RParen) => Err("a condition has a `)` with no value before it".to_string()),
            other => Err(format!("bad expression at {}", spelled(other.as_ref()))),
        }
    }
}
