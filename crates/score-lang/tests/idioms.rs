// The five structures the language is meant to make easy (ADR-0009): fan-out with
// guards, a ring that carries state, fan-in, batching, and a template whose body
// runs per element. Each has a file in `examples/`; the rest of the corpus only
// round-trips them through bytes, and this is the test that says the file is what
// the idiom is.
//
// Two facts about these shapes, read off a run rather than guessed: a `print`
// records `Unit` as its own value (what it printed sits on its `value` port), and
// a node written twice is named `print_1` / `print_2`.

use score_core::value::Value;
use score_core::{exec, validate};
use score_lang::parse;

fn run(src: &str) -> exec::Run {
    let mut g = parse(src).expect("parse");
    validate::validate_with(&mut g, &score_core::Methods::std()).expect("the example is valid");
    exec::run(&g, false).expect("run")
}

/// Every firing of one node, as values: a loop or a fan is how many times a node
/// fired and with what, not just where it ended.
fn fired(r: &exec::Run, node: &str) -> Vec<Value> {
    r.entries
        .iter()
        .filter(|e| e.node == node)
        .map(|e| e.value.clone())
        .collect()
}

/// What one port of one node holds once the run has settled.
fn held(r: &exec::Run, node: &str, port: &str) -> Value {
    r.values
        .get(&(node.to_string(), port.to_string()))
        .unwrap_or_else(|| panic!("`{node}.{port}` has no value"))
        .clone()
}

/// One value, written for two arms: `-->` goes back to the head of the group, so
/// both consumers see the same value, and both fire.
#[test]
fn a_fan_out_gives_the_same_value_to_every_arm() {
    let r = run(include_str!("../../../examples/fork.score"));
    assert_eq!(r.order, vec!["v", "enrich", "aa", "p", "q"]);
    assert_eq!(held(&r, "p", "value"), Value::Int(1));
    assert_eq!(held(&r, "q", "value"), Value::Int(1));
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
}

/// Two arms, one condition: the arm whose guard holds takes the value, the other
/// stands by — `skipped` is where it is written down, and it is not an error.
#[test]
fn a_guarded_fan_out_picks_one_arm() {
    let r = run(include_str!("../../../examples/branch.score"));
    assert_eq!(r.order, vec!["n", "print_1"]);
    assert_eq!(r.skipped, vec!["print_2"]);
    assert_eq!(held(&r, "print_1", "value"), Value::Int(5));
}

/// A ring carries the last turn forward: each firing adds one to what the previous
/// firing left, and the back edge's condition is what ends it.
#[test]
fn a_ring_carries_state_from_turn_to_turn() {
    let r = run(include_str!("../../../examples/ring.score"));
    assert_eq!(
        fired(&r, "acc"),
        (1..=5).map(Value::Int).collect::<Vec<_>>(),
        "each turn reads what the last one wrote"
    );
    // The last turn wrote 5, `out < 5` was false, so `[*]` took it.
    assert_eq!(held(&r, "print_1", "value"), Value::Int(5));
}

/// Fan-in is an "or": two producers into one port, and the step sees whichever
/// arrived. The fallback arm is the other half of the same file — a value that
/// meets no condition goes where `[*]` says.
#[test]
fn a_fan_in_is_an_or_of_producers() {
    let r = run(include_str!("../../../examples/merge.score"));
    assert_eq!(fired(&r, "total"), vec![Value::Int(7)]);
    // `y` = 9 holds its first arm; `x` = 2 holds neither, so `[*]` takes it.
    assert_eq!(held(&r, "mid", "value"), Value::Int(9));
    assert_eq!(held(&r, "rest", "value"), Value::Int(2));
}

/// Batching waits for `n` arrivals, fires once, and keeps the rest — the leftover
/// is what `waiting` reports when the run settles.
#[test]
fn a_batch_waits_for_its_count_and_keeps_the_rest() {
    let r = run(include_str!("../../../examples/batch.score"));
    assert_eq!(
        fired(&r, "batch"),
        vec![
            Value::List(vec![Value::Int(1), Value::Int(2)]),
            Value::List(vec![Value::Int(3), Value::Int(4)]),
        ]
    );
    assert_eq!(
        held(&r, "batch", "x"),
        Value::Int(5),
        "the fifth value is held for a batch that never came"
    );
    assert!(
        r.waiting
            .iter()
            .any(|(node, why)| node == "batch" && why.contains("1 of 2")),
        "the run says why it settled: {:?}",
        r.waiting
    );
}

/// A template is a `def` used per element: the body is the same for every element,
/// and what differs is the data — plus the extra arguments a container binds by
/// name (`fold` carries its accumulator between elements).
#[test]
fn a_template_runs_its_body_per_element() {
    let r = run(include_str!("../../../examples/containers.score"));
    assert_eq!(
        held(&r, "ys", "out"),
        Value::List((1..=5).map(Value::Int).collect()),
        "`map` gave one element per element, `inc` once each"
    );
    assert_eq!(
        held(&r, "total", "out"),
        Value::Int(15),
        "`fold` threaded the accumulator through the same body"
    );

    // Today a container is one firing whatever its element count: the body runs
    // inside it, and the log has no line per element. 0012 §4 changes that shape
    // (an element becomes a step of its own); this test pins today's.
    assert_eq!(fired(&r, "ys").len(), 1);
    assert_eq!(fired(&r, "total").len(), 1);
}