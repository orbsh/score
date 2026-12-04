// The engine's own tests: every graph here is built by hand, and no file is read.
// That is the point of ADR-0005 — the engine's entry is a graph, so its tests must
// reach it without a text front end. Assertions about wording and line numbers
// stay in `score-lang`, where the text is.

use std::collections::BTreeMap;

use score_core::ast::{Arg, Edge, Expr, Graph, Guard, Node};
use score_core::journal::Recorder;
use score_core::value::{Ty, Value};
use score_core::{exec, journal, types, validate};

fn lit(name: &str, v: Value) -> Node {
    Node {
        name: name.to_string(),
        op: "lit".to_string(),
        args: BTreeMap::from([("value".to_string(), Arg::Lit(v))]),
        out_port: "out".to_string(),
        line: 0,
    }
}

fn step(name: &str, op: &str, out_port: &str) -> Node {
    Node {
        name: name.to_string(),
        op: op.to_string(),
        args: BTreeMap::new(),
        out_port: out_port.to_string(),
        line: 0,
    }
}

fn wire(g: &mut Graph, from: &str, to: &str, port: &str) {
    wire_from(g, from, "out", to, port);
}

/// The same, naming the port the value leaves by — an `input` answers on the port
/// it is called by, not on `out`.
fn wire_from(g: &mut Graph, from: &str, from_port: &str, to: &str, port: &str) {
    g.edges.push(Edge {
        from: (from.to_string(), from_port.to_string()),
        to: (to.to_string(), port.to_string()),
        guard: Guard::Always,
        line: 0,
    });
}

/// `1 + 2 -> print`, built node by node.
fn sum() -> Graph {
    let mut g = Graph::default();
    g.nodes.push(lit("x", Value::Int(1)));
    g.nodes.push(lit("y", Value::Int(2)));
    g.nodes.push(step("s", "add", "out"));
    g.nodes.push(step("p", "print", "out"));
    wire(&mut g, "x", "s", "a");
    wire(&mut g, "y", "s", "b");
    wire(&mut g, "s", "p", "value");
    g
}

/// A run fires the nodes whose ports are full, in the order the log records, and
/// the log is the run: one entry per firing, numbered from zero.
#[test]
fn a_chain_fires_in_order_and_the_log_is_the_run() {
    let g = sum();
    validate::validate(&g).expect("this graph is well formed");

    let r = exec::run(&g, true).expect("run");
    assert_eq!(
        r.values.get(&("s".to_string(), "out".to_string())),
        Some(&Value::Int(3))
    );
    assert_eq!(r.order, vec!["x", "y", "s", "p"]);
    assert_eq!(r.entries.len(), 4);
    assert_eq!(
        r.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        vec![1, 2, 3, 4],
        "the log counts firings from one: zero means `nothing has fired`"
    );
    assert_eq!(
        r.entries
            .iter()
            .map(|e| e.node.as_str())
            .collect::<Vec<_>>(),
        r.order.iter().map(String::as_str).collect::<Vec<_>>()
    );
    assert!(r.skipped.is_empty(), "nothing was skipped: {:?}", r.skipped);
}

/// A guard that is false is not an error: the arm it feeds never becomes ready,
/// the run settles, and the node is on the list of what did not fire.
#[test]
fn a_guard_that_is_false_leaves_its_arm_skipped() {
    let mut g = sum();
    g.nodes.push(lit("r", Value::Int(9)));
    g.nodes.push(step("q", "print", "out"));
    g.edges.push(Edge {
        from: ("r".to_string(), "out".to_string()),
        to: ("q".to_string(), "value".to_string()),
        guard: Guard::When(Expr::Lit(Value::Bool(false))),
        line: 0,
    });
    validate::validate(&g).expect("a source with one guarded arm is well formed");

    let r = exec::run(&g, true).expect("run");
    assert!(r.order.contains(&"p".to_string()));
    assert!(!r.order.contains(&"q".to_string()), "a closed guard fired");
    assert_eq!(r.skipped, vec!["q".to_string()]);
}

