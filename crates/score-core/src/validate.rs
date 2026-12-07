//! Validation: ports, types, one edge per input, branch coverage — and the
//! inputs that have to be edges rather than values (`collect`'s `x`).

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{Arg, BinOp, Expr, Graph, Guard, Node};
use crate::interface::Interface;
use crate::methods::Methods;
use crate::ops;
use crate::types::known_ty;
use crate::value::{Ty, Value, accepts, type_of};

/// An error that names a node is already navigable; one that names a line is
/// better when the node's name is the parser's own (`lit_3`, `print_1`).
fn place(line: usize, e: String) -> String {
    if line == 0 {
        e
    } else if e.starts_with("line ") {
        // The sentence already carries a line, which means it came out of a body:
        // that is the line to open, and the line this call site is on is how the
        // reader got there. Prepending used to give `line 10: line 4: …`, two
        // numbers where one is the answer and the other is a direction.
        format!("{e} (reached from line {line})")
    } else {
        format!("line {line}: {e}")
    }
}

/// A type as a sentence may say it: an open variable is the dynamic type.
fn shown(t: &Ty) -> String {
    match t {
        Ty::Var(_) => Ty::Dyn.name(),
        Ty::List(i) => format!("List<{}>", shown(i)),
        Ty::Union(ms) => ms.iter().map(shown).collect::<Vec<_>>().join(" | "),
        other => other.name(),
    }
}

pub fn validate(g: &Graph) -> Result<(), String> {
    let mut seen: BTreeSet<u64> = BTreeSet::new();
    validate_at(g, &mut seen, &Methods::std())
}

/// The same checks, against the tables the run will be given.
///
/// A step the language does not implement is typed by the interface the table
/// declares for it — the node is the method's interface, so a declared parameter
/// is a port and a declared return is the node's output. The graph is told that
/// first (`interface::bind`), because a node worked out before the table spoke is
/// `Dyn` and would stay that way: the check would pass the whole chain below a
/// host call. A name no layer declares a shape for is still not an error: its
/// ports are the ones the text names, and the types are `Dyn`. Nothing here asks
/// whether anybody answers a name; that question belongs to the caller
/// (score ADR-0001 §3).
/// The ports a node is checked against: the operator's, or — for an operation the
/// language does not own — the ones its ARGUMENTS name plus the ones an EDGE names.
///
/// The second half is the rule the reader and the run already follow: this language
/// does not ask whether an operation exists, so `a -> b<n|>` says which port `b`
/// receives and there is nothing here to check it against.
fn open_ports(g: &Graph, n: &Node) -> Ports {
    let Some((ins, outs)) = ports(g, &n.op) else {
        let (mut ins, outs) = bound_ports(n);
        for edge in &g.edges {
            if edge.to.0 == n.name && !ins.iter().any(|(port, _)| *port == edge.to.1) {
                ins.push((edge.to.1.clone(), Ty::Dyn));
            }
        }
        return (ins, outs);
    };
    (ins, outs)
}

pub fn validate_with(g: &mut Graph, methods: &Methods) -> Result<(), String> {
    crate::interface::bind(g, &methods.interfaces());
    let mut seen: BTreeSet<u64> = BTreeSet::new();
    validate_at(g, &mut seen, methods)
}

