//! What a node's output carries.
//!
//! This is a lookup, not inference: every answer is written down somewhere — a
//! port's declared type, a constructor's sum, a struct's fields, a match's arm
//! type. Both the parser (checking a call's arguments) and validation (checking
//! what flows along an edge) ask this same question, so there is one answer.

use std::collections::BTreeMap;

use crate::ast::{Arg, Graph, Node, SubGraph};
use crate::ops;
use crate::value::{Ty, Value, type_of};

fn arg_ty(
    g: &Graph,
    by_name: &BTreeMap<&str, &Node>,
    n: &Node,
    port: &str,
    depth: usize,
) -> Option<Ty> {
    match n.args.get(port)? {
        Arg::Lit(v) => Some(type_of(v)),
        Arg::Sub(_) => None,
        Arg::Ref(r) => by_name
            .get(r.as_str())
            .map(|rn| known_ty(g, by_name, rn, depth + 1)),
    }
}

/// What the body of a container node has to leave, with the node's own
/// bindings put in. `fold` says `T`, which this call binds from its
/// accumulator; a variable nothing bound is `Dyn`, and `Dyn` asks nothing.
pub fn body_want(g: &Graph, by_name: &BTreeMap<&str, &Node>, n: &Node) -> Option<Ty> {
    let want = ops::body_type(&n.op)?;
    let sig = ops::signature(&n.op)?;
    let mut env: BTreeMap<String, Ty> = BTreeMap::new();
    for (port, declared) in &sig.ins {
        if let Some(actual) = arg_ty(g, by_name, n, port, 0) {
            let _ = bind_vars(declared, &actual, port, ops::widens(&n.op), &mut env);
        }
    }
    let t = subst(&want, &env);
    if t == Ty::Dyn { None } else { Some(t) }
}

/// The type a container's inlined body leaves: its exit node's own type, read
/// in the body's graph. `None` when the body's exit is dynamic, which binds
/// nothing.
pub fn body_exit_ty(g: &Graph, sub: &SubGraph, depth: usize) -> Option<Ty> {
    let _ = g;
    let exit = sub.graph.nodes.iter().find(|x| x.name == sub.output.0)?;
    let inner: BTreeMap<&str, &Node> = sub
        .graph
        .nodes
        .iter()
        .map(|x| (x.name.as_str(), x))
        .collect();
    let t = known_ty(&sub.graph, &inner, exit, depth + 1);
    if t == Ty::Dyn { None } else { Some(t) }
}

/// Whether a type still has an open variable in it — after substitution, that
/// is the dynamic type, not a name to hand back to a reader.
fn has_var(t: &Ty) -> bool {
    match t {
        Ty::Var(_) => true,
        Ty::List(i) => has_var(i),
        Ty::Union(ms) => ms.iter().any(has_var),
        _ => false,
    }
}

