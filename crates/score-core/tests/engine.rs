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

    let records: Vec<journal::Record> = r.entries.iter().cloned().map(journal::Record::Fired).collect();
    let bytes = journal::write_with(g.fingerprint(), &BTreeMap::new(), &records);
    let j = journal::read(&bytes).expect("the journal reads back");
    assert_eq!(j.graph, Some(g.fingerprint()));
    assert_eq!(j.fired().len(), r.entries.len());
    for (a, b) in r.entries.iter().zip(&j.fired()) {
        assert_eq!(a, b, "an entry changed shape");
    }

    let again =
        exec::resume(&g, false, &j.fired(), &BTreeMap::new(), j.fired().len()).expect("resume");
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
            &mut |r| feed.record(r),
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
            &mut |r| feed.record(r),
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
    assert_eq!(loaded.fired(), run.entries, "one record per firing, in order");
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
    assert!(loaded.fired().is_empty(), "a header is the whole file so far");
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

// ---- a step that waits (ADR-0016) -------------------------------------------

/// A layer whose one method never has an answer on the spot: it says so, with a
/// key the host can name the wait by. `calls` counts how often it was asked, so a
/// test can say that a replay asked nothing.
#[derive(Clone, Default)]
struct Asks {
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl score_core::methods::MethodTable for Asks {
    fn signatures(&self) -> Vec<score_core::Interface> {
        vec![score_core::Interface::new("fetch", Vec::new(), Ty::Int)]
    }
    fn invoke(
        &self,
        _op: &str,
        _ports: &BTreeMap<&str, Value>,
    ) -> Result<score_core::methods::Answer, String> {
        self.calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(score_core::methods::Answer::Pending {
            key: "req-1".to_string(),
        })
    }
}

fn a_graph_that_asks() -> Graph {
    Graph {
        nodes: vec![Node {
            name: "hits".to_string(),
            op: "fetch".to_string(),
            args: BTreeMap::new(),
            out_port: "out".to_string(),
            line: 0,
        }],
        edges: Vec::new(),
        ..Graph::default()
    }
}

/// A run whose only step waits says so: the value is not there, and the wait is
/// visible on the run rather than reported as "0 steps".
#[test]
fn a_run_that_has_to_wait_stops_instead_of_finishing() {
    let g = a_graph_that_asks();
    let table = score_core::Methods::std().layer(Asks::default());
    let run = exec::run_from_methods(&g, false, &BTreeMap::new(), 0, &table).expect("run");
    assert_eq!(run.suspended.len(), 1, "one step is waiting");
    assert_eq!(run.suspended[0].node, "hits");
    assert_eq!(run.suspended[0].key, "req-1", "the host's own name for the wait");
    assert!(
        !run.values.contains_key(&("hits".to_string(), "out".to_string())),
        "nothing was delivered"
    );
}

/// The answer is the firing the park stood in for: the value lands on the node's
/// slot, and the run goes on to finish.
#[test]
fn an_answer_is_the_firing_the_park_stood_in_for() {
    let g = a_graph_that_asks();
    let table = score_core::Methods::std().layer(Asks::default());
    let mut inst = exec::Instance::new(
        std::sync::Arc::new(g),
        &BTreeMap::new(),
        std::sync::Arc::new(table),
        0,
    )
    .expect("an instance");
    let mut wrote: Vec<journal::Record> = Vec::new();
    while let Some(phase) = inst
        .claim(&mut |r| wrote.push(r.clone()))
        .expect("claim")
    {
        inst.submit(phase, false, &mut |r| wrote.push(r.clone()))
            .expect("submit");
    }
    let waiting = inst.suspended();
    assert_eq!(waiting.len(), 1);
    assert!(
        wrote
            .iter()
            .any(|r| matches!(r, journal::Record::Park(q) if q.node == "hits")),
        "the wait is a record, not a silence"
    );

    inst.answer(waiting[0].token, Value::Int(42), false, &mut |r| {
        wrote.push(r.clone())
    })
    .expect("answer");
    let run = inst.run(false, None).expect("run");
    assert_eq!(
        run.values.get(&("hits".to_string(), "out".to_string())),
        Some(&Value::Int(42)),
        "the answer is what the node would have produced"
    );
    assert!(run.suspended.is_empty(), "nothing is waiting any more");
    assert!(
        wrote
            .iter()
            .any(|r| matches!(r, journal::Record::Answer(a) if a.value == Value::Int(42))),
        "the answer is a record too"
    );
}

/// A journal of a wait keeps the wait and the answer, and reading it back gives
/// the same records. Replaying it asks the method nothing: the answer is in the
/// file, and asking again would be a second call for one wait.
#[test]
fn a_journal_keeps_the_wait_and_its_answer_and_replaying_it_asks_nothing() {
    let g = a_graph_that_asks();
    let layer = Asks::default();
    let calls = std::sync::Arc::clone(&layer.calls);
    let table = score_core::Methods::std().layer(layer);
    let mut inst = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        std::sync::Arc::new(table.clone()),
        0,
    )
    .expect("an instance");
    let mut wrote: Vec<journal::Record> = Vec::new();
    while let Some(phase) = inst
        .claim(&mut |r| wrote.push(r.clone()))
        .expect("claim")
    {
        inst.submit(phase, false, &mut |r| wrote.push(r.clone()))
            .expect("submit");
    }
    let token = inst.suspended()[0].token;
    inst.answer(token, Value::Int(7), false, &mut |r| wrote.push(r.clone()))
        .expect("answer");
    let _ = inst.run(false, None).expect("run");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    let bytes = journal::write_with(g.fingerprint(), &BTreeMap::new(), &wrote);
    let back = journal::read(&bytes).expect("the journal reads");
    assert_eq!(back.records, wrote, "four kinds write and read back whole");