/// A def's body is a graph like any other and gets the same checks — ports,
/// guards, what flows along an edge. It used to be checked only when the def
/// was used as a container, so a body reached by an ordinary call could pass
/// with a port that does not exist. `seen` keeps the snapshots each body
/// carries from being validated over and over.
fn validate_at(g: &Graph, seen: &mut BTreeSet<u64>, methods: &Methods) -> Result<(), String> {
    if !seen.insert(g.content_fingerprint()) {
        return Ok(());
    }
    let mut by_name: BTreeMap<&str, &Node> = BTreeMap::new();
    for n in &g.nodes {
        if by_name.insert(n.name.as_str(), n).is_some() {
            return Err(format!("duplicate node `{}`", n.name));
        }
    }

    // A named type has to exist: the parser cannot tell a typo from a type.
    for (name, (params, outs)) in &g.sigs {
        for (port, ty) in params.iter().chain(outs.iter()) {
            check_named(g, ty, &format!("{name}.{port}"))?;
        }
    }
    for ctor in g.ctors.values() {
        for (field, ty) in &ctor.fields {
            check_named(g, ty, &format!("{}.{field}", ctor.sum))?;
        }
    }
    for (name, fields) in &g.structs {
        for (field, ty) in fields {
            check_named(g, ty, &format!("{name}.{field}"))?;
        }
    }
    // The entry's type is a declaration like the others: `input p: Nope` used to
    // pass both of these checks and fail at the run — the one thing the two
    // passes promise not to do.
    for n in g.nodes.iter().filter(|n| n.op == "input") {
        if let Some(ty) = g.node_tys.get(&n.name) {
            check_named(g, ty, &n.name).map_err(|e| place(n.line, e))?;
        }
    }

    for n in &g.nodes {
        let at = n.line;
        let checked = (|| -> Result<(), String> {
            if g.ctors.contains_key(&n.op) || g.structs.contains_key(&n.op) {
                // A constructor's arguments were checked by the parser.
                return Ok(());
            }
            if n.op == "match" {
                check_match(g, n, &by_name)?;
                return Ok(());
            }
            // A step the language does not own is typed by whoever answers it: the
            // table's declared interface if there is one, the node's own ports if
            // not. Whether anybody answers the name is not this pass's question.
            let (ins, outs) = if g.sigs.contains_key(&n.op)
                || g.ctors.contains_key(&n.op)
                || g.structs.contains_key(&n.op)
            {
                ports(g, &n.op).unwrap_or_else(|| bound_ports(n))
            } else {
                // An interface with no parameters is "ports are whatever the node
                // names" — the shape a `*` fallback and a host bridge both give,
                // since neither can enumerate what a call looks like. Only a
                // declared parameter list says a step takes exactly these ports.
                match methods.interface(&n.op) {
                    Some(i) if !i.params.is_empty() => interface_ports(n, &i),
                    _ => open_ports(g, n),
                }
            };
            if !outs.iter().any(|(p, _)| *p == n.out_port) && n.op != "param" {
                return Err(format!(
                    "`{}` has no output port `{}`; it leaves through {}",
                    n.op,
                    n.out_port,
                    ops::port_names(&outs)
                ));
            }
            if n.op == "get" {
                check_field(g, &by_name, n)?;
            }
            // What a container's body leaves is part of the operator's
            // promise, and it is answered where the program is read: a
            // `filter` whose body leaves an Int is refused here, not when the
            // first element reaches it.
            if let Some(want) = crate::types::body_want(g, &by_name, n)
                && let Some(crate::ast::Arg::Sub(sub)) = n.args.get("f")
                && let Some(leaves) = crate::types::body_exit_ty(g, sub, 0)
                && !accepts(&want, &leaves)
            {
                return Err(format!(
                    "`{}` ({}) needs a body that leaves {}, and `{}` leaves {}",
                    n.name,
                    n.op,
                    shown(&want),
                    sub.def,
                    shown(&leaves)
                ));
            }
            // A call to a generic def binds its open types from the arguments;
            // one type bound two ways is a program that asks the def to be two
            // things at once, and it is refused here rather than at the exit.
            if g.defs.contains_key(&n.op) {
                crate::types::bind_call(g, &by_name, n, 0)?;
            }
            for (port, arg) in &n.args {
                if ops::is_variadic(&n.op) {
                    if let Arg::Ref(r) = arg
                        && !by_name.contains_key(r.as_str())
                    {
                        return Err(unknown(g, r));
                    }
                    continue;
                }
                // A container's extra parameters are named after the def's
                // parameters, not after the operator's ports; the parser has
                // already checked them against the def.
                let Some((_, want)) = ins.iter().find(|(p, _)| *p == port.as_str()) else {
                    if ops::is_container(&n.op) {
                        continue;
                    }
                    return Err(format!(
                        "`{}` has no input port `{}`; it takes {}",
                        n.op,
                        port,
                        ops::port_names(&ins)
                    ));
                };
                if let Arg::Sub(sub) = arg {
                    validate(&sub.graph)?;
                    continue;
                }
                let got = match arg {
                    Arg::Lit(v) => type_of(v),
                    Arg::Sub(_) => Ty::Dyn,
                    Arg::Ref(r) => {
                        let rn = by_name.get(r.as_str()).ok_or_else(|| unknown(g, r))?;
                        known_ty(g, &by_name, rn, 0)
                    }
                };
                if !accepts(want, &got) {
                    // A port's open type is not a name the reader wrote: what
                    // a refusal can honestly say is the dynamic type, which is
                    // what this port would have taken anyway.
                    return Err(format!(
                        "`{}.{port}` wants {}, got {}",
                        n.name,
                        shown(want),
                        got.name()
                    ));
                }
            }
            Ok(())
        })();
        checked.map_err(|e| place(at, e))?;
    }

    for e in &g.edges {
        let at = e.line;
        // An edge is written on one line, and every complaint about it is a
        // complaint about that line. Adding the line once here — the way the node
        // loop above does — keeps it out of eight sentences that each have to
        // remember: a guard's sentence carried the line while a type that does
        // not fit, a node that does not exist and a port that is not there came
        // back with no line at all.
        let checked = (|| -> Result<(), String> {
            let sn = by_name
                .get(e.from.0.as_str())
                .ok_or_else(|| format!("edge from unknown node `{}`", e.from.0))?;
            let tn = by_name
                .get(e.to.0.as_str())
                .ok_or_else(|| format!("edge to unknown node `{}`", e.to.0))?;
            let tports = ports(g, &tn.op);
            if g.ctors.contains_key(&sn.op) && e.from.1 != sn.op {
                return Err(format!(
                    "`{}` only has the port `{}`, not `{}`",
                    sn.op, sn.op, e.from.1
                ));
            }
            if g.structs.contains_key(&sn.op) && e.from.1 != "out" {
                return Err(format!("`{}` only has the port `out`", sn.op));
            }
            let sty = known_ty(g, &by_name, sn, 0);
            if g.ctors.contains_key(&tn.op) || g.structs.contains_key(&tn.op) {
                return Err(format!(
                    "`{}` is a constructor; it takes no input edge",
                    tn.op
                ));
            }
            let (ins, _) = tports.unwrap_or_else(|| open_ports(g, tn));
            let tty: Ty = ins
                .iter()
                .find(|(p, _)| *p == e.to.1)
                .map(|(_, t)| t.clone())
                .ok_or_else(|| {
                    format!(
                        "`{}` has no input port `{}`; it takes {}",
                        tn.op,
                        e.to.1,
                        ops::port_names(&ins)
                    )
                })?;
            if !accepts(&tty, &sty) {
                return Err(format!(
                    "edge `{}.{}` -> `{}.{}` feeds {} into {}",
                    e.from.0,
                    e.from.1,
                    e.to.0,
                    e.to.1,
                    sty.name(),
                    tty.name()
                ));
            }
            // A parameter is a value the body was handed, not a stream: its
            // port is filled once, and nothing delivers from it. Branching on a
            // sum is done by the caller's edge, or by a guard that reads a step.
            if let Some(sn) = g.node(&e.from.0)
                && sn.op == "param"
            {
                return Err(place(
                    at,
                    format!(
                        "`{}.{}` is a parameter: a body does not chain from a parameter — pass it as an argument, and let the edge outside the body carry the sum",
                        e.from.0, e.from.1
                    ),
                ));
            }
            if reaches(g, &e.to.0, &e.from.0) && !matches!(e.guard, Guard::When(_)) {
                return Err(format!(
                    "edge `{}.{}` -> `{}.{}` closes a ring; a back edge ends on its condition: `-[out < 3]->`",
                    e.from.0, e.from.1, e.to.0, e.to.1
                ));
            }
            if let Guard::When(expr) = &e.guard
                && let Some((_, outs)) = ports(g, &sn.op)
            {
                // The condition reads the port this edge leaves, and the checker's
                // own type for that node is the sharper one — `lit` is `Int`, not
                // `Dyn` — which is what makes a bad guard a reading error.
                let outs: Vec<(String, Ty)> = outs
                    .into_iter()
                    .map(|(p, t)| {
                        if p == e.from.1 {
                            (p, sty.clone())
                        } else {
                            (p, t)
                        }
                    })
                    .collect();
                let names: Vec<String> = outs.iter().map(|(p, _)| p.clone()).collect();
                check_expr(expr, &e.from.0, &names, g)?;
                // The types as well, since both sides are known here: a guard that
                // compares an Int port to a text, or that is not a Bool at all, used
                // to be accepted and then die at the first arrival with a message
                // naming no line. A reading error belongs to the reading.
                let ty = ty_of_expr(expr, &outs, g, &by_name)?;
                if !accepts(&Ty::Bool, &ty) {
                    return Err(format!("a condition must be Bool, got {}", ty.name()));
                }
            }
            Ok(())
        })();
        checked.map_err(|m| place(at, m))?;
    }

    for n in &g.nodes {
        let at = n.line;
        let checked = (|| -> Result<(), String> {
            if g.ctors.contains_key(&n.op) || g.structs.contains_key(&n.op) {
                return Ok(());
            }
            let (ins, _) = open_ports(g, n);
            for (port, _) in &ins {
                let has_arg = n.args.contains_key(port);
                let has_edge = g.edges.iter().any(|e| e.to.0 == n.name && e.to.1 == *port);
                if has_arg && has_edge {
                    return Err(format!(
                        "input `{}.{port}` has both an argument and an edge",
                        n.name
                    ));
                }
                if !has_arg && !has_edge {
                    // An optional port may be left alone; the operator supplies
                    // its default.
                    if ops::optional(&n.op).contains(&port.as_str()) {
                        continue;
                    }
                    return Err(format!("input `{}.{port}` has no source", n.name));
                }
                // `collect` counts arrivals, so what feeds it has to be a series
                // of them. A name (or a literal) is one value, read once: the
                // count never comes, nothing is waiting, and the run reports
                // success — the worst thing a program can do. The mistake is in
                // the reading, so it is refused where it is read.
                // Only `x`: `n` is a count, and a count is a value.
                if has_arg && !has_edge && n.op == "collect" && port == "x" {
                    let name = &n.name;
                    return Err(format!(
                        "`{name}.x` is given a value, but `collect` counts arrivals: a value arrives once, so the count never comes — feed it with an edge (`a -> {name}<x|>`)"
                    ));
                }
            }
            Ok(())
        })();
        checked.map_err(|e| place(at, e))?;
    }

    // The guards on one port are judged together, so the complaint points at the
    // port's first edge: that is the line a reader has to look at.
    let mut from_ports: BTreeMap<(String, String), Vec<(usize, &Guard)>> = BTreeMap::new();
    for e in &g.edges {
        from_ports
            .entry(e.from.clone())
            .or_default()
            .push((e.line, &e.guard));
    }
    for (port, guards) in from_ports {
        let at = guards.first().map(|(line, _)| *line).unwrap_or(0);
        let always = guards.iter().any(|(_, g)| matches!(g, Guard::Always));
        let when = guards.iter().any(|(_, g)| matches!(g, Guard::When(_)));
        let fallback = guards.iter().any(|(_, g)| matches!(g, Guard::Fallback));
        if when && always {
            return Err(place(
                at,
                format!(
                    "`{}.{}` mixes conditional and unconditional edges",
                    port.0, port.1
                ),
            ));
        }
        // One value goes to one arm, and the `[*]` arm is the one that takes it
        // when no guard held: a second one would never fire, and an edge that
        // cannot fire is a program that reads one way and runs another.
        let fallbacks = guards
            .iter()
            .filter(|(_, g)| matches!(g, Guard::Fallback))
            .count();
        if fallbacks > 1 {
            return Err(place(
                at,
                format!(
                    "`{}.{}` has {fallbacks} `[*]` arms, and a port takes one: the first written takes every value the guards did not, and the others would never fire",
                    port.0, port.1
                ),
            ));
        }
        // A port whose value is a sum, tested with `|=`, has to account for
        // every case: adding a variant must break the arms that forgot it.
        // That is what `match` used to buy, and it is kept where the tests are
        // written — on the arms themselves.
        if when
            && !fallback
            && let Some(sn) = g.node(&port.0)
        {
            let by: BTreeMap<&str, &Node> = g.nodes.iter().map(|n| (n.name.as_str(), n)).collect();
            if let Ty::Named(sum) = known_ty(g, &by, sn, 0) {
                let mut tested: BTreeSet<String> = BTreeSet::new();
                for (_, guard) in &guards {
                    if let Guard::When(expr) = guard {
                        variants_of(expr, &mut tested);
                    }
                }
                if !tested.is_empty() {
                    let has = |v: &str| tested.contains(v);
                    let missing: Vec<String> = g
                        .ctors
                        .iter()
                        .filter(|(v, c)| c.sum == sum && !has(v))
                        .map(|(v, _)| format!("`{v}`"))
                        .collect();
                    if !missing.is_empty() {
                        return Err(place(
                            at,
                            format!(
                                "`{}.{}` is `{sum}` and its arms miss {}: a port that tests cases with `|=` accounts for all of them, or takes a `[*]` arm",
                                port.0,
                                port.1,
                                missing.join(", ")
                            ),
                        ));
                    }
                }
            }
        }
    }

    // A body knows its own parameters and defs but not the program's declared
    // types, so it is checked against them rather than in isolation.
    for body in g.defs.values() {
        let mut sub = (*body.graph).clone();
        sub.sigs = g.sigs.clone();
        sub.ctors = g.ctors.clone();
        sub.structs = g.structs.clone();
        validate_at(&sub, seen, methods)?;
    }

    Ok(())
}

