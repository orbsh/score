//! The command line's stand-in for a host that answers later.
//!
//! `ask` is the one method in this stack that does not answer on the spot: it parks
//! the step and hands the engine a name for the wait, so the run stops with a token
//! (ADR-0016). That is the whole point of it being here — a method that always has
//! its value never exercises the park, and the command line is where a park has to
//! be visible: `score run` prints `suspended … (token N, key K)`, and `--answer
//! N=<value>` is what finishes it.
//!
//! It is not a language operator. `ask` lives in the command line's own layer, next
//! to `rand`, because a real host answers with something (a person, a socket, a job)
//! and the command line has nothing but its own typing.

use std::collections::BTreeMap;

use score_core::methods::{Answer, MethodTable};
use score_core::{Interface, Param, Ty, Value};

/// `ask(q: "who?")` — parks. The key is the question as it was written, so a log
/// read later says what the run was waiting for without the graph at hand.
pub struct Ask;

impl MethodTable for Ask {
    fn signatures(&self) -> Vec<Interface> {
        vec![
            Interface::new("ask", vec![Param::new("q", Ty::Dyn)], Ty::Dyn)
                .describe("park the step; `--answer <token>=<value>` gives it a value"),
        ]
    }

    fn invoke(&self, _name: &str, ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
        let key = match ports.get("q") {
            Some(Value::Text(q)) => q.clone(),
            Some(other) => other.to_string(),
            None => "ask".to_string(),
        };
        Ok(Answer::Pending { key })
    }
}