    let seq_base = wrote.last().map_or(0, journal::Record::seq);
    let again = exec::resume_with(&g, false, &back.records, &BTreeMap::new(), seq_base, &table)
        .expect("resume");
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a replay calls no method"
    );
    assert_eq!(
        again
            .values
            .get(&("hits".to_string(), "out".to_string())),
        Some(&Value::Int(7)),
        "the answer came from the file"
    );
    assert!(again.suspended.is_empty(), "the wait was answered there too");
}

/// A token nobody is waiting for is refused by name: an answer is not a value
/// that can be dropped into the run wherever it fits.
#[test]
fn answering_a_token_nothing_waits_for_is_refused() {
    let g = a_graph_that_asks();
    let table = score_core::Methods::std().layer(Asks::default());
    let mut inst = exec::Instance::new(
        std::sync::Arc::new(g),
        &BTreeMap::new(),
        std::sync::Arc::new(table),
        0,
    )
    .expect("an instance");
    let e = inst
        .answer(999, Value::Int(1), false, &mut |_| {})
        .expect_err("nothing waits for 999");
    assert!(e.contains("no step is waiting for token 999"), "{e}");
}

/// Two steps wait at once, and their answers arrive in the other order: a wait
/// is per step, not per run, so nothing about the first has to settle before the
/// second is answered.
#[test]
fn two_waits_in_one_phase_are_answered_in_the_order_the_answers_come() {
    let g = Graph {
        nodes: ["p", "q"]
            .into_iter()
            .map(|n| Node {
                name: n.to_string(),
                op: "fetch".to_string(),
                args: BTreeMap::new(),
                out_port: "out".to_string(),
                line: 0,
            })
            .collect(),
        edges: Vec::new(),
        ..Graph::default()
    };
    let table = score_core::Methods::std().layer(Asks::default());
    let mut inst = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        std::sync::Arc::new(table),
        0,
    )
    .expect("an instance");
    let mut wrote: Vec<journal::Record> = Vec::new();
    while let Some(phase) = inst
        .claim(&mut |r| wrote.push(r.clone()))
        .expect("claim")
    {
        assert_eq!(phase.len(), 2, "both steps are ready at once");
        inst.submit(phase, false, &mut |r| wrote.push(r.clone()))
            .expect("submit");
    }
    let waiting = inst.suspended();
    assert_eq!(waiting.len(), 2, "two waits, two tokens");
    let (first, second) = (waiting[0].token, waiting[1].token);

    // The second answer first, then the first: the run does not care.
    inst.answer(second, Value::Int(20), false, &mut |r| wrote.push(r.clone()))
        .expect("the second answer");
    inst.answer(first, Value::Int(10), false, &mut |r| wrote.push(r.clone()))
        .expect("the first answer");
    let run = inst.run(false, None).expect("run");

    for (node, want) in [("p", &Value::Int(10)), ("q", &Value::Int(20))] {
        assert_eq!(
            run.values.get(&(node.to_string(), "out".to_string())),
            Some(want)
        );
    }
    assert!(run.suspended.is_empty());
    let parks = wrote
        .iter()
        .filter(|r| matches!(r, journal::Record::Park(_)))
        .count();
    assert_eq!(parks, 2, "each wait is its own record");
}