fn reaches(g: &Graph, from: &str, to: &str) -> bool {
    let mut stack = vec![from];
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    while let Some(node) = stack.pop() {
        if node == to {
            return true;
        }
        if !seen.insert(node) {
            continue;
        }
        for e in &g.edges {
            if e.from.0 == node {
                stack.push(e.to.0.as_str());
            }
        }
    }
    false
}

/// `match` must name every variant of the sum its `on` value carries — that is
/// the part of a sum type worth checking, and it needs no inference: the value
/// comes from a constructor, which names its own sum.
fn check_match(g: &Graph, n: &Node, by_name: &BTreeMap<&str, &Node>) -> Result<(), String> {
    let on = n
        .args
        .get("on")
        .ok_or_else(|| format!("`{}` needs `on:`", n.name))?;
    let src = match on {
        Arg::Ref(r) => by_name
            .get(r.as_str())
            .ok_or_else(|| format!("`{}.on` names unknown node `{r}`", n.name))?,
        Arg::Lit(_) => return Err(format!("`{}.on` must be a node, not a literal", n.name)),
        Arg::Sub(_) => return Err(format!("`{}.on` must be a value", n.name)),
    };
    // Usually the value comes from a constructor, which names its own sum. It
    // may also be a parameter whose declared type is already that sum — the
    // reason a def can take a `Shape` and match on it at all.
    let sum = match g.ctors.get(&src.op) {
        Some(ctor) => ctor.sum.clone(),
        None => match known_ty(g, by_name, src, 0) {
            Ty::Named(name) if g.ctors.values().any(|c| c.sum == name) => name,
            other => {
                return Err(format!(
                    "`{}.on` wants a variant, but `{}` is `{}`",
                    n.name,
                    src.name,
                    other.name()
                ));
            }
        },
    };
    let mut have: BTreeSet<&str> = BTreeSet::new();
    let mut fallback = false;
    for (k, a) in &n.args {
        if k == "on" {
            continue;
        }
        // `[*]: f` is the default arm. Every variant carries different fields,
        // so no single parameter list fits them all: the default takes none,
        // and an arm that needs the payload is a real arm.
        if k == "*" {
            if let Arg::Sub(sub) = a
                && !sub.inputs.is_empty()
            {
                return Err(format!(
                    "`{}.default` takes no parameters: a variant's fields differ, so the default cannot see them",
                    n.name
                ));
            }
            fallback = true;
            continue;
        }
        let Some(arm) = g.ctors.get(k).filter(|c| c.sum == sum) else {
            return Err(format!(
                "`{}` has an arm `{k}`, which is not a variant of `{sum}`",
                n.name
            ));
        };
        if let Arg::Sub(sub) = a {
            let params: Vec<&str> = sub.inputs.iter().map(|(p, _)| p.as_str()).collect();
            let fields: Vec<&str> = arm.fields.iter().map(|(f, _)| f.as_str()).collect();
            if params != fields {
                return Err(format!(
                    "`{}.{k}` takes ({}) but `{k}` carries ({})",
                    n.name,
                    params.join(", "),
                    fields.join(", ")
                ));
            }
        }
        have.insert(k.as_str());
    }
    let missing: Vec<&str> = g
        .ctors
        .iter()
        .filter(|(tag, c)| c.sum == sum && !have.contains(tag.as_str()))
        .map(|(tag, _)| tag.as_str())
        .collect();
    if !missing.is_empty() && !fallback {
        return Err(format!(
            "`{}` on `{sum}` leaves out {}",
            n.name,
            missing.join(", ")
        ));
    }
    Ok(())
}