/// Bind a def's open types to what the call site actually handed it. A `Dyn`
/// argument binds nothing: nothing static is known about it, and the variable
/// stays open until something tells it otherwise.
fn bind_vars(
    declared: &Ty,
    actual: &Ty,
    port: &str,
    widen: bool,
    env: &mut BTreeMap<String, Ty>,
) -> Result<(), String> {
    match (declared, actual) {
        (Ty::Var(v), a) if *a != Ty::Dyn => match env.get(v) {
            // An operator that widens says so: the two types become one union,
            // which is what the value is — `push` onto `List<Int>` with a Text
            // leaves a list holding both.
            Some(had) if had != a && widen => {
                let both = Ty::union(vec![had.clone(), a.clone()]);
                env.insert(v.clone(), both);
                Ok(())
            }
            Some(had) if had != a => Err(format!(
                "`{v}` is one type per call, and this one binds it to {} at `{port}` and to {} before that",
                a.name(),
                had.name()
            )),
            Some(_) => Ok(()),
            None => {
                env.insert(v.clone(), a.clone());
                Ok(())
            }
        },
        (Ty::List(d), Ty::List(a)) => bind_vars(d, a, port, widen, env),
        (Ty::Union(ms), a) => match ms.iter().find(|m| *m == a) {
            Some(m) => bind_vars(m, a, port, widen, env),
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

/// What a call site hands a def's open types: one map per call, built from the
/// arguments it was given. A variable bound to two different types is refused
/// here — `T` is one type per call, which is the whole of what it promises.
pub fn bind_call(
    g: &Graph,
    by_name: &BTreeMap<&str, &Node>,
    n: &Node,
    depth: usize,
) -> Result<BTreeMap<String, Ty>, String> {
    let mut env: BTreeMap<String, Ty> = BTreeMap::new();
    let Some((ins, _)) = g.sigs.get(&n.op) else {
        return Ok(env);
    };
    for (port, want) in ins {
        if let Some(actual) = arg_ty(g, by_name, n, port, depth) {
            bind_vars(want, &actual, port, false, &mut env)
                .map_err(|e| format!("`{}` ({}): {e}", n.name, n.op))?;
        }
    }
    Ok(env)
}

/// What a declared type is once the call site's bindings are put in. A
/// variable nothing bound is `Dyn`: the def promised to work for any type, and
/// this call did not say which.
fn subst(t: &Ty, env: &BTreeMap<String, Ty>) -> Ty {
    match t {
        Ty::Var(v) => env.get(v).cloned().unwrap_or(Ty::Dyn),
        Ty::List(inner) => Ty::List(Box::new(subst(inner, env))),
        Ty::Union(ms) => Ty::union(ms.iter().map(|m| subst(m, env)).collect()),
        other => other.clone(),
    }
}

pub fn field_ty(g: &Graph, by_name: &BTreeMap<&str, &Node>, n: &Node, depth: usize) -> Option<Ty> {
    let src = match n.args.get("r") {
        Some(Arg::Ref(r)) => r,
        _ => return None,
    };
    let key = match n.args.get("key") {
        Some(Arg::Lit(Value::Text(k))) => k,
        _ => return None,
    };
    let Ty::Named(name) = known_ty(g, by_name, by_name.get(src.as_str())?, depth + 1) else {
        return None;
    };
    if let Some(fields) = g.structs.get(&name) {
        return fields
            .iter()
            .find(|(f, _)| f == key)
            .map(|(_, t)| t.clone());
    }
    // A sum: the field is not one type but one per case that has it, and a
    // case that does not have it is a run that dies rather than a type. What
    // the read answers is the union of the types it can be — the same widening
    // a list of mixed elements gets — so a port below it is checked against
    // all of them instead of against nothing.
    let mut tys: Vec<Ty> = Vec::new();
    for c in g.ctors.values().filter(|c| c.sum == name) {
        if let Some((_, t)) = c.fields.iter().find(|(f, _)| f == key) {
            tys.push(t.clone());
        }
    }
    if tys.is_empty() {
        return None;
    }
    Some(Ty::union(tys))
}

/// Record the types the checker derived, so the listing can show them. Only the
/// ones the operator table does not already say: `add` is an `Int` by its
/// signature, and printing that on every line is noise — but a field read off a
/// struct, a list index, a pushed element or a container's result is something
/// the program decided, and a reader should not have to run `known_ty` in their
/// head to see it.
pub fn record_derived(g: &mut Graph) {
    let mut found: Vec<(String, Ty)> = Vec::new();
    {
        let by_name: BTreeMap<&str, &Node> = g.nodes.iter().map(|n| (n.name.as_str(), n)).collect();
        for n in &g.nodes {
            let from_table = ops::signature(&n.op).and_then(|sig| {
                sig.outs
                    .iter()
                    .find(|(p, _)| *p == n.out_port)
                    .map(|(_, t)| t.clone())
            });
            let derived = known_ty(g, &by_name, n, 0);
            // The table's silence about a type is worth breaking even when the
            // table says the same thing: `Dyn` is a fact about the value the
            // reader should see, not a default to leave out.
            if from_table.as_ref() != Some(&derived) || derived == Ty::Dyn {
                found.push((n.name.clone(), derived));
            }
        }
    }
    for (name, ty) in found {
        g.node_tys.insert(name, ty);
    }
    // A body is a graph of its own and answers from its own tables.
    let names: Vec<String> = g.defs.keys().cloned().collect();
    for name in names {
        if let Some(body) = g.defs.get_mut(&name) {
            record_derived(std::sync::Arc::make_mut(&mut body.graph));
        }
    }
}

/// What a node's output carries, as far as this graph can tell: a port type, a
/// constructor's sum, a struct, or a field read off one of those.
pub fn known_ty(g: &Graph, by_name: &BTreeMap<&str, &Node>, n: &Node, depth: usize) -> Ty {
    if depth > 4 {
        // Refs point at nodes written above, so this is a safety net rather
        // than a cycle; when it trips the honest answer is the dynamic one.
        return Ty::Dyn;
    }
    if let Some(t) = g.node_tys.get(&n.name) {
        return t.clone();
    }
    // A call's type is the def's declared output: the body does not add to it.
    if let Some((_, outs)) = g.sigs.get(&n.op)
        && let Some((_, declared)) = outs.iter().find(|(p, _)| *p == n.out_port)
    {
        // A generic def is read at the call site: the arguments bind the open
        // types, and the exit is the declaration with those bindings in it.
        // A conflict is reported by validate; here the first binding stands.
        let env = bind_call(g, by_name, n, depth).unwrap_or_default();
        let subst_env = env.clone();
        let t = subst(declared, &env);
        if t != Ty::Dyn {
            return t;
        }
        // The header left the type out (`-> (result)`), so the body's exit is
        // the answer: a def that adds two Ints carries an Int whether or not
        // anyone wrote it down.
        if let Some(body) = g.defs.get(&n.op)
            && let Some((node, _port)) = body.outs.iter().find(|(p, _)| *p == n.out_port)
            && let Some(exit) = body.graph.nodes.iter().find(|x| x.name == *node)
        {
            let inner: BTreeMap<&str, &Node> = body
                .graph
                .nodes
                .iter()
                .map(|x| (x.name.as_str(), x))
                .collect();
            // The body answers in its own open types, so the call site's
            // bindings go in here too: an `at` off `List<T>` is `T`, and what
            // that is only the arguments of this call say.
            let t = subst(&known_ty(&body.graph, &inner, exit, depth + 1), &subst_env);
            if t != Ty::Dyn {
                return t;
            }
        }
    }
    // A literal knows its own type, so `lit(value: 5)` is an Int rather than
    // the dynamic type: a port that wants a Bool is then refused while the
    // program is read, not when the node is about to fire.
    if n.op == "lit"
        && let Some(Arg::Lit(v)) = n.args.get("value")
    {
        return type_of(v);
    }
    // `cat` gives back what both sides are — two texts make a text, two lists
    // make a list — while the table can only say "either". Narrow it where
    // both inputs are known.
    if n.op == "cat"
        && let (Some(a), Some(b)) = (
            arg_ty(g, by_name, n, "a", depth),
            arg_ty(g, by_name, n, "b", depth),
        )
    {
        if a == b && a != Ty::Dyn {
            return a;
        }
        // Two lists of different element types still make one list, and the
        // elements widen to what either side holds — the same list a literal
        // written `[1, "x"]` is. Falling through to the table would answer the
        // union of the two whole types (`List<Dyn> | Text`), which says the
        // result might be a text: the checker would then refuse to hand it to
        // any list port, when the only thing that can fail is what the list
        // holds, and it fails there with the element named.
        if let (Ty::List(x), Ty::List(y)) = (&a, &b) {
            return Ty::List(Box::new(Ty::union(vec![(**x).clone(), (**y).clone()])));
        }
        // One text and one list stay the union of what they are, which is what
        // the table says only in outline (`List<Dyn> | Text`): naming the list
        // the program actually has is the difference between a reader seeing
        // `List<Int> | Text` and wondering where an unknown list came from.
        if a != Ty::Dyn && b != Ty::Dyn {
            return Ty::union(vec![a, b]);
        }
    }
    // A field read is checked before the operator table: what a field holds
    // depends on which case the value is, and the table says `Dyn`.
    if n.op == "get" {
        return field_ty(g, by_name, n, depth).unwrap_or(Ty::Dyn);
    }
    if let Some(sig) = ops::signature(&n.op)
        && let Some((_, declared)) = sig.outs.iter().find(|(p, _)| *p == n.out_port)
    {
        // An operator's open types work the same way a def's do: `at` says
        // `xs: List<T> -> T`, so the element type comes from the argument, and
        // a table that finally says what it promises needs no derivation here.
        let mut env: BTreeMap<String, Ty> = BTreeMap::new();
        for (port, want) in &sig.ins {
            if let Some(actual) = arg_ty(g, by_name, n, port, depth) {
                let _ = bind_vars(want, &actual, port, ops::widens(&n.op), &mut env);
            }
        }
        // A container's body is the other half of what it promises: `map`
        // leaves a `U`, so the result holds whatever the body's exit carries —
        // declared in the def's header, or worked out from the body itself.
        if let Some(want) = ops::body_type(&n.op)
            && let Some(Arg::Sub(sub)) = n.args.get("f")
        {
            let declared_exit = g
                .sigs
                .get(&sub.def)
                .and_then(|(_, o)| o.first())
                .map(|(_, t)| t.clone())
                .filter(|t| *t != Ty::Dyn);
            let exit = declared_exit.or_else(|| body_exit_ty(g, sub, depth));
            if let Some(exit) = exit {
                let _ = bind_vars(&want, &exit, "f", false, &mut env);
            }
        }
        let t = subst(declared, &env);
        if !has_var(&t) {
            return t;
        }
    }
    if let Some(c) = g.ctors.get(&n.op) {
        return Ty::Named(c.sum.clone());
    }
    if g.structs.contains_key(&n.op) {
        return Ty::Named(n.op.clone());
    }
    // A method the host described: its declared return type is the node's type,
    // because the binding is what implements it (`recall` returning
    // `List<Text>` makes `len(x: hits)` checkable).
    if let Some(t) = g.method_tys.get(&n.op) {
        return t.clone();
    }
    // A method nobody described: what it carries is the binding's business,
    // and that is the dynamic type — not a shrug that makes every port accept
    // it.
    Ty::Dyn
}