/// A segment cut while a step is waiting keeps the wait: the token survives the
/// snapshot, and the answer given after resuming is the firing the park stood in
/// for. A snapshot is refused when a call is open or owed a value — a parked step
/// is neither: nothing is in flight, the wait is in the state.
#[test]
fn a_snapshot_keeps_a_step_that_is_waiting() {
    let g = a_graph_that_asks();
    let table = score_core::Methods::std().layer(Asks::default());
    let mut inst = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        std::sync::Arc::new(table.clone()),
        0,
    )
    .expect("an instance");
    while let Some(phase) = inst.claim(&mut |_| {}).expect("claim") {
        inst.submit(phase, false, &mut |_| {}).expect("submit");
    }
    let snap = inst
        .snapshot()
        .expect("a parked step is state, not an open call");
    assert_eq!(snap.held.len(), 1, "the wait is in the snapshot");
    assert_eq!(snap.held[0].key, "req-1", "with the host's own name for it");

    // A segment is a header and this one record: nothing before it is read.
    let mut again = exec::resume_instance(
        &g,
        &[journal::Record::From(snap)],
        &BTreeMap::new(),
        0,
        &table,
    )
    .expect("a run can start from a state");
    let waiting = again.suspended();
    assert_eq!(waiting.len(), 1, "the wait came back with the state");
    assert_eq!(waiting[0].key, "req-1");

    again
        .answer(waiting[0].token, Value::Int(9), false, &mut |_| {})
        .expect("answer");
    let run = again.run(false, None).expect("run");
    assert_eq!(
        run.values.get(&("hits".to_string(), "out".to_string())),
        Some(&Value::Int(9)),
        "the answer lands on the slot the parked step would have filled"
    );
    assert!(run.suspended.is_empty());
}

/// A snapshot supersedes every record before it, so a reader that starts from it sees the
/// same run without the prefix — that is what makes a rotated journal cheap to resume and
/// what a segment backend is allowed to skip.
#[test]
fn a_snapshot_supersedes_the_records_before_it() {
    // A program that fires a few times, so there are records to cut between.
    let g = sum();
    let methods = score_core::Methods::std();
    let mut all: Vec<journal::Record> = Vec::new();
    let whole = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        std::sync::Arc::new(methods.clone()),
        0,
    )
    .expect("an instance");
    whole
        .run(false, Some(&mut |r: &journal::Record| all.push(r.clone())))
        .expect("the run");
    assert!(all.len() >= 3, "enough records to cut: {}", all.len());

    // The same program stopped after two firings, and its state as a `From` record.
    let mut part = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        std::sync::Arc::new(methods.clone()),
        0,
    )
    .expect("an instance");
    part.run_at_most(Some(2), false, &mut |_| {}).expect("two firings");
    let snap = part.snapshot().expect("the frame is the whole state");
    let cut_at = snap.seq;

    let mut rotated = all[..2].to_vec();
    rotated.push(journal::Record::From(snap));
    rotated.extend_from_slice(&all[2..]);
    let j = journal::Journal {
        graph: None,
        inputs: BTreeMap::new(),
        records: rotated.clone(),
    };

    // From the newest snapshot: it comes first, and nothing before it survives.
    let trimmed = j.from_seq(usize::MAX);
    assert!(matches!(trimmed.records[0], journal::Record::From(_)));
    assert_eq!(trimmed.records, rotated[2..].to_vec(), "the two before it are gone");
    assert_eq!(trimmed.records[0].seq(), cut_at);

    // Asked for a point before that snapshot, nothing is dropped: those records are what
    // gets a reader there.
    assert_eq!(j.from_seq(0).records.len(), rotated.len());

    // And the recorder's default (one file, read then trim) says the same thing.
    let dir = std::env::temp_dir().join(format!("snapseq-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a dir");
    let path = dir.join("cut.scj");
    let bytes = journal::write_with(0, &BTreeMap::new(), &rotated);
    std::fs::write(&path, &bytes).expect("write");
    let mut from = journal::File::read(path.to_str().expect("path"));
    let loaded = from
        .load_from(usize::MAX)
        .expect("a read")
        .expect("a journal");
    assert_eq!(loaded.records, trimmed.records, "load_from trims the same way");
    std::fs::remove_dir_all(&dir).ok();
}

