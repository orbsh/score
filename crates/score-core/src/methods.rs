//! What answers a step: a stack of method tables, each declaring its interfaces.
//!
//! The language does not distinguish an operator from a tool. A node names an
//! operation; the run asks the table stack, and the stack decides — layer by
//! layer, first match wins. The language's own operators are simply the bottom
//! layer (`Std`), which is why a caller may shadow `len` and why a caller that
//! brings nothing but `Std` behaves exactly as before.
//!
//! A layer declares itself with [`Interface`] values — name (or glob), parameters,
//! return type, description — so a caller can be told what a program needs
//! (`needs`), a model can be handed a tool list, and a graph can be validated
//! against the shapes of the methods it will actually reach. A layer that cannot
//! enumerate (the `*` fallback) declares one interface whose parameters are empty:
//! that is "ports are whatever the node names", the same `Dyn` the language uses
//! when it knows nothing.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::interface::{Interface, Param};
use crate::ops;
use crate::value::{Ty, Value};

/// One layer: the interfaces it offers, and how it runs one.
///
/// `Send + Sync` is part of what a layer is, not a convenience: a phase's steps
/// may be run on several threads ([../docs/adr/0012](../../../docs/adr/0012-a-run-is-an-instance-of-phases.md)),
/// and every one of them asks this same table.
/// What a method answers: a value, or a promise to have one later (ADR-0016).
///
/// The third thing a method can do — fail — is the `Err` around this, unchanged.
/// A wait is not a failure: the run stops, the journal says which step is
/// waiting and under which token, and the answer arrives by `resume_value`.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Value(Value),
    /// The step fired and is waiting. `key` is the host's own name for the wait
    /// — a request id, a job id, whatever it correlates on. The engine stores it
    /// and never reads it.
    Pending { key: String },
}

impl Answer {
    /// The value, or the reason a call site that cannot wait has to refuse it.
    pub fn value(self, name: &str) -> Result<Value, String> {
        match self {
            Answer::Value(v) => Ok(v),
            Answer::Pending { key } => Err(format!(
                "`{name}` is waiting for `{key}`, and this call site cannot wait"
            )),
        }
    }
}

pub trait MethodTable: Send + Sync {
    /// The interfaces this layer offers. `name` may be a glob (`http.*`) and
    /// parameters may be empty (shape unknown, ports come from the node).
    fn signatures(&self) -> Vec<Interface>;

    /// Run one method. `name` is what the program wrote, `ports` what was wired
    /// to it. The error is the run's failure, prefixed by the node and its line;
    /// an `Answer::Pending` is the method saying it will have the value later.
    fn invoke(&self, name: &str, ports: &BTreeMap<&str, Value>) -> Result<Answer, String>;
}

/// The language's own operators as a layer — the `std` of `Methods::std()`.
///
/// It is a layer like any other: put it later and your own `len` wins; leave it
/// out and the program has no arithmetic at all.
pub struct Std;

impl MethodTable for Std {
    fn signatures(&self) -> Vec<Interface> {
        ops::names()
            .into_iter()
            .filter_map(|name| {
                let sig = ops::signature(name)?;
                let params: Vec<Param> = sig
                    .ins
                    .iter()
                    .map(|(p, ty)| Param::new(p, ty.clone()))
                    .collect();
                let (returns, port) = match sig.outs.as_slice() {
                    [(port, ty)] => (ty.clone(), Some(*port)),
                    _ => (Ty::Dyn, None),
                };
                let iface = Interface::new(name, params, returns);
                Some(match port {
                    Some(port) => iface.out(port),
                    None => iface,
                })
            })
            .collect()
    }

    fn invoke(&self, name: &str, ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
        ops::apply(name, ports).map(Answer::Value)
    }
}

/// The stack, in the order it is asked.
///
/// The interfaces are collected when a layer is added, so resolving a name is a
/// walk over a flat list and a layer cannot change shape mid-run.
#[derive(Clone)]
pub struct Methods {
    /// Shared with every frame that asks: a frame owns its table stack, and a
    /// clone of the stack is a clone of a handful of `Arc`s.
    layers: Vec<Arc<dyn MethodTable>>,
    /// `(layer, interface)` in the order the layers were added.
    index: Vec<(usize, Interface)>,
    deny: Vec<String>,
}

impl Default for Methods {
    fn default() -> Self {
        Methods::new()
    }
}

impl Methods {
    /// No layers at all: every step fails until one is added. Rarely what a
    /// caller wants — `std()` is the usual floor.
    pub fn new() -> Self {
        Methods {
            layers: Vec::new(),
            index: Vec::new(),
            deny: Vec::new(),
        }
    }

    /// The language's operators and nothing else.
    pub fn std() -> Self {
        Methods::new().layer(Std)
    }

    /// Add a layer. Layers are asked in the order they were added, so an earlier
    /// one shadows a later one.
    pub fn layer(mut self, table: impl MethodTable + 'static) -> Self {
        let at = self.layers.len();
        for sig in table.signatures() {
            self.index.push((at, sig));
        }
        self.layers.push(Arc::new(table));
        self
    }

    /// Mark names or globs as not offered by the layers below. A denied name is
    /// skipped when matching, so it keeps falling — to a later layer, or to the
    /// fallback if one is present. To forbid a name outright, have the fallback
    /// refuse it.
    pub fn deny(mut self, pattern: &str) -> Self {
        self.deny.push(pattern.to_string());
        self
    }

    /// The last layer, the one that answers what nothing above it does. Sugar
    /// for `layer` with the intent written down: its declared interface is
    /// normally a single `*` with no parameters.
    pub fn fallback(self, table: impl MethodTable + 'static) -> Self {
        self.layer(table)
    }

    /// Who answers `name`, and with what shape — the first interface in the
    /// order the layers were added whose name matches.
    pub fn resolve(&self, name: &str) -> Option<(usize, &Interface)> {
        if self.is_denied(name) {
            return None;
        }
        self.index
            .iter()
            .find(|(_, sig)| glob(&sig.name, name))
            .map(|(at, sig)| (*at, sig))
    }

    /// The interface `name` resolves to, if the layer that claims it declares
    /// one. `None` is "somebody answers it, but the shape is not declared" — a
    /// `*` fallback, or nothing at all.
    pub fn interface(&self, name: &str) -> Option<Interface> {
        self.resolve(name).map(|(_, sig)| sig.clone())
    }

    /// Run one step. No layer matching is not a question about the program: the
    /// table simply has nothing under that name, and says so.
    pub fn invoke(&self, name: &str, ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
        match self.resolve(name) {
            Some((i, _)) => self.layers[i].invoke(name, ports),
            None if self.is_denied(name) => Err(format!("`{name}` is denied by this table")),
            None => Err(format!("no method `{name}` in this table")),
        }
    }

    /// Every interface any layer declares, for a caller that wants to print what
    /// it brings. A `*` fallback appears as itself.
    pub fn interfaces(&self) -> Vec<Interface> {
        self.index.iter().map(|(_, sig)| sig.clone()).collect()
    }

    fn is_denied(&self, name: &str) -> bool {
        self.deny.iter().any(|pat| glob(pat, name))
    }
}

/// `*` matches any run of characters, `?` one. Nothing else is a metacharacter,
/// so `http.*` is "anything under http", and a plain name is itself.
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}
