//! Values and the small type algebra for the first slice: Int / Text / Bool / Unit.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Text(String),
    Bool(bool),
    Unit,
    List(Vec<Value>),
    Record(BTreeMap<String, Value>),
    /// A tagged value: the variant name is the identity, the fields its payload.
    Variant {
        tag: String,
        fields: BTreeMap<String, Value>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Int,
    Text,
    Bool,
    Unit,
    /// A list together with what it holds; `List<Any>` is an unknown element.
    List(Box<Ty>),
    Record,
    Any,
    /// A type the program declared with `enum` or `struct`.
    Named(String),
    /// An unnamed sum: a port that takes either of these. The tag is the
    /// value's own kind, not a name the program writes, so this is not a way
    /// to declare a sum — `enum` is. It exists so one operator can answer for
    /// several shapes instead of every shape getting its own name (`len` of a
    /// text and `count` of a list are one question).
    Union(Vec<Ty>),
}

impl Ty {
    /// A union in canonical order, so the same set written two ways is one
    /// type; a single member is not a union at all.
    pub fn union(members: Vec<Ty>) -> Ty {
        let mut members = members;
        members.sort_by_key(|t| t.name());
        members.dedup();
        if members.len() == 1 {
            members.pop().expect("one member")
        } else {
            Ty::Union(members)
        }
    }

    pub fn name(&self) -> String {
        match self {
            Ty::Int => "Int".to_string(),
            Ty::Text => "Text".to_string(),
            Ty::Bool => "Bool".to_string(),
            Ty::Unit => "Unit".to_string(),
            Ty::List(t) => format!("List<{}>", t.name()),
            Ty::Record => "Record".to_string(),
            Ty::Any => "Any".to_string(),
            Ty::Named(n) => n.clone(),
            Ty::Union(ts) => ts.iter().map(|t| t.name()).collect::<Vec<_>>().join(" | "),
        }
    }
}

pub fn type_of(v: &Value) -> Ty {
    match v {
        Value::Int(_) => Ty::Int,
        Value::Text(_) => Ty::Text,
        Value::Bool(_) => Ty::Bool,
        Value::Unit => Ty::Unit,
        // A list knows what is in it, so `[1, 2]` is a `List<Int>` and not a
        // `List<Any>`: a port that wants texts can then refuse it while the
        // program is read. An empty list says nothing, which is what `Any` is.
        Value::List(items) => Ty::List(Box::new(match items.split_first() {
            None => Ty::Any,
            Some((first, rest)) => {
                let mut members = vec![type_of(first)];
                for v in rest {
                    members.push(type_of(v));
                }
                Ty::union(members)
            }
        })),
        Value::Record(_) => Ty::Record,
        Value::Variant { .. } => Ty::Any,
    }
}

pub fn accepts(declared: &Ty, actual: &Ty) -> bool {
    if declared == actual {
        return true;
    }
    match (declared, actual) {
        (Ty::Any, _) | (_, Ty::Any) => true,
        // A union takes what any of its members takes; a union arriving where
        // one type is wanted is refused unless that type takes every member.
        // Nothing here narrows: only `cat` narrows, and it does so in the
        // checker because both of its sides have to agree.
        (Ty::Union(members), _) => members.iter().any(|m| accepts(m, actual)),
        (_, Ty::Union(members)) => members.iter().all(|m| accepts(declared, m)),
        (Ty::List(d), Ty::List(a)) => accepts(d, a),
        _ => declared == actual,
    }
}

impl Value {
    /// The wire form used by the run journal: one JSON value, no schema.
    pub fn to_json(&self) -> String {
        match self {
            Value::Int(i) => i.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Text(s) => json_string(s),
            Value::Unit => "null".to_string(),
            Value::List(items) => {
                let mut out = String::from("[");
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&v.to_json());
                }
                out.push(']');
                out
            }
            Value::Record(fields) => {
                let mut out = String::from("{");
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&json_string(k));
                    out.push(':');
                    out.push_str(&v.to_json());
                }
                out.push('}');
                out
            }
            Value::Variant { tag, fields } => {
                let mut inner = String::from("{");
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        inner.push(',');
                    }
                    inner.push_str(&json_string(k));
                    inner.push(':');
                    inner.push_str(&v.to_json());
                }
                inner.push('}');
                format!("{{\"variant\":{},\"fields\":{inner}}}", json_string(tag))
            }
        }
    }
}

pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(i) => write!(f, "{i}"),
            Value::Text(s) => write!(f, "{s}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Unit => write!(f, "unit"),
            Value::List(items) => {
                write!(f, "[")?;
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{v}")?;
                }
                write!(f, "]")
            }
            Value::Record(fields) => {
                write!(f, "{{")?;
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{k}: {v}")?;
                }
                write!(f, "}}")
            }
            Value::Variant { tag, fields } => {
                write!(f, "{tag}")?;
                if !fields.is_empty() {
                    write!(f, " {{")?;
                    for (i, (k, v)) in fields.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{k}: {v}")?;
                    }
                    write!(f, "}}")?;
                }
                Ok(())
            }
        }
    }
}