/// A field read whose key is written out has to name a field the struct declares.
fn check_field(g: &Graph, by_name: &BTreeMap<&str, &Node>, n: &Node) -> Result<(), String> {
    let Some(Arg::Ref(src)) = n.args.get("r") else {
        return Ok(());
    };
    let Some(Arg::Lit(Value::Text(key))) = n.args.get("key") else {
        return Ok(());
    };
    let Some(src) = by_name.get(src.as_str()) else {
        return Ok(());
    };
    let Ty::Named(name) = known_ty(g, by_name, src, 0) else {
        return Ok(());
    };
    if let Some(fields) = g.structs.get(&name) {
        if !fields.iter().any(|(f, _)| f == key) {
            let names: Vec<&str> = fields.iter().map(|(f, _)| f.as_str()).collect();
            return Err(format!(
                "`{}` reads `{key}`, which `{name}` does not have (it has {})",
                n.name,
                names.join(", ")
            ));
        }
        return Ok(());
    }
    // A sum: which cases carry the field is a fact the program wrote down, so
    // a key no case has is refused while the program is read — the same place
    // a struct's wrong key is refused. A case that lacks it while others have
    // it is left to the run, because `x |= Shape` is how a program asks.
    let cases: Vec<(&String, &Vec<(String, Ty)>)> = g
        .ctors
        .iter()
        .filter(|(_, c)| c.sum == name)
        .map(|(v, c)| (v, &c.fields))
        .collect();
    if cases.is_empty() {
        return Ok(());
    }
    if !cases.iter().any(|(_, f)| f.iter().any(|(f, _)| f == key)) {
        let have: Vec<String> = cases
            .iter()
            .map(|(v, f)| {
                format!(
                    "{v} has {}",
                    f.iter()
                        .map(|(f, _)| f.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect();
        return Err(format!(
            "`{}` reads `{key}`, which no case of `{name}` has ({})",
            n.name,
            have.join("; ")
        ));
    }
    Ok(())
}

/// The ports of a node's operator: a built-in signature, or a def's declared
/// one — a call is a node like any other, so it answers the same questions.
type Ports = (Vec<(String, Ty)>, Vec<(String, Ty)>);

/// A step this run answers: its inputs are the ones it names, its output is its
/// own port. Both are `Dyn`, because the text has no way to say what a step it
/// does not own takes and gives.
/// The ports a declared interface gives a node: its parameters are the inputs,
/// its return type is the node's own output port.
fn interface_ports(n: &Node, i: &Interface) -> Ports {
    let out = i.out_port.clone().unwrap_or_else(|| n.out_port.clone());
    (
        i.params
            .iter()
            .map(|p| (p.name.clone(), p.ty.clone()))
            .collect(),
        vec![(out, i.returns.clone())],
    )
}

fn bound_ports(n: &Node) -> Ports {
    (
        n.args.keys().map(|k| (k.clone(), Ty::Dyn)).collect(),
        vec![(n.out_port.clone(), Ty::Dyn)],
    )
}

fn ports(g: &Graph, op: &str) -> Option<Ports> {
    if let Some(sig) = ops::signature(op) {
        return Some((
            sig.ins
                .iter()
                .map(|(p, t)| ((*p).to_string(), t.clone()))
                .collect(),
            sig.outs
                .iter()
                .map(|(p, t)| ((*p).to_string(), t.clone()))
                .collect(),
        ));
    }
    g.sigs.get(op).cloned()
}

fn check_named(g: &Graph, ty: &Ty, what: &str) -> Result<(), String> {
    if let Ty::Named(name) = ty
        && !g.structs.contains_key(name)
        && !g.ctors.values().any(|c| c.sum == *name)
    {
        return Err(format!(
            "`{what}` names the type `{name}`, which this program does not declare"
        ));
    }
    Ok(())
}

/// What a condition will evaluate to, with the port types in hand.
///
/// A dynamic type stops the question rather than guessing: what comes out of a
/// `Record` cannot be known until the run, so a guard that reads one is left to
/// the runtime. Everything else is decided here.
/// A name used where a value is expected. A def is a name that becomes a value
/// only by being called, and saying so is the difference between a reader
/// looking for a typo and a reader looking at a def they wrote on purpose.
fn unknown(g: &Graph, r: &str) -> String {
    if g.defs.contains_key(r) {
        format!("`{r}` is a def, and a def is not a value — call it (`x = {r}(…)`) and pass `x`")
    } else {
        format!("unknown node `{r}`")
    }
}

fn ty_of_expr(
    e: &Expr,
    outs: &[(String, Ty)],
    g: &Graph,
    by_name: &BTreeMap<&str, &Node>,
) -> Result<Ty, String> {
    fn dynamic(t: &Ty) -> bool {
        matches!(t, Ty::Dyn | Ty::Record | Ty::Union(_))
    }
    match e {
        Expr::Lit(v) => Ok(type_of(v)),
        Expr::Local(name) => match outs.iter().find(|(p, _)| p == name) {
            Some((_, t)) => Ok(t.clone()),
            None => match by_name.get(name.as_str()) {
                Some(n) => Ok(known_ty(g, by_name, n, 0)),
                None => Err(format!(
                    "`{name}` is neither a port of the node the arrow leaves nor a node of this graph"
                )),
            },
        },
        Expr::Variant(name) => Err(format!(
            "`{name}` is a variant name: it only reads on the right of `|=`"
        )),
        Expr::Not(x) => {
            let t = ty_of_expr(x, outs, g, by_name)?;
            if !dynamic(&t) && !accepts(&Ty::Bool, &t) {
                return Err(format!("`!` wants Bool, got {}", t.name()));
            }
            Ok(Ty::Bool)
        }
        Expr::Bin(BinOp::IsVariant, a, b) => {
            // The right side is a case name, not a value: it is not typed like
            // one, and the left side is the only side that gets evaluated here.
            let ta = ty_of_expr(a, outs, g, by_name)?;
            let Expr::Variant(want) = &**b else {
                return Err("`|=` wants a variant name on its right".to_string());
            };
            // A list, an Int, a Bool: none of them has cases. `Dyn` and
            // `Record` are the dynamic sides — what is in them is settled when
            // the value arrives — and a `struct` is not a sum either, so the
            // name it carries does not make `|=` legal on it.
            // A list, an Int, a Bool: none of them has cases, and saying so
            // while the program is read is better than a run that dies on the
            // first arrival. `Dyn` and `Record` are the dynamic sides: what is
            // in them is settled when the value arrives, which is why a struct
            // (a record at run time) is not refused here.
            match &ta {
                Ty::Dyn | Ty::Record | Ty::Named(_) | Ty::Union(_) => {}
                other => {
                    return Err(format!(
                        "`|=` tests a sum, got {}: the left side must be a value of a declared `enum`",
                        other.name()
                    ));
                }
            }
            if let Ty::Named(case) = &ta {
                let variants: Vec<&str> = g
                    .ctors
                    .iter()
                    .filter(|(_, c)| &c.sum == case)
                    .map(|(v, _)| v.as_str())
                    .collect();
                if !variants.is_empty() && !variants.contains(&want.as_str()) {
                    return Err(format!(
                        "`{want}` is not a variant of `{case}`: it has {}",
                        variants.join(", ")
                    ));
                }
            }
            Ok(Ty::Bool)
        }
        Expr::Bin(op, a, b) => {
            let ta = ty_of_expr(a, outs, g, by_name)?;
            let tb = ty_of_expr(b, outs, g, by_name)?;
            let known = !dynamic(&ta) && !dynamic(&tb);
            match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                    if known && !(accepts(&Ty::Int, &ta) && accepts(&Ty::Int, &tb)) {
                        return Err(op.sides_error(&ta.name(), &tb.name()));
                    }
                    Ok(Ty::Int)
                }
                BinOp::And | BinOp::Or => {
                    if known && !(accepts(&Ty::Bool, &ta) && accepts(&Ty::Bool, &tb)) {
                        return Err(op.sides_error(&ta.name(), &tb.name()));
                    }
                    Ok(Ty::Bool)
                }
                BinOp::IsVariant => {
                    unreachable!("`|=` is handled above, before its sides are typed")
                }
                BinOp::Eq | BinOp::Ne => Ok(Ty::Bool),
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                    let same = (accepts(&Ty::Int, &ta) && accepts(&Ty::Int, &tb))
                        || (accepts(&Ty::Text, &ta) && accepts(&Ty::Text, &tb));
                    if known && !same {
                        return Err(op.sides_error(&ta.name(), &tb.name()));
                    }
                    Ok(Ty::Bool)
                }
            }
        }
    }
}

fn check_expr(e: &Expr, src: &str, outs: &[String], g: &Graph) -> Result<(), String> {
    match e {
        Expr::Lit(_) => Ok(()),
        Expr::Local(name) => {
            if outs.iter().any(|p| p == name) || g.node(name).is_some() {
                Ok(())
            } else {
                Err(format!(
                    "`{name}` is neither a port of `{src}` nor a node of this graph: a condition reads a port of the node the arrow leaves, or another node by its name"
                ))
            }
        }
        Expr::Variant(name) => Err(format!(
            "`{name}` is a variant name: it only reads on the right of `|=`, where the left side says which sum it belongs to"
        )),
        Expr::Not(x) => check_expr(x, src, outs, g),
        Expr::Bin(BinOp::IsVariant, a, b) => {
            check_expr(a, src, outs, g)?;
            match &**b {
                Expr::Variant(_) => Ok(()),
                _ => Err("`|=` wants a variant name on its right".to_string()),
            }
        }
        Expr::Bin(_, a, b) => {
            check_expr(a, src, outs, g)?;
            check_expr(b, src, outs, g)
        }
    }
}

/// The variant names a condition tests with `|=`, wherever they sit in it.
fn variants_of(e: &Expr, out: &mut BTreeSet<String>) {
    match e {
        Expr::Bin(BinOp::IsVariant, _, right) => {
            if let Expr::Variant(name) = &**right {
                out.insert(name.clone());
            }
        }
        Expr::Bin(_, a, b) => {
            variants_of(a, out);
            variants_of(b, out);
        }
        Expr::Not(x) => variants_of(x, out),
        Expr::Lit(_) | Expr::Local(_) | Expr::Variant(_) => {}
    }
}
