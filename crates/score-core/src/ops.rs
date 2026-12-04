//! The operator table for the first slice.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::value::{Ty, Value, type_of};

pub struct Sig {
    pub ins: Vec<(&'static str, Ty)>,
    pub outs: Vec<(&'static str, Ty)>,
}

/// The operator table is built at first use instead of being declared as
/// statics: a port type such as `List<Int>` owns its element type, and a const
/// slice cannot hold one.
fn table() -> &'static BTreeMap<&'static str, Sig> {
    static TABLE: OnceLock<BTreeMap<&'static str, Sig>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let entries: Vec<(&'static str, Sig)> = vec![
            (
                "lit",
                Sig {
                    ins: vec![("value", Ty::Dyn)],
                    outs: vec![("out", Ty::Dyn)],
                },
            ),
            (
                "add",
                Sig {
                    ins: vec![("a", Ty::Int), ("b", Ty::Int)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "sub",
                Sig {
                    ins: vec![("a", Ty::Int), ("b", Ty::Int)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "mul",
                Sig {
                    ins: vec![("a", Ty::Int), ("b", Ty::Int)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "min",
                Sig {
                    ins: vec![("a", Ty::Int), ("b", Ty::Int)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "max",
                Sig {
                    ins: vec![("a", Ty::Int), ("b", Ty::Int)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "abs",
                Sig {
                    ins: vec![("x", Ty::Int)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "div",
                Sig {
                    ins: vec![("a", Ty::Int), ("b", Ty::Int)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "mod",
                Sig {
                    ins: vec![("a", Ty::Int), ("b", Ty::Int)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "upper",
                Sig {
                    ins: vec![("text", Ty::Text)],
                    outs: vec![("out", Ty::Text)],
                },
            ),
            (
                "trim",
                Sig {
                    ins: vec![("text", Ty::Text)],
                    outs: vec![("out", Ty::Text)],
                },
            ),
            (
                "split",
                Sig {
                    ins: vec![("text", Ty::Text), ("on", Ty::Text)],
                    outs: vec![("out", Ty::List(Box::new(Ty::Text)))],
                },
            ),
            (
                "replace",
                Sig {
                    ins: vec![("text", Ty::Text), ("from", Ty::Text), ("to", Ty::Text)],
                    outs: vec![("out", Ty::Text)],
                },
            ),
            (
                "contains",
                Sig {
                    ins: vec![("text", Ty::Text), ("needle", Ty::Text)],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "len",
                Sig {
                    ins: vec![("x", Ty::union(vec![Ty::Text, Ty::List(Box::new(Ty::Dyn))]))],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "rand",
                Sig {
                    ins: vec![("sides", Ty::Int)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            // Not a step: the value comes from the run, not from an argument
            // list. Its type is the declaration's, which lives on the node.
            (
                "input",
                Sig {
                    ins: vec![],
                    outs: vec![("out", Ty::Dyn)],
                },
            ),
            (
                "print",
                Sig {
                    ins: vec![("value", Ty::Dyn)],
                    outs: vec![("out", Ty::Unit)],
                },
            ),
            (
                "range",
                Sig {
                    ins: vec![("n", Ty::Int), ("from", Ty::Int), ("step", Ty::Int)],
                    outs: vec![("out", Ty::List(Box::new(Ty::Int)))],
                },
            ),
            (
                "sum",
                Sig {
                    ins: vec![("xs", Ty::List(Box::new(Ty::Dyn)))],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            (
                "join",
                Sig {
                    ins: vec![("xs", Ty::List(Box::new(Ty::Dyn))), ("sep", Ty::Text)],
                    outs: vec![("out", Ty::Text)],
                },
            ),
            (
                "sort",
                Sig {
                    ins: vec![("xs", Ty::List(Box::new(Ty::Var("T".into()))))],
                    outs: vec![("out", Ty::List(Box::new(Ty::Var("T".into()))))],
                },
            ),
            (
                "reverse",
                Sig {
                    ins: vec![("xs", Ty::List(Box::new(Ty::Var("T".into()))))],
                    outs: vec![("out", Ty::List(Box::new(Ty::Var("T".into()))))],
                },
            ),
            (
                "take",
                Sig {
                    ins: vec![
                        ("xs", Ty::List(Box::new(Ty::Var("T".into())))),
                        ("n", Ty::Int),
                    ],
                    outs: vec![("out", Ty::List(Box::new(Ty::Var("T".into()))))],
                },
            ),
            (
                "drop",
                Sig {
                    ins: vec![
                        ("xs", Ty::List(Box::new(Ty::Var("T".into())))),
                        ("n", Ty::Int),
                    ],
                    outs: vec![("out", Ty::List(Box::new(Ty::Var("T".into()))))],
                },
            ),
            (
                "at",
                Sig {
                    ins: vec![
                        ("xs", Ty::List(Box::new(Ty::Var("T".into())))),
                        ("index", Ty::Int),
                    ],
                    outs: vec![("out", Ty::Var("T".into()))],
                },
            ),
            (
                "param",
                Sig {
                    ins: vec![],
                    outs: vec![],
                },
            ),
            (
                "map",
                Sig {
                    ins: vec![
                        ("f", Ty::Dyn),
                        ("xs", Ty::List(Box::new(Ty::Var("T".into())))),
                    ],
                    outs: vec![("out", Ty::List(Box::new(Ty::Var("U".into()))))],
                },
            ),
            (
                "sort_by",
                Sig {
                    ins: vec![
                        ("f", Ty::Dyn),
                        ("xs", Ty::List(Box::new(Ty::Var("T".into())))),
                    ],
                    outs: vec![("out", Ty::List(Box::new(Ty::Var("T".into()))))],
                },
            ),
            (
                "group_by",
                Sig {
                    ins: vec![
                        ("f", Ty::Dyn),
                        ("xs", Ty::List(Box::new(Ty::Var("T".into())))),
                    ],
                    // One record per key, each carrying the key and its items.
                    outs: vec![("out", Ty::List(Box::new(Ty::Record)))],
                },
            ),
            (
                "fold",
                Sig {
                    ins: vec![
                        ("f", Ty::Dyn),
                        ("acc", Ty::Var("T".into())),
                        ("xs", Ty::List(Box::new(Ty::Var("T".into())))),
                    ],
                    outs: vec![("out", Ty::Var("T".into()))],
                },
            ),
            (
                "filter",
                Sig {
                    ins: vec![
                        ("f", Ty::Dyn),
                        ("xs", Ty::List(Box::new(Ty::Var("T".into())))),
                    ],
                    outs: vec![("out", Ty::List(Box::new(Ty::Var("T".into()))))],
                },
            ),
            (
                "any",
                Sig {
                    ins: vec![("f", Ty::Dyn), ("xs", Ty::List(Box::new(Ty::Dyn)))],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "all",
                Sig {
                    ins: vec![("f", Ty::Dyn), ("xs", Ty::List(Box::new(Ty::Dyn)))],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "gt",
                Sig {
                    ins: vec![("a", Ty::Dyn), ("b", Ty::Dyn)],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "collect",
                Sig {
                    ins: vec![("x", Ty::Dyn), ("n", Ty::Int)],
                    outs: vec![("out", Ty::List(Box::new(Ty::Dyn)))],
                },
            ),
            (
                "zip",
                Sig {
                    ins: vec![("a", Ty::Dyn), ("b", Ty::Dyn)],
                    outs: vec![("out", Ty::Record)],
                },
            ),
            (
                "select",
                Sig {
                    ins: vec![
                        ("cond", Ty::Bool),
                        ("then", Ty::Var("T".into())),
                        ("else", Ty::Var("T".into())),
                    ],
                    outs: vec![("out", Ty::Var("T".into()))],
                },
            ),
            (
                "lt",
                Sig {
                    ins: vec![("a", Ty::Dyn), ("b", Ty::Dyn)],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "le",
                Sig {
                    ins: vec![("a", Ty::Dyn), ("b", Ty::Dyn)],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "ge",
                Sig {
                    ins: vec![("a", Ty::Dyn), ("b", Ty::Dyn)],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "ne",
                Sig {
                    ins: vec![("a", Ty::Dyn), ("b", Ty::Dyn)],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "not",
                Sig {
                    ins: vec![("b", Ty::Bool)],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "eq",
                Sig {
                    ins: vec![("a", Ty::Dyn), ("b", Ty::Dyn)],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "record",
                Sig {
                    ins: vec![],
                    outs: vec![("out", Ty::Record)],
                },
            ),
            (
                "get",
                Sig {
                    ins: vec![("r", Ty::Dyn), ("key", Ty::Text)],
                    outs: vec![("out", Ty::Dyn)],
                },
            ),
            (
                "tag",
                Sig {
                    ins: vec![("v", Ty::Dyn)],
                    outs: vec![("out", Ty::Text)],
                },
            ),
            // The dynamic side: an object of unknown shape. Its keys only have
            // to be Text values, not names in the source.
            (
                "put",
                Sig {
                    ins: vec![("r", Ty::Record), ("key", Ty::Text), ("value", Ty::Dyn)],
                    outs: vec![("out", Ty::Record)],
                },
            ),
            (
                "del",
                Sig {
                    ins: vec![("r", Ty::Record), ("key", Ty::Text)],
                    outs: vec![("out", Ty::Record)],
                },
            ),
            (
                "keys",
                Sig {
                    ins: vec![("r", Ty::Record)],
                    outs: vec![("out", Ty::List(Box::new(Ty::Text)))],
                },
            ),
            (
                "has",
                Sig {
                    ins: vec![("r", Ty::Record), ("key", Ty::Text)],
                    outs: vec![("out", Ty::Bool)],
                },
            ),
            (
                "push",
                Sig {
                    ins: vec![
                        ("xs", Ty::List(Box::new(Ty::Var("T".into())))),
                        ("v", Ty::Var("T".into())),
                    ],
                    outs: vec![("out", Ty::List(Box::new(Ty::Var("T".into()))))],
                },
            ),
            (
                "cat",
                Sig {
                    ins: vec![
                        ("a", Ty::union(vec![Ty::Text, Ty::List(Box::new(Ty::Dyn))])),
                        ("b", Ty::union(vec![Ty::Text, Ty::List(Box::new(Ty::Dyn))])),
                    ],
                    outs: vec![(
                        "out",
                        Ty::union(vec![Ty::Text, Ty::List(Box::new(Ty::Dyn))]),
                    )],
                },
            ),
            (
                "to_text",
                Sig {
                    ins: vec![("v", Ty::Dyn)],
                    outs: vec![("out", Ty::Text)],
                },
            ),
            (
                "to_int",
                Sig {
                    ins: vec![("text", Ty::Text)],
                    outs: vec![("out", Ty::Int)],
                },
            ),
            // A name is a step. Where an alias would go — `b = a` — there is
            // nothing for the journal, the renderer or a resume to key on, so a
            // value that has to be handed along unchanged gets a node that says
            // so.
            (
                "id",
                Sig {
                    ins: vec![("v", Ty::Var("T".into()))],
                    outs: vec![("out", Ty::Var("T".into()))],
                },
            ),
            // A tee with a second door: the value goes on out, and the engine
            // hands a copy to whoever is watching the run (ADR-0012 §1). The
            // second door is the engine's, not the operator's — `apply` is the
            // identity here, because a pure function has no sink to write to.
            (
                "yield",
                Sig {
                    ins: vec![("v", Ty::Var("T".into()))],
                    outs: vec![("out", Ty::Var("T".into()))],
                },
            ),
            // Out the other door: the boundary reads JSON (the entry, the
            // journal), and this is what lets a program answer in it.
            (
                "to_json",
                Sig {
                    ins: vec![("v", Ty::Dyn)],
                    outs: vec![("out", Ty::Text)],
                },
            ),
        ];
        entries.into_iter().collect()
    })
}

/// An operator that takes its arguments as fields rather than as named ports.
/// Ports a node may leave unwired, taking their default instead of waiting for
/// an edge. This is what keeps `range` one name when it grew `from` and
/// `step`: an optional argument is cheaper to carry than a second operator.
pub fn optional(op: &str) -> &'static [&'static str] {
    match op {
        "range" => &["from", "step"],
        _ => &[],
    }
}

pub fn is_variadic(op: &str) -> bool {
    op == "record"
}

/// Operators that run a def per element: their `f` may declare parameters past
/// the element (`fold`'s accumulator counts as one), and those are bound by
/// name at the call site.
/// The ports a step takes, for an error that should say what it does take: a
/// wrong port name is a typo, and the fix is usually to see the right one.
pub fn port_names<T: std::fmt::Display>(ins: &[(T, Ty)]) -> String {
    if ins.is_empty() {
        "none".to_string()
    } else {
        ins.iter()
            .map(|(p, _)| format!("`{p}`"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Every operator the table holds, in order. `input` and `param` are node kinds
/// rather than things a step computes, and a container is handled outside the
/// table, so the list in the README is this without those two.
pub fn names() -> Vec<&'static str> {
    table().keys().copied().collect()
}

/// What a container declares about its body, besides the ports the table
/// gives it: how many values the body is seeded with, and what it has to
/// leave.
///
/// These were three matches in three places — `is_container`, the parser's
/// arity, and `body_type` — so a new container could land in two of them and
/// say nothing about the third, and the type it forgot would quietly fall back
/// to `Dyn`. One table, so there is one place to add a container; only
/// `exec::run_container` is separate, because that part is an algorithm rather
/// than a fact.
pub struct Container {
    /// Values the body is seeded with: the element, plus `fold`'s accumulator.
    pub arity: usize,
    /// What the body has to leave; `None` for a container that takes no body.
    pub leaves: Option<Ty>,
}

/// The containers that take a body. `zip` and `collect` change when a node is
/// ready instead of running anything per element, so they are not here.
fn containers() -> &'static BTreeMap<&'static str, Container> {
    static TABLE: OnceLock<BTreeMap<&'static str, Container>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t: BTreeMap<&'static str, Container> = BTreeMap::new();
        t.insert(
            "map",
            Container {
                arity: 1,
                leaves: Some(Ty::Var("U".to_string())),
            },
        );
        t.insert(
            "fold",
            Container {
                arity: 2,
                leaves: Some(Ty::Var("T".to_string())),
            },
        );
        for op in ["filter", "any", "all"] {
            t.insert(
                op,
                Container {
                    arity: 1,
                    leaves: Some(Ty::Bool),
                },
            );
        }
        for op in ["sort_by", "group_by"] {
            t.insert(
                op,
                Container {
                    arity: 1,
                    leaves: Some(Ty::union(vec![Ty::Int, Ty::Text])),
                },
            );
        }
        t
    })
}

pub fn container(op: &str) -> Option<&'static Container> {
    containers().get(op)
}

/// Every container that takes a body, in order.
pub fn container_names() -> Vec<&'static str> {
    containers().keys().copied().collect()
}

pub fn is_container(op: &str) -> bool {
    container(op).is_some()
}

/// What the body of a container operator has to leave. This is the rule the
/// run enforces (`\`filter\` wants a Bool from the body, got Int`) said once,
/// where a reader can see it while the program is being read:
///
/// - `map` leaves `U`, which is what the result holds;
/// - `fold` leaves the accumulator's type, so the next round's `acc` is that;
/// - `filter`, `any`, `all` decide, so they leave a `Bool`;
/// - `sort_by` and `group_by` key, so they leave an `Int` or a `Text`.
///
/// A body that leaves anything else is refused at the port, and no operator
/// states it twice.
pub fn body_type(op: &str) -> Option<Ty> {
    container(op).and_then(|c| c.leaves.clone())
}

/// Whether an open type may take more than one type in a single node. `push`
/// onto a list of Ints adds a Text and the list then holds both; `select` hands
/// on one of two values and is not narrowed to which. A def does not widen: `T`
/// is one type per call there, and two bindings are a mistake.
pub fn widens(op: &str) -> bool {
    matches!(op, "push" | "select")
}

pub fn signature(op: &str) -> Option<&'static Sig> {
    table().get(op)
}

pub fn default_in(sig: &Sig) -> Option<&'static str> {
    if sig.ins.len() == 1 {
        return Some(sig.ins[0].0);
    }
    sig.ins
        .iter()
        .find(|(name, _)| *name == "in")
        .map(|(name, _)| *name)
}

pub fn default_out(sig: &Sig) -> Option<&'static str> {
    if sig.outs.len() == 1 {
        return Some(sig.outs[0].0);
    }
    sig.outs
        .iter()
        .find(|(name, _)| *name == "out")
        .map(|(name, _)| *name)
}

pub fn apply(op: &str, args: &BTreeMap<&str, Value>) -> Result<Value, String> {
    let get = |port: &str| {
        args.get(port)
            .cloned()
            .ok_or_else(|| format!("`{op}` is missing its `{port}` input"))
    };
    match op {
        "lit" => Ok(get("value")?),
        // Integers are i64 and the operations are checked: a policy that
        // overflows has a wrong number, and carrying on with a wrapped one
        // would be worse than stopping. In a debug build plain `+` would panic
        // instead, so the same program would behave differently per profile.
        "add" => {
            let a = as_int(op, "a", &get("a")?)?;
            let b = as_int(op, "b", &get("b")?)?;
            a.checked_add(b)
                .map(Value::Int)
                .ok_or_else(|| format!("`add` overflows: {a} + {b}"))
        }
        "min" => {
            let a = as_int(op, "a", &get("a")?)?;
            let b = as_int(op, "b", &get("b")?)?;
            Ok(Value::Int(a.min(b)))
        }
        "max" => {
            let a = as_int(op, "a", &get("a")?)?;
            let b = as_int(op, "b", &get("b")?)?;
            Ok(Value::Int(a.max(b)))
        }
        // `abs` is checked like the rest: the one integer whose absolute value
        // does not fit is reported instead of wrapping to itself.
        "abs" => {
            let x = as_int(op, "x", &get("x")?)?;
            x.checked_abs()
                .map(Value::Int)
                .ok_or_else(|| format!("`abs` overflows: {x}"))
        }
        "sub" => {
            let a = as_int(op, "a", &get("a")?)?;
            let b = as_int(op, "b", &get("b")?)?;
            a.checked_sub(b)
                .map(Value::Int)
                .ok_or_else(|| format!("`sub` overflows: {a} - {b}"))
        }
        "mul" => {
            let a = as_int(op, "a", &get("a")?)?;
            let b = as_int(op, "b", &get("b")?)?;
            a.checked_mul(b)
                .map(Value::Int)
                .ok_or_else(|| format!("`mul` overflows: {a} * {b}"))
        }
        "div" => {
            let a = as_int(op, "a", &get("a")?)?;
            let b = as_int(op, "b", &get("b")?)?;
            if b == 0 {
                return Err(format!("`div` by zero: {a} / {b}"));
            }
            a.checked_div(b)
                .map(Value::Int)
                .ok_or_else(|| format!("`div` overflows: {a} / {b}"))
        }
        "mod" => {
            let a = as_int(op, "a", &get("a")?)?;
            let b = as_int(op, "b", &get("b")?)?;
            if b == 0 {
                return Err(format!("`mod` by zero: {a} % {b}"));
            }
            a.checked_rem(b)
                .map(Value::Int)
                .ok_or_else(|| format!("`mod` overflows: {a} % {b}"))
        }
        "upper" => {
            let v = get("text")?;
            Ok(Value::Text(as_text(op, "text", &v)?.to_uppercase()))
        }
        "trim" => {
            let v = get("text")?;
            Ok(Value::Text(as_text(op, "text", &v)?.trim().to_string()))
        }
        "split" => {
            let v = get("text")?;
            let on = get("on")?;
            let text = as_text(op, "text", &v)?;
            let on = as_text(op, "on", &on)?;
            if on.is_empty() {
                return Err("`split` needs something to split on".to_string());
            }
            // An empty text is one empty piece, not zero pieces: the result
            // always joins back to the input.
            Ok(Value::List(
                text.split(on).map(|s| Value::Text(s.to_string())).collect(),
            ))
        }
        "replace" => {
            let v = get("text")?;
            let from = get("from")?;
            let to = get("to")?;
            let text = as_text(op, "text", &v)?;
            let from = as_text(op, "from", &from)?;
            let to = as_text(op, "to", &to)?;
            if from.is_empty() {
                return Err("`replace` needs something to find".to_string());
            }
            Ok(Value::Text(text.replace(from, to)))
        }
        "contains" => {
            let v = get("text")?;
            let needle = get("needle")?;
            let text = as_text(op, "text", &v)?;
            let needle = as_text(op, "needle", &needle)?;
            Ok(Value::Bool(text.contains(needle)))
        }
        "len" => {
            // One question, two shapes: how many characters, how many items.
            let v = get("x")?;
            match &v {
                Value::Text(t) => Ok(Value::Int(t.chars().count() as i64)),
                Value::List(items) => Ok(Value::Int(items.len() as i64)),
                other => Err(format!(
                    "`len` wants a Text or a List, got {}",
                    type_of(other).name()
                )),
            }
        }
        "input" => Err("`input` is not a step: its value is what the run was given".to_string()),
        "rand" => {
            let v = get("sides")?;
            let sides = match v {
                Value::Int(n) if n > 0 => n as u64,
                // The value, not its type: `got Int` says nothing a reader did
                // not already know, and `0` is the thing to look at.
                other => {
                    return Err(format!("`rand.sides` wants a positive Int, got {other:?}"));
                }
            };
            Ok(Value::Int((next_u64() % sides) as i64 + 1))
        }
        "print" => {
            let v = get("value")?;
            println!("print: {v}");
            Ok(Value::Unit)
        }
        "range" => {
            let n = as_int(op, "n", &get("n")?)?;
            if n < 0 {
                return Err("`range` wants a count that is not negative".to_string());
            }
            // `from` and `step` are optional: unwired, the range starts at 0
            // and goes up by one, which is what it did before it had them.
            let from = match args.get("from") {
                Some(v) => as_int(op, "from", v)?,
                None => 0,
            };
            let step = match args.get("step") {
                Some(v) => as_int(op, "step", v)?,
                None => 1,
            };
            if step == 0 {
                return Err("`range` wants a step that is not zero".to_string());
            }
            let mut out = Vec::new();
            let mut n = n;
            let mut cur = from;
            while n > 0 {
                out.push(Value::Int(cur));
                cur = cur
                    .checked_add(step)
                    .ok_or_else(|| format!("`range` overflows at {cur} + {step}"))?;
                n -= 1;
            }
            Ok(Value::List(out))
        }
        "sum" => {
            let xs = get("xs")?;
            let mut total = 0i64;
            for v in as_list(op, "xs", &xs)? {
                let n = as_int(op, "xs element", v)?;
                total = total
                    .checked_add(n)
                    .ok_or_else(|| format!("`sum` overflows at {total} + {n}"))?;
            }
            Ok(Value::Int(total))
        }
        "join" => {
            let xs = get("xs")?;
            let sep = get("sep")?;
            let sep = as_text(op, "sep", &sep)?;
            let parts: Vec<String> = as_list(op, "xs", &xs)?
                .iter()
                .map(|v| v.to_string())
                .collect();
            Ok(Value::Text(parts.join(sep)))
        }
        "sort" => {
            let xs = get("xs")?;
            let items = as_list(op, "xs", &xs)?;
            let mut out = items.clone();
            if out.iter().all(|v| matches!(v, Value::Int(_))) {
                out.sort_by_key(|v| match v {
                    Value::Int(n) => *n,
                    _ => 0,
                });
            } else if out.iter().all(|v| matches!(v, Value::Text(_))) {
                out.sort_by_key(|v| match v {
                    Value::Text(s) => s.clone(),
                    _ => String::new(),
                });
            } else {
                return Err("`sort` orders a list of Int or of Text, not a mix".to_string());
            }
            Ok(Value::List(out))
        }
        "reverse" => {
            let xs = get("xs")?;
            let items = as_list(op, "xs", &xs)?;
            Ok(Value::List(items.iter().rev().cloned().collect()))
        }
        // A negative count is a typo, not a request for an empty list or the
        // whole one: `take(-1)` used to answer `[]` and `drop(-1)` the lot, the
        // same silence `range` refuses.
        "take" | "drop" => {
            let xs = get("xs")?;
            let n = as_int(op, "n", &get("n")?)?;
            if n < 0 {
                return Err(format!("`{op}` wants a count that is not negative"));
            }
            let items = as_list(op, "xs", &xs)?;
            Ok(Value::List(if op == "take" {
                items.iter().take(n as usize).cloned().collect()
            } else {
                items.iter().skip(n as usize).cloned().collect()
            }))
        }
        "at" => {
            let xs = get("xs")?;
            let index = as_int(op, "index", &get("index")?)?;
            let items = as_list(op, "xs", &xs)?;
            if index < 0 || index as usize >= items.len() {
                return Err(format!(
                    "`at` index {index} is outside a list of {}",
                    items.len()
                ));
            }
            Ok(items[index as usize].clone())
        }
        "collect" => Err("`collect` is driven by the runtime, not by `apply`".to_string()),
        "zip" => {
            let mut pair: BTreeMap<String, Value> = BTreeMap::new();
            pair.insert("a".to_string(), get("a")?);
            pair.insert("b".to_string(), get("b")?);
            Ok(Value::Record(pair))
        }
        "select" => {
            let cond = get("cond")?;
            match cond {
                Value::Bool(true) => get("then"),
                Value::Bool(false) => get("else"),
                other => Err(format!(
                    "`select.cond` wants a Bool, got {}",
                    type_of(&other).name()
                )),
            }
        }
        "lt" | "le" | "ge" | "ne" => {
            let a = get("a")?;
            let b = get("b")?;
            let ord = match (&a, &b) {
                (Value::Int(x), Value::Int(y)) => x.cmp(y),
                (Value::Text(x), Value::Text(y)) => x.cmp(y),
                _ => {
                    return Err(format!(
                        "`{op}` compares Int or Text, got {} and {}",
                        type_of(&a).name(),
                        type_of(&b).name()
                    ));
                }
            };
            let out = match op {
                "lt" => ord == std::cmp::Ordering::Less,
                "le" => ord != std::cmp::Ordering::Greater,
                "ge" => ord != std::cmp::Ordering::Less,
                _ => ord != std::cmp::Ordering::Equal,
            };
            Ok(Value::Bool(out))
        }
        // Conjunction and disjunction are the graph's, not an operator's: a node
        // with two inputs fires when both have arrived (`and`), and a port with
        // two in-edges takes each arrival as its own turn (`or`). What is left
        // is negation, which has no shape in the graph.
        "not" => Ok(Value::Bool(!as_bool(op, "b", &get("b")?)?)),
        "gt" => {
            let a = get("a")?;
            let b = get("b")?;
            match (&a, &b) {
                (Value::Int(x), Value::Int(y)) => Ok(Value::Bool(x > y)),
                (Value::Text(x), Value::Text(y)) => Ok(Value::Bool(x > y)),
                _ => Err(format!(
                    "`gt` compares Int or Text, got {} and {}",
                    type_of(&a).name(),
                    type_of(&b).name()
                )),
            }
        }
        "eq" => Ok(Value::Bool(get("a")? == get("b")?)),
        "record" => {
            let mut fields = BTreeMap::new();
            for (name, v) in args {
                fields.insert((*name).to_string(), v.clone());
            }
            Ok(Value::Record(fields))
        }
        "get" => {
            let r = get("r")?;
            let k = get("key")?;
            let key = as_text(op, "key", &k)?;
            match &r {
                Value::Record(fields) | Value::Variant { fields, .. } => fields
                    .get(key)
                    .cloned()
                    .ok_or_else(|| format!("`get`: the record has no field `{key}`")),
                other => Err(format!(
                    "`get.r` wants Record, got {}",
                    type_of(other).name()
                )),
            }
        }
        _ if is_container(op) => Err(format!(
            "`{op}` runs a def per element and is driven by the runtime, not by `apply`"
        )),
        "param" => Err("a parameter is seeded by the runtime, it never fires".to_string()),
        "push" => {
            let xs = get("xs")?;
            let Value::List(items) = &xs else {
                return Err(format!("`push` wants a list, got {}", type_of(&xs).name()));
            };
            let mut out = items.clone();
            out.push(get("v")?);
            Ok(Value::List(out))
        }
        "cat" => {
            let a = get("a")?;
            let b = get("b")?;
            // Joined end to end, whichever of the two shapes it is.
            if let (Value::Text(x), Value::Text(y)) = (&a, &b) {
                return Ok(Value::Text(format!("{x}{y}")));
            }
            let (Value::List(x), Value::List(y)) = (&a, &b) else {
                return Err(format!(
                    "`cat` joins two texts or two lists, got {} and {}",
                    type_of(&a).name(),
                    type_of(&b).name()
                ));
            };
            let mut out = x.clone();
            out.extend(y.iter().cloned());
            Ok(Value::List(out))
        }
        "id" => get("v"),
        // The value is the answer; the Yield record is written by the engine,
        // which is the only party that has the journal.
        "yield" => get("v"),
        "to_text" => Ok(Value::Text(get("v")?.to_string())),
        // The same encoding the journal writes, so what a program answers can be
        // read back by `--in` and by a resume.
        "to_json" => Ok(Value::Text(get("v")?.to_json())),
        "to_int" => {
            let t = get("text")?;
            let s = as_text(op, "text", &t)?;
            s.trim()
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|_| format!("`to_int` cannot read `{s}` as an integer"))
        }
        "put" => {
            let r = get("r")?;
            let kv = get("key")?;
            let key = as_text(op, "key", &kv)?;
            let Value::Record(fields) = &r else {
                return Err(format!("`put` wants a record, got {}", type_of(&r).name()));
            };
            let mut out = fields.clone();
            out.insert(key.to_string(), get("value")?);
            Ok(Value::Record(out))
        }
        "del" => {
            let r = get("r")?;
            let kv = get("key")?;
            let key = as_text(op, "key", &kv)?;
            let Value::Record(fields) = &r else {
                return Err(format!("`del` wants a record, got {}", type_of(&r).name()));
            };
            if !fields.contains_key(key) {
                return Err(format!("`del`: the record has no field `{key}`"));
            }
            let mut out = fields.clone();
            out.remove(key);
            Ok(Value::Record(out))
        }
        "keys" => {
            let r = get("r")?;
            let Value::Record(fields) = &r else {
                return Err(format!("`keys` wants a record, got {}", type_of(&r).name()));
            };
            Ok(Value::List(
                fields.keys().map(|k| Value::Text(k.clone())).collect(),
            ))
        }
        "has" => {
            let r = get("r")?;
            let kv = get("key")?;
            let key = as_text(op, "key", &kv)?;
            let Value::Record(fields) = &r else {
                return Err(format!("`has` wants a record, got {}", type_of(&r).name()));
            };
            Ok(Value::Bool(fields.contains_key(key)))
        }
        "tag" => {
            let v = get("v")?;
            match &v {
                Value::Variant { tag, .. } => Ok(Value::Text(tag.clone())),
                other => Err(format!(
                    "`tag` wants a variant, got {}",
                    type_of(other).name()
                )),
            }
        }
        other => Err(format!("unknown operator `{other}`")),
    }
}

fn as_bool(op: &str, port: &str, v: &Value) -> Result<bool, String> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => Err(format!(
            "`{op}`.{port} wants Bool, got {}",
            type_of(other).name()
        )),
    }
}

fn as_int(op: &str, port: &str, v: &Value) -> Result<i64, String> {
    match v {
        Value::Int(n) => Ok(*n),
        other => Err(format!("`{op}.{port}` wants Int, got {other:?}")),
    }
}

fn as_text<'a>(op: &str, port: &str, v: &'a Value) -> Result<&'a str, String> {
    match v {
        Value::Text(s) => Ok(s),
        other => Err(format!("`{op}.{port}` wants Text, got {other:?}")),
    }
}

fn as_list<'a>(op: &str, port: &str, v: &'a Value) -> Result<&'a Vec<Value>, String> {
    match v {
        Value::List(items) => Ok(items),
        other => Err(format!(
            "`{op}.{port}` wants List, got {}",
            type_of(other).name()
        )),
    }
}

/// A small xorshift seeded from the clock. `rand` is an effect: nothing in the
/// graph depends on it being reproducible, and the journal records the value
/// that came out, so a replay shows the roll instead of rolling again.
fn next_u64() -> u64 {
    static SEED: AtomicU64 = AtomicU64::new(0);
    let mut s = SEED.load(Ordering::Relaxed);
    if s == 0 {
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        s = t | 1;
    }
    s ^= s << 13;
    s ^= s >> 7;
    s ^= s << 17;
    SEED.store(s, Ordering::Relaxed);
    s
}