/// A record carries a checksum of its own bytes, so a file damaged after the fact says
/// which record it is — not "this journal does not parse".
#[test]
fn a_record_whose_bytes_changed_is_named() {
    let g = sum();
    let whole = exec::run(&g, true).expect("run");
    let mut bytes = journal::write(0, &whole.entries);
    let len = bytes.len();
    // The last byte of the first record is part of its checksum: changing it changes
    // nothing a reader would otherwise notice.
    let first_record_end = {
        // MAGIC(4) + version(1) + fingerprint(8) + one varint for zero inputs = 14.
        let mut at = 14;
        let mut len: u64 = 0;
        let mut shift = 0;
        while at < bytes.len() {
            let b = bytes[at];
            at += 1;
            len |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        at + len as usize
    };
    bytes[first_record_end - 1] ^= 0xff;
    assert_eq!(bytes.len(), len);

    let why = match journal::read(&bytes) {
        Ok(_) => panic!("the bytes were changed, so the record must not read back"),
        Err(e) => e,
    };
    assert!(why.contains("record 1"), "{why}");
    assert!(
        why.contains("checksum"),
        "it says what is wrong, not just that something is: {why}"
    );
}

/// A run that parks keeps a journal growing, and a snapshot lets the file shed everything
/// before it — by itself, on the write that crosses the line, and without breaking what is
/// appended afterwards.
#[test]
fn a_journal_compacts_itself_once_a_snapshot_lets_it() {
    let g = sum();
    let mut whole = Vec::new();
    let run = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        std::sync::Arc::new(score_core::Methods::std()),
        0,
    )
    .expect("an instance");
    run.run(false, Some(&mut |r: &journal::Record| whole.push(r.clone())))
        .expect("the run");
    assert!(whole.len() >= 3, "records to cut between: {}", whole.len());

    let mut part = exec::Instance::new(
        std::sync::Arc::new(g),
        &BTreeMap::new(),
        std::sync::Arc::new(score_core::Methods::std()),
        0,
    )
    .expect("an instance");
    part.run_at_most(Some(2), false, &mut |_| {}).expect("two firings");
    let snap = part.snapshot().expect("the frame is the whole state");

    let dir = std::env::temp_dir().join(format!("compact-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a dir");
    let path = dir.join("grow.scj");
    let path = path.to_str().expect("a path");

    let mut w = journal::File::create(path).expect("a file");
    w.compact_at(120);
    w.begin(0, &BTreeMap::new()).expect("a header");
    w.save(&whole[..1]).expect("one record");
    w.save(&[journal::Record::From(snap)]).expect("a snapshot");
    for r in &whole[1..] {
        w.save(std::slice::from_ref(r)).expect("a record");
    }

    let mut rd = journal::File::read(path);
    let after = rd.load().expect("read").expect("a journal");
    assert!(
        matches!(after.records[0], journal::Record::From(_)),
        "the file starts at the snapshot now: {:?}",
        after.records[0]
    );
    assert_eq!(
        after.records.len(),
        whole.len(),
        "one record went: the one before the snapshot"
    );
    assert_eq!(
        after.records.last().expect("a last record").seq(),
        whole.last().expect("a last record").seq(),
        "and nothing after the snapshot was touched"
    );

    // A record appended after the rewrite must still read back: the interning table
    // carried over, so name ids agree with what the file already said.
    let later = score_core::exec::Entry {
        seq: 99,
        frame: 0,
        node: "x".to_string(),
        op: "add".to_string(),
        port: "out".to_string(),
        value: Value::Int(7),
    };
    w.save(&[journal::Record::Fired(later)]).expect("a record after the rewrite");

    let mut rd = journal::File::read(path);
    let final_journal = rd.load().expect("read").expect("a journal");
    assert_eq!(final_journal.records.last().expect("a last record").seq(), 99);
    std::fs::remove_dir_all(&dir).ok();
}

/// A journal someone else is still writing: the tail parses the bytes that arrived, keeps
/// its place, and does not mistake a half-written record for a bad file.
#[test]
fn a_tail_reads_only_what_arrived() {
    let g = sum();
    let mut whole = Vec::new();
    let run = exec::Instance::new(
        std::sync::Arc::new(g),
        &BTreeMap::new(),
        std::sync::Arc::new(score_core::Methods::std()),
        0,
    )
    .expect("an instance");
    run.run(false, Some(&mut |r: &journal::Record| whole.push(r.clone())))
        .expect("the run");
    assert!(whole.len() >= 3, "records to arrive in two batches: {}", whole.len());

    let dir = std::env::temp_dir().join(format!("tail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a dir");
    let path = dir.join("live.scj");
    let path = path.to_str().expect("a path");

    let mut w = journal::File::create(path).expect("a file");
    w.begin(0, &BTreeMap::new()).expect("a header");
    w.save(&whole[..2]).expect("the first two");

    let mut tail = journal::Tail::new();
    let bytes = std::fs::read(path).expect("read");
    match tail.feed(&bytes).expect("feed") {
        journal::Step::More(new) => assert_eq!(new, whole[..2].to_vec()),
        other => panic!("the first poll hands back what is there: {other:?}"),
    }
    assert!(
        matches!(tail.feed(&bytes).expect("feed"), journal::Step::Nothing),
        "the same bytes again are nothing new"
    );

    w.save(&whole[2..]).expect("the rest");
    let bytes = std::fs::read(path).expect("read");
    match tail.feed(&bytes).expect("feed") {
        journal::Step::More(new) => assert_eq!(new, whole[2..].to_vec()),
        other => panic!("the second poll hands back only what arrived: {other:?}"),
    }
    assert_eq!(
        tail.journal().records,
        whole,
        "and the reader holds the whole run"
    );

    // A record still being written is a wait, not a refusal: the tail keeps its place and
    // says nothing, then reads that record when its last byte arrives.
    let mut early = journal::Tail::new();
    let cut = bytes.len() - 1;
    match early.feed(&bytes[..cut]).expect("feed") {
        journal::Step::More(new) => assert_eq!(new, whole[..whole.len() - 1].to_vec()),
        other => panic!("all but the last record: {other:?}"),
    }
    match early.feed(&bytes).expect("feed") {
        journal::Step::More(new) => assert_eq!(new, whole[whole.len() - 1..].to_vec()),
        other => panic!("the last record, once it is whole: {other:?}"),
    }

    // A file that got shorter was rewritten: the tail starts again and says so, rather
    // than reading the shorter file as if it continued the longer one.
    let short = journal::write_with(0, &BTreeMap::new(), &whole[..1]);
    match tail.feed(&short).expect("feed") {
        journal::Step::Replaced(all) => assert_eq!(all, whole[..1].to_vec()),
        other => panic!("a shorter file is a replaced file: {other:?}"),
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A host may answer a phase's steps itself: `op()` says which step is whose and
/// `inputs()` says what it was given. That is the pair a host with a door of its own
/// needs — gravity's door is not `Send + Sync`, so it cannot sit in a `Methods` layer,
/// and its ops (`call`, `send`) are not methods of this language at all.
#[test]
fn a_host_answers_a_step_with_the_op_and_ports_the_step_names() {
    let mut g = Graph::default();
    g.nodes.push(Node {
        name: "row".to_string(),
        op: "call".to_string(),
        args: BTreeMap::from([("code".to_string(), Arg::Lit(Value::Int(7)))]),
        out_port: "out".to_string(),
        line: 0,
    });
    g.nodes.push(step("show", "print", "out"));
    wire(&mut g, "row", "show", "value");

    let mut inst = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        std::sync::Arc::new(score_core::Methods::std()),
        0,
    )
    .expect("an instance");

    let mut answered = 0;
    while let Some(phase) = inst.claim(&mut |_| {}).expect("claim") {
        let mut values = Vec::new();
        for s in phase.steps() {
            if s.op() == "call" {
                // The host's own answer: it read the port the program wrote.
                assert_eq!(s.inputs().get("code"), Some(&Value::Int(7)), "the code row is an argument");
                assert_eq!(s.node(), "row");
                answered += 1;
                values.push(Some(score_core::methods::Answer::Value(Value::Int(42))));
            } else {
                values.push(None);
            }
        }
        inst.submit_values(phase, values, false, &mut |_| {}).expect("submit");
    }
    let run = inst.run(false, None).expect("run");
    assert_eq!(answered, 1, "the host answered its own step");
    assert_eq!(
        run.values.get(&("row".to_string(), "out".to_string())),
        Some(&Value::Int(42)),
        "and the value it answered with is the one the run carries"
    );
}