/// The entry is a promise about what the run means: a value of the wrong shape is
/// refused before anything fires, and the sentence names what was declared.
#[test]
fn the_entry_is_checked_against_what_the_graph_declares() {
    let mut g = Graph::default();
    g.nodes.push(Node {
        name: "n".to_string(),
        op: "input".to_string(),
        args: BTreeMap::new(),
        out_port: "n".to_string(),
        line: 0,
    });
    g.node_tys.insert("n".to_string(), Ty::Int);
    g.nodes.push(step("p", "print", "out"));
    wire_from(&mut g, "n", "n", "p", "value");

    let wrong: BTreeMap<String, Value> =
        BTreeMap::from([("n".to_string(), Value::Text("no".to_string()))]);
    let e = exec::run_with(&g, false, &wrong).expect_err("a text is not an Int");
    assert!(e.contains("Int"), "{e}");

    let right: BTreeMap<String, Value> = BTreeMap::from([("n".to_string(), Value::Int(7))]);
    let r = exec::run_with(&g, false, &right).expect("run");
    // The entry is seeded, not fired: a value that arrives with the run is not a
    // step the program took.
    assert_eq!(r.order, vec!["p"]);

    // And an entry that is not declared at all is refused by name.
    let stray: BTreeMap<String, Value> = BTreeMap::from([("m".to_string(), Value::Int(1))]);
    let e = exec::run_with(&g, false, &stray).expect_err("no such input");
    assert!(e.contains("`m`"), "{e}");
}

/// A journal is the run written down: reading it back gives the same firings, and
/// resuming from a finished one adds nothing.
#[test]
fn a_journal_round_trips_and_a_finished_run_resumes_to_itself() {
    let g = sum();
    let r = exec::run(&g, true).expect("run");

    let bytes = journal::write_with(g.fingerprint(), &BTreeMap::new(), &r.entries);
    let j = journal::read(&bytes).expect("the journal reads back");
    assert_eq!(j.graph, Some(g.fingerprint()));
    assert_eq!(j.entries.len(), r.entries.len());
    for (a, b) in r.entries.iter().zip(&j.entries) {
        assert_eq!(a, b, "an entry changed shape");
    }

    let again =
        exec::resume(&g, false, &j.entries, &BTreeMap::new(), j.entries.len()).expect("resume");
    assert!(
        again.entries.is_empty(),
        "a finished run fired more: {:?}",
        again.order
    );
    assert_eq!(
        again.values.get(&("s".to_string(), "out".to_string())),
        Some(&Value::Int(3))
    );
}

/// The checker knows names and ports; the values are only known when they
/// arrive. A graph whose types disagree at a boundary is refused at the firing —
/// the engine's second line, after the checker, and the only one left for a graph
/// that never saw a reader.
#[test]
fn a_boundary_the_types_disagree_at_is_refused_when_it_fires() {
    let mut g = Graph::default();
    g.nodes.push(lit("x", Value::Text("t".to_string())));
    g.nodes.push(lit("y", Value::Int(1)));
    g.nodes.push(step("s", "add", "out"));
    wire(&mut g, "x", "s", "a");
    wire(&mut g, "y", "s", "b");

    let e = validate::validate(&g).expect_err("a text into an Int port");
    assert!(e.contains("feeds Text into Int"), "{e}");

    // And the run refuses it on its own: a caller that never checked gets the
    // same answer from the value, not a quiet coercion.
    let e = exec::run(&g, false).expect_err("`+` on a text");
    assert!(e.contains("wants Int"), "{e}");
}

/// What the checker worked out is recorded on the graph, node by node — that is
/// where a port's type comes from at every later read. What the operator table
/// already answers is not written down: `+` is `Int` by its signature, and a
/// second copy of that would be noise.
#[test]
fn the_types_the_checker_found_are_recorded() {
    let mut g = sum();
    validate::validate(&g).expect("well formed");
    types::record_derived(&mut g);

    assert_eq!(
        g.node_tys.get("x"),
        Some(&Ty::Int),
        "a literal's type is worked out here, not in the table"
    );
    assert_eq!(
        g.node_tys.get("s"),
        None,
        "`+` is `Int` in the table; recording it again would be a second copy"
    );
}

