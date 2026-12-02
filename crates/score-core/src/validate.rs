//! Validation: ports, types, one edge per input, branch coverage.

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{Arg, BinOp, Expr, Graph, Guard, Node};
use crate::ops;
use crate::types::known_ty;
use crate::value::{Ty, Value, accepts, type_of};

/// An error that names a node is already navigable; one that names a line is
/// better when the node's name is the parser's own (`lit_3`, `print_1`).
fn place(line: usize, e: String) -> String {
    if line == 0 {
        e
    } else {
        format!("line {line}: {e}")
    }
}

pub fn validate(g: &Graph) -> Result<(), String> {
    let mut seen: BTreeSet<u64> = BTreeSet::new();
    validate_at(g, &mut seen)
}

/// A def's body is a graph like any other and gets the same checks — ports,
/// guards, what flows along an edge. It used to be checked only when the def
/// was used as a container, so a body reached by an ordinary call could pass
/// with a port that does not exist. `seen` keeps the snapshots each body
/// carries from being validated over and over.
fn validate_at(g: &Graph, seen: &mut BTreeSet<u64>) -> Result<(), String> {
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
            let (ins, outs) =
                ports(g, &n.op).ok_or_else(|| format!("unknown operator or def `{}`", n.op))?;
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
            for (port, arg) in &n.args {
                if ops::is_variadic(&n.op) {
                    if let Arg::Ref(r) = arg
                        && !by_name.contains_key(r.as_str())
                    {
                        return Err(unknown(g, r));
                    }
                    continue;
                }
                // `when` is the node's own condition, not a port: it is a Bool it
                // reads before it fires, and the parser already refused a def.
                if port == "when" {
                    let got = match arg {
                        Arg::Lit(v) => type_of(v),
                        Arg::Sub(_) => {
                            return Err(format!("`{}.when` takes a value, not a def", n.name));
                        }
                        Arg::Ref(r) => {
                            let rn = by_name.get(r.as_str()).ok_or_else(|| unknown(g, r))?;
                            known_ty(g, &by_name, rn, 0)
                        }
                    };
                    if !accepts(&Ty::Bool, &got) {
                        return Err(format!("`{}.when` wants Bool, got {}", n.name, got.name()));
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
                    Arg::Sub(_) => Ty::Any,
                    Arg::Ref(r) => {
                        let rn = by_name.get(r.as_str()).ok_or_else(|| unknown(g, r))?;
                        known_ty(g, &by_name, rn, 0)
                    }
                };
                if !accepts(want, &got) {
                    return Err(format!(
                        "`{}.{port}` wants {}, got {}",
                        n.name,
                        want.name(),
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
            let tty: Ty = if tn.op == "match" {
                if e.to.1 != "on" {
                    return Err(format!("`{}` only takes `on`", tn.name));
                }
                Ty::Any
            } else {
                let (ins, _) =
                    tports.ok_or_else(|| format!("unknown operator or def `{}`", tn.op))?;
                ins.iter()
                    .find(|(p, _)| *p == e.to.1)
                    .map(|(_, t)| t.clone())
                    .ok_or_else(|| {
                        format!(
                            "`{}` has no input port `{}`; it takes {}",
                            tn.op,
                            e.to.1,
                            ops::port_names(&ins)
                        )
                    })?
            };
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
                // `Any` — which is what makes a bad guard a reading error.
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
                check_expr(expr, &e.from.0, &names)?;
                // The types as well, since both sides are known here: a guard that
                // compares an Int port to a text, or that is not a Bool at all, used
                // to be accepted and then die at the first arrival with a message
                // naming no line. A reading error belongs to the reading.
                let ty = ty_of_expr(expr, &outs)?;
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
                // A constructor's arguments were checked by the parser.
                return Ok(());
            }
            if n.op == "match" {
                check_match(g, n, &by_name)?;
                return Ok(());
            }
            let (ins, outs) =
                ports(g, &n.op).ok_or_else(|| format!("unknown operator or def `{}`", n.op))?;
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
            for (port, arg) in &n.args {
                if ops::is_variadic(&n.op) {
                    if let Arg::Ref(r) = arg
                        && !by_name.contains_key(r.as_str())
                    {
                        return Err(unknown(g, r));
                    }
                    continue;
                }
                // `when` is the node's own condition, not a port: it is a Bool it
                // reads before it fires, and the parser already refused a def.
                if port == "when" {
                    let got = match arg {
                        Arg::Lit(v) => type_of(v),
                        Arg::Sub(_) => {
                            return Err(format!("`{}.when` takes a value, not a def", n.name));
                        }
                        Arg::Ref(r) => {
                            let rn = by_name.get(r.as_str()).ok_or_else(|| unknown(g, r))?;
                            known_ty(g, &by_name, rn, 0)
                        }
                    };
                    if !accepts(&Ty::Bool, &got) {
                        return Err(format!("`{}.when` wants Bool, got {}", n.name, got.name()));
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
                    Arg::Sub(_) => Ty::Any,
                    Arg::Ref(r) => {
                        let rn = by_name.get(r.as_str()).ok_or_else(|| unknown(g, r))?;
                        known_ty(g, &by_name, rn, 0)
                    }
                };
                if !accepts(want, &got) {
                    return Err(format!(
                        "`{}.{port}` wants {}, got {}",
                        n.name,
                        want.name(),
                        got.name()
                    ));
                }
            }
            Ok(())
        })();
        checked.map_err(|e| place(at, e))?;
    }

    for e in &g.edges {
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
        let tty: Ty = if tn.op == "match" {
            if e.to.1 != "on" {
                return Err(format!("`{}` only takes `on`", tn.name));
            }
            Ty::Any
        } else {
            let (ins, _) = tports.ok_or_else(|| format!("unknown operator or def `{}`", tn.op))?;
            ins.iter()
                .find(|(p, _)| *p == e.to.1)
                .map(|(_, t)| t.clone())
                .ok_or_else(|| {
                    format!(
                        "`{}` has no input port `{}`; it takes {}",
                        tn.op,
                        e.to.1,
                        ops::port_names(&ins)
                    )
                })?
        };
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
        if reaches(g, &e.to.0, &e.from.0) && !matches!(e.guard, Guard::When(_)) {
            return Err(place(
                e.line,
                format!(
                    "edge `{}.{}` -> `{}.{}` closes a ring; a back edge ends on its condition: `-[out < 3]->`",
                    e.from.0, e.from.1, e.to.0, e.to.1
                ),
            ));
        }
        if let Guard::When(expr) = &e.guard
            && let Some((_, outs)) = ports(g, &sn.op)
        {
            // The condition reads the port this edge leaves, and the checker's
            // own type for that node is the sharper one — `lit` is `Int`, not
            // `Any` — which is what makes a bad guard a reading error.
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
            check_expr(expr, &e.from.0, &names).map_err(|m| place(e.line, m))?;
            // The types as well, since both sides are known here: a guard that
            // compares an Int port to a text, or that is not a Bool at all, used
            // to be accepted and then die at the first arrival with a message
            // naming no line. A reading error belongs to the reading.
            let ty = ty_of_expr(expr, &outs).map_err(|m| place(e.line, m))?;
            if !accepts(&Ty::Bool, &ty) {
                return Err(place(
                    e.line,
                    format!("a condition must be Bool, got {}", ty.name()),
                ));
            }
        }
    }

    for n in &g.nodes {
        let at = n.line;
        let checked = (|| -> Result<(), String> {
            if g.ctors.contains_key(&n.op) || g.structs.contains_key(&n.op) || n.op == "match" {
                return Ok(());
            }
            let (ins, _) =
                ports(g, &n.op).ok_or_else(|| format!("unknown operator or def `{}`", n.op))?;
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
        if when && !fallback {
            return Err(place(
                at,
                format!(
                    "branch on `{}.{}` has conditions but no `[*]` arm",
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
    }

    // A body knows its own parameters and defs but not the program's declared
    // types, so it is checked against them rather than in isolation.
    for body in g.defs.values() {
        let mut sub = body.graph.clone();
        sub.sigs = g.sigs.clone();
        sub.ctors = g.ctors.clone();
        sub.structs = g.structs.clone();
        validate_at(&sub, seen)?;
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
    let Some(fields) = g.structs.get(&name) else {
        return Ok(());
    };
    if !fields.iter().any(|(f, _)| f == key) {
        let names: Vec<&str> = fields.iter().map(|(f, _)| f.as_str()).collect();
        return Err(format!(
            "`{}` reads `{key}`, which `{name}` does not have (it has {})",
            n.name,
            names.join(", ")
        ));
    }
    Ok(())
}

/// The ports of a node's operator: a built-in signature, or a def's declared
/// one — a call is a node like any other, so it answers the same questions.
type Ports = (Vec<(String, Ty)>, Vec<(String, Ty)>);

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

fn ty_of_expr(e: &Expr, outs: &[(String, Ty)]) -> Result<Ty, String> {
    fn dynamic(t: &Ty) -> bool {
        matches!(t, Ty::Any | Ty::Record | Ty::Union(_))
    }
    fn symbol(op: &BinOp) -> &'static str {
        match op {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "&&",
            BinOp::Or => "||",
        }
    }
    match e {
        Expr::Lit(v) => Ok(type_of(v)),
        Expr::Local(name) => outs
            .iter()
            .find(|(p, _)| p == name)
            .map(|(_, t)| t.clone())
            .ok_or_else(|| format!("`{name}` is not a port of the node")),
        Expr::Not(x) => {
            let t = ty_of_expr(x, outs)?;
            if !dynamic(&t) && !accepts(&Ty::Bool, &t) {
                return Err(format!("`!` wants Bool, got {}", t.name()));
            }
            Ok(Ty::Bool)
        }
        Expr::Bin(op, a, b) => {
            let ta = ty_of_expr(a, outs)?;
            let tb = ty_of_expr(b, outs)?;
            let known = !dynamic(&ta) && !dynamic(&tb);
            match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                    if known && !(accepts(&Ty::Int, &ta) && accepts(&Ty::Int, &tb)) {
                        return Err(format!(
                            "`{}` works on Int, got {} and {}",
                            symbol(op),
                            ta.name(),
                            tb.name()
                        ));
                    }
                    Ok(Ty::Int)
                }
                BinOp::And | BinOp::Or => {
                    if known && !(accepts(&Ty::Bool, &ta) && accepts(&Ty::Bool, &tb)) {
                        return Err(format!(
                            "`{}` wants Bool, got {} and {}",
                            symbol(op),
                            ta.name(),
                            tb.name()
                        ));
                    }
                    Ok(Ty::Bool)
                }
                BinOp::Eq | BinOp::Ne => Ok(Ty::Bool),
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                    let same = (accepts(&Ty::Int, &ta) && accepts(&Ty::Int, &tb))
                        || (accepts(&Ty::Text, &ta) && accepts(&Ty::Text, &tb));
                    if known && !same {
                        return Err(format!(
                            "`{}` compares Int with Int or Text with Text, got {} and {}",
                            symbol(op),
                            ta.name(),
                            tb.name()
                        ));
                    }
                    Ok(Ty::Bool)
                }
            }
        }
    }
}

fn check_expr(e: &Expr, src: &str, outs: &[String]) -> Result<(), String> {
    match e {
        Expr::Lit(_) => Ok(()),
        Expr::Local(name) => {
            if outs.iter().any(|p| p == name) {
                Ok(())
            } else {
                Err(format!(
                    "`{name}` is not a port of `{src}`: a condition reads the ports of the node the arrow leaves — `[out < 5]`, or `[out < LIMIT]` with `LIMIT` a `const`; another node's value is not there to read"
                ))
            }
        }
        Expr::Not(x) => check_expr(x, src, outs),
        Expr::Bin(_, a, b) => {
            check_expr(a, src, outs)?;
            check_expr(b, src, outs)
        }
    }
}
