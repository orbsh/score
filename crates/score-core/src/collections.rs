//! A collection of methods that is not part of the language: `rand`.
//!
//! The language owns its operators (`Std`), and everything else is a layer a
//! caller stacks above them. This is one such layer, small enough to ship in the
//! core so the command line has something to hand a program beyond arithmetic:
//! rolling a number and picking an element. It is deliberately not folded into
//! `Std` — a host that wants a deterministic run leaves it out, and a program
//! that names `rand.int` then fails where it fires, the same as any other step
//! nobody answers.
//!
//! The generator is xorshift64*, written out here rather than pulled from a
//! crate: the workspace has no `rand` dependency, and the whole state is one
//! `u64`, which is what a seeded run needs to be reproducible.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::methods::Answer;
use crate::interface::{Interface, Param};
use crate::methods::MethodTable;
use crate::value::{Ty, Value, type_of};

/// The collection, as a table: `rand.int` and `rand.pick` over one generator.
///
/// The state is atomic because [`MethodTable::invoke`] takes `&self` and a run
/// may ask from any frame; a seed is a `u64`, so `seeded` gives the same
/// sequence twice and a test can hold a program to a range without holding it
/// to one number.
pub struct Rand {
    state: AtomicU64,
}

impl Rand {
    /// A generator that will produce the same sequence every time it is seeded
    /// the same way. Zero is not a state xorshift can leave, so it is mapped to
    /// a constant rather than left to make the first draw zero for ever.
    pub fn seeded(seed: u64) -> Self {
        Rand {
            state: AtomicU64::new(nonzero(seed)),
        }
    }

    /// A generator seeded from the clock: the usual choice for a real run, and
    /// the one the command line makes.
    pub fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        Rand::seeded(nanos)
    }

    /// One draw. `xorshift64*` — the three shifts mix the state, and the
    /// multiply is the output step that keeps the low bits from being the
    /// pattern the shifts alone leave there.
    fn next(&self) -> u64 {
        let mut x = self.state.load(Ordering::Relaxed);
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state.store(x, Ordering::Relaxed);
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A draw wide enough to cover a range the two `u64` halves of a `u128`
    /// describe: taking the low half alone would bias every range above
    /// `2^32`.
    fn draw(&self) -> u128 {
        (u128::from(self.next()) << 64) | u128::from(self.next())
    }
}

impl Default for Rand {
    fn default() -> Self {
        Rand::new()
    }
}

impl MethodTable for Rand {
    /// Both names are declared, so `validate_with` types a node that calls
    /// them: `lo` and `hi` are `Int`, `of` is a list of anything.
    ///
    /// No output port is named: `rand.int` and `rand.pick` answer on the port
    /// the node itself carries (`n = rand.int(…)` writes `n.out`), which is
    /// what `out_port: None` means.
    fn signatures(&self) -> Vec<Interface> {
        vec![
            Interface::new(
                "rand.int",
                vec![Param::new("lo", Ty::Int), Param::new("hi", Ty::Int)],
                Ty::Int,
            )
            .describe("an Int in `lo..hi`: `lo` is included, `hi` is not"),
            Interface::new(
                "rand.pick",
                vec![Param::new("of", Ty::List(Box::new(Ty::Dyn)))],
                Ty::Dyn,
            )
            .describe("one element of a list, chosen at random"),
        ]
    }

    fn invoke(&self, name: &str, ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
        self.value(name, ports).map(Answer::Value)
    }
}

impl Rand {
    /// The layer's own answer, before it is a value a step can take. Kept apart so
    /// the table's side is one line: nothing here waits, so every answer is a
    /// value.
    fn value(&self, name: &str, ports: &BTreeMap<&str, Value>) -> Result<Value, String> {
        match name {
            "rand.int" => {
                let lo = int_at(name, "lo", ports)?;
                let hi = int_at(name, "hi", ports)?;
                // An empty range has no answer, and saying so at the firing is
                // better than rolling something outside what was asked for:
                // `hi` exclusive is a promise, so `hi == lo` is as wrong as a
                // reversed pair.
                if hi <= lo {
                    return Err(format!(
                        "`rand.int` wants `hi` above `lo`, got lo={lo}, hi={hi}"
                    ));
                }
                let width = (i128::from(hi) - i128::from(lo)) as u128;
                let offset = (self.draw() % width) as i128;
                Ok(Value::Int((i128::from(lo) + offset) as i64))
            }
            "rand.pick" => {
                let of = ports
                    .get("of")
                    .ok_or_else(|| format!("`{name}` is missing its `of` input"))?;
                let Value::List(items) = of else {
                    return Err(format!(
                        "`rand.pick` wants a List for `of`, got {}",
                        type_of(of).name()
                    ));
                };
                if items.is_empty() {
                    return Err(
                        "`rand.pick` has nothing to pick from: `of` is an empty list".to_string(),
                    );
                }
                let at = (self.next() % items.len() as u64) as usize;
                Ok(items[at].clone())
            }
            other => Err(format!("`{other}` is not a method of the rand collection")),
        }
    }
}

/// A port as an `Int`, with the method's name in the sentence: a wrong shape
/// and a missing wire are different mistakes, and both say which method made
/// the complaint so a run's own prefix is not the only name in it.
fn int_at(name: &str, port: &str, ports: &BTreeMap<&str, Value>) -> Result<i64, String> {
    match ports.get(port) {
        None => Err(format!("`{name}` is missing its `{port}` input")),
        Some(Value::Int(n)) => Ok(*n),
        Some(other) => Err(format!(
            "`{name}` wants an Int for `{port}`, got {}",
            type_of(other).name()
        )),
    }
}

/// xorshift cannot leave zero: the state would stay zero and every draw would
/// be zero. One constant is as good as any other for the seed that asks for it.
fn nonzero(seed: u64) -> u64 {
    if seed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        seed
    }
}