/// A recorder that keeps nothing is a host's choice, not a hole: the run still
/// produces its entries, they just go nowhere.
#[test]
fn a_silent_recorder_keeps_nothing() {
    let mut g = sum();
    let mut silent = journal::Silent;
    let run = {
        let mut feed = journal::Feed::new(&mut silent);
        let run = exec::run_from_methods_live(
            &mut g,
            false,
            &BTreeMap::new(),
            0,
            &score_core::Methods::std(),
            &mut |e| feed.entry(e),
        )
        .expect("a run the engine answers for itself");
        assert!(feed.error.is_none());
        run
    };
    assert_eq!(run.entries.len(), 4, "x, y, the sum, and the print");
    assert!(
        silent.load().expect("no error from nothing").is_none(),
        "a silent recorder has nothing to give back"
    );
}

/// The file recorder writes the run as it goes and reads it back as the same
/// journal; the header is what a resume checks the program against.
#[test]
fn a_file_recorder_keeps_the_run_and_gives_it_back() {
    let mut g = sum();
    let path = std::env::temp_dir().join(format!("score-journal-{}.scrj", std::process::id()));
    let path_text = path.to_str().expect("a utf-8 path").to_string();
    let mut file = journal::File::create(&path_text).expect("a path in the temp dir");
    file.begin(g.fingerprint(), &BTreeMap::new())
        .expect("a header");
    let run = {
        let mut feed = journal::Feed::new(&mut file);
        let run = exec::run_from_methods_live(
            &mut g,
            false,
            &BTreeMap::new(),
            0,
            &score_core::Methods::std(),
            &mut |e| feed.entry(e),
        )
        .expect("a run the engine answers for itself");
        assert!(feed.error.is_none(), "{:?}", feed.error);
        run
    };
    let loaded = file.load().expect("no read error").expect("a journal");
    assert_eq!(
        loaded.graph,
        Some(g.fingerprint()),
        "the header names the program"
    );
    assert_eq!(loaded.entries, run.entries, "one record per firing, in order");
    assert!(loaded.check(g.fingerprint()).is_ok());
    let other = g.fingerprint() ^ 1;
    assert!(
        loaded.check(other).is_err(),
        "a journal of another program is not a prefix of this run"
    );
    std::fs::remove_file(&path).ok();
}

/// Reading a journal goes through the recorder too. A file opened for reading
/// neither creates nor truncates the path, and saving through it is refused
/// rather than dropped — a resume must not be able to write over what it is
/// about to replay.
#[test]
fn a_file_opened_for_reading_gives_the_journal_back_and_nothing_else() {
    let g = sum();
    let path = std::env::temp_dir().join(format!("score-journal-r-{}.scrj", std::process::id()));
    let text = path.to_str().expect("a utf-8 path").to_string();
    std::fs::remove_file(&path).ok();

    let mut missing = journal::File::read(&text);
    match missing.load() {
        Err(e) => assert!(
            e.contains("cannot read"),
            "a file that is not there is refused, not read as nothing: {e}"
        ),
        Ok(_) => panic!("an absent path is not an empty journal"),
    }
    assert!(!path.exists(), "opening for reading creates nothing");

    let mut file = journal::File::create(&text).expect("a path in the temp dir");
    file.begin(g.fingerprint(), &BTreeMap::new()).expect("a header");
    drop(file);

    let mut reader = journal::File::read(&text);
    let loaded = reader.load().expect("no read error").expect("a journal");
    assert_eq!(loaded.graph, Some(g.fingerprint()), "the header survives");
    assert!(loaded.entries.is_empty(), "a header is the whole file so far");
    assert!(
        reader.save(&[]).is_err(),
        "a reader has nowhere to put an entry"
    );
    assert!(
        !std::fs::read(&text).expect("still there").is_empty(),
        "and it did not truncate the file it read"
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn a_phase_can_be_sent_to_a_worker() {
    // `claim`/`submit` will hand a phase to something that knows nothing about
    // the run. If this stops compiling, that seam is gone.
    fn sendable<T: Send + Sync>() {}
    sendable::<score_core::Phase>();
    sendable::<score_core::Step>();
}
