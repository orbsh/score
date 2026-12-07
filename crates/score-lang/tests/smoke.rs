use std::collections::BTreeMap;

use score_core::{Graph, Ty, Value, exec, journal, methods::Answer, validate};
use score_lang::parser;

/// The examples are claims that the surface can say something, and one of the
/// things it can say is a step the run supplies. A layer over `std` that answers
/// `recall` with a short list is enough for that claim; what a real layer does
/// with the ports is not this crate's subject.
struct AnyLayer;

impl score_core::MethodTable for AnyLayer {
    fn signatures(&self) -> Vec<score_core::Interface> {
        vec![
            score_core::Interface::new(
                "recall",
                vec![score_core::Param::new("query", Ty::Text)],
                Ty::List(Box::new(Ty::Text)),
            )
            .describe("recall, as this test implements it"),
        ]
    }

    fn invoke(&self, _op: &str, _ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
        Ok(Answer::Value(Value::List(vec![
            Value::Text("a".to_string()),
            Value::Text("b".to_string()),
        ])))
    }
}

/// `std` plus the one layer above it.
fn bound_table() -> score_core::Methods {
    score_core::Methods::std().layer(AnyLayer)
}

fn build(src: &str) -> Graph {
    let g = parser::parse(src).expect("parse");
    validate::validate(&g).expect("validate");
    g
}

/// The same program, and the same two gates: with the method table in play the
/// parser and the validator ask no existence question at all (score ADR-0001), so
/// this is `build` — the helper stays only so the tests read as what they are
/// about.
fn build_bound(src: &str) -> Graph {
    build(src)
}

/// The value a method answered with; a wait is not a value, and no test here
/// asks a method that waits.
fn value_of(a: Answer) -> Value {
    match a {
        Answer::Value(v) => v,
        Answer::Pending { key } => panic!("`{key}` waits, and this test wants a value"),
    }
}

#[test]
fn sum_runs() {
    let g = build(include_str!("../../../examples/sum.score"));
    let run = exec::run(&g, false).expect("run");
    let total = run.values.get(&("total".to_string(), "out".to_string()));
    assert_eq!(total, Some(&Value::Int(5)));
}

#[test]
fn chain_passes_through_ports() {
    let g = build(include_str!("../../../examples/chain.score"));
    let run = exec::run(&g, false).expect("run");
    assert!(
        run.order.iter().any(|n| n.starts_with("add_")),
        "order: {:?}",
        run.order
    );
}

#[test]
fn branch_takes_exactly_one_arm() {
    let g = build(include_str!("../../../examples/branch.score"));
    let run = exec::run(&g, false).expect("run");
    let prints = run.order.iter().filter(|n| n.starts_with("print_")).count();
    assert_eq!(prints, 1, "order: {:?}", run.order);
    assert_eq!(run.skipped.len(), 1, "skipped: {:?}", run.skipped);
}

#[test]
fn newlines_are_layout() {
    let one = "s = lit(value: 1)\ns -> add<a|out>(b: 1) -> print\n";
    let split = "s = lit(value: 1)\ns -> add<a|out>(b: 1)\n->print\n";
    let a = parser::parse(one).expect("one");
    let b = parser::parse(split).expect("split");
    assert_eq!(a.nodes.len(), b.nodes.len());
    assert_eq!(a.edges.len(), b.edges.len());
}

#[test]
fn a_list_grows() {
    let g = build(include_str!("../../../examples/grow.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("ys".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Int(0),
            Value::Int(1),
            Value::Int(2),
            Value::Int(99)
        ]))
    );
    assert_eq!(
        run.values.get(&("zs".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Int(0),
            Value::Int(1),
            Value::Int(2),
            Value::Int(0),
            Value::Int(1),
            Value::Int(2),
            Value::Int(99)
        ]))
    );
}

#[test]
fn two_lists_of_different_element_types_make_one_list() {
    // `cat` narrows to what both sides are. When the sides are both lists but
    // not the same list, the result is still a list — what widens is the
    // element, to what either side holds, exactly as `[1, "x"]` written by hand
    // reads. Answering the union of the two whole types instead said the result
    // might not be a list at all, and refused to hand it to any list port.
    let g = build(
        "a = lit(value: [1])\nb = lit(value: [\"x\"])\nc = cat(a: a, b: b)\n\
         d = lit(value: [1, \"x\"])\n",
    );
    let at = |name: &str| g.node_tys.get(name).cloned();
    assert_eq!(
        at("c"),
        at("d"),
        "the joined list and the written one differ"
    );
    assert_eq!(
        at("c").map(|t| t.name()),
        Some("List<Int | Text>".to_string())
    );

    // A mixed list is a list of things, not a list of ints: the port takes it,
    // and what fails is the element, with the element named.
    let g = build(
        "a = lit(value: [1])\nb = lit(value: [\"x\"])\nc = cat(a: a, b: b)\ns = sum(xs: c)\n",
    );
    let e = match exec::run(&g, false) {
        Ok(_) => panic!("`sum` must not add a text"),
        Err(e) => e,
    };
    assert_eq!(
        e,
        "`s` (line 4): `sum.xs element` wants Int, got Text(\"x\")"
    );

    // A text joined to a list is not a list at all, so that one is still refused
    // while the program is read.
    let g = parser::parse(
        "a = lit(value: [1])\nb = lit(value: \"x\")\nc = cat(a: a, b: b)\ns = sum(xs: c)\n",
    )
    .expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(
        e.contains("`s.xs` wants List<Dyn>, got List<Int> | Text"),
        "{e}"
    );
}

#[test]
fn a_recursion_with_no_arm_that_stops_is_stopped_by_its_frames() {
    // The claim is that the ceiling is frames, not memory: a body that never takes
    // an arm that stops it is refused at a thousand frames and named. Nothing
    // asserted this, so a runaway recursion was only ever known to end somehow.
    let g = build(
        "def down(n: Int) -> (out: Int) {\n  m = sub(a: n, b: 1)\n  r = down(n: m)\n  \
         out = id(v: r)\n}\nstart = lit(value: 3)\nnever = down(n: start)\n",
    );
    let e = match exec::run_limited(
        &g,
        false,
        exec::Limits {
            frames: Some(1000),
            ..exec::Limits::none()
        },
    ) {
        Ok(_) => panic!("a recursion with no way out must be stopped"),
        Err(e) => e,
    };
    assert_eq!(
        e,
        "`down` went more than 1000 frames deep; the recursion is not terminating"
    );
}

#[test]
fn a_body_may_take_more_than_the_element() {
    // A container hands the element to the body's first parameter (the
    // accumulator's second), and everything after that is named at the call site
    // and read as an ordinary parameter. The README has said so for a while; no
    // test did, so neither the binding nor the three complaints about getting it
    // wrong were held to anything.
    let g = build(
        "xs = lit(value: [1, 2, 3, 4])\nlimit = lit(value: 2)\n\
         def under(x: Int, cap: Int) -> (out: Bool) {\n  out = lt(a: x, b: cap)\n}\n\
         def times(x: Int, k: Int) -> (out: Int) {\n  out = mul(a: x, b: k)\n}\n\
         small = filter(xs: xs, f: under, cap: limit)\nk = lit(value: 10)\n\
         big = map(xs: xs, f: times, k: k)\n",
    );
    let run = exec::run(&g, false).expect("run");
    let at = |name: &str| {
        run.values
            .get(&(name.to_string(), "out".to_string()))
            .cloned()
    };
    assert_eq!(at("small"), Some(Value::List(vec![Value::Int(1)])));
    assert_eq!(
        at("big"),
        Some(Value::List(vec![
            Value::Int(10),
            Value::Int(20),
            Value::Int(30),
            Value::Int(40)
        ]))
    );

    // `fold` threads its accumulator through the second parameter, so a body's own
    // extra parameter is the third.
    let g = build(
        "xs = lit(value: [1, 2, 3])\nbase = lit(value: 100)\n\
         def shift(acc: Int, x: Int, b: Int) -> (out: Int) {\n  t = add(a: acc, b: x)\n  \
         out = add(a: t, b: b)\n}\n\
         s = fold(xs: xs, f: shift, acc: base, b: base)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("s".to_string(), "out".to_string())),
        Some(&Value::Int(406))
    );

    // Leaving one out is refused while the program is read, naming the parameter.
    let body = "xs = lit(value: [1, 2])\n\ndef under(x: Int, cap: Int) -> (out: Bool) {\n  \
                out = lt(a: x, b: cap)\n}\n\n";
    assert_eq!(
        parser::parse(&format!("{body}small = filter(xs: xs, f: under)\n")).expect_err("refuse"),
        "line 7: `filter` needs `cap: <value>` for a parameter of `f`"
    );
    // And a name that is neither the container's nor the body's says which are.
    assert_eq!(
        parser::parse(&format!(
            "{body}small = filter(xs: xs, f: under, zzz: xs)\n"
        ))
        .expect_err("refuse"),
        "line 7: `filter` has no port `zzz`; it takes `f`, `xs`, plus `f`'s own (cap)"
    );
}

#[test]
fn a_line_that_does_not_parse_says_what_is_missing() {
    // The parser meets the same handful of mistakes over and over — a body that
    // declares an entry, a second entry, a bracket left open, a const that is not
    // a literal — and each one has its own sentence. None of these was asserted.
    for (src, want) in [
        (
            "def f() -> (out: Int) {\n  input x: Int\n  out = lit(value: 1)\n}\n",
            "line 2: a def body cannot declare an `input`",
        ),
        (
            "input a: Int\ninput b: Int\n",
            "line 2: this program already declares an input; a program has one entry",
        ),
        (
            "xs = lit(value: [1, 2\n",
            "line 1: expected `,` or `]` in a list, got the end of the line",
        ),
        (
            "r = lit(value: {a: 1\n",
            "line 1: expected `,` or `}` in a record, got the end of the line",
        ),
        (
            "def f(x: List<Int) -> (out: Int) { out = len(x: x) }\n",
            "line 1: `List<…>` needs a closing `>`",
        ),
        (
            "a = lit(value: 1) b\n",
            "line 1: trailing tokens after the call to `a`",
        ),
        (
            "a = lit(value: 1)\na ->\n",
            "line 2: an arrow needs a step after it",
        ),
        ("const K = x\n", "line 1: `const K` needs a literal"),
    ] {
        assert_eq!(parser::parse(src).expect_err("must refuse"), want);
    }
}

#[test]
fn what_a_value_or_a_shape_is_wrong_about_says_which() {
    // Every complaint here is reachable from an ordinary program and none of them
    // was in a test: a field that is not there, a `get` on something that is not
    // a record, a list that cannot be ordered, a count of zero. A message nobody
    // asserts is a message that can rot, and these are the ones a reader meets
    // when their program is nearly right.
    for (src, want) in [
        (
            "r = record(a: 1)\nv = get(r: r, key: \"b\")\n",
            "`v` (line 2): `get`: the record has no field `b`",
        ),
        (
            "xs = lit(value: [1])\nv = get(r: xs, key: \"a\")\n",
            "`v` (line 2): `get.r` wants Record, got List<Int>",
        ),
        (
            "xs = lit(value: [1, \"b\"])\ns = sort(xs: xs)\n",
            "`s` (line 2): `sort` orders a list of Int or of Text, not a mix",
        ),
        (
            "r = rand(sides: 0)\n",
            "`r` (line 1): `rand.sides` wants a positive Int, got Int(0)",
        ),
        (
            "r = range(n: 3, step: 0)\n",
            "`r` (line 1): `range` wants a step that is not zero",
        ),
        (
            "r = record(a: 1)\nd = del(r: r, key: \"b\")\n",
            "`d` (line 2): `del`: the record has no field `b`",
        ),
        (
            "xs = lit(value: [{k: 1}, {k: \"a\"}])\n\
             def keyk(r: Record) -> (out: Dyn) {\n  out = get(r: r, key: \"k\")\n}\n\
             s = sort_by(xs: xs, f: keyk)\n",
            "`s` (line 5): `sort_by` keys mix Int and Text: a list cannot be ordered two ways",
        ),
        (
            "xs = lit(value: [{k: [1]}])\n\
             def keyk(r: Record) -> (out: Dyn) {\n  out = get(r: r, key: \"k\")\n}\n\
             s = sort_by(xs: xs, f: keyk)\n",
            "`s` (line 5): `sort_by` wants an Int or a Text key, got List<Int>",
        ),
    ] {
        let e = exec::run(&build(src), false).expect_err("must refuse");
        assert_eq!(e, want);
    }

    // The same for a shape the validator can see before anything runs.
    let g = parser::parse(
        "a = lit(value: 1)\np = print()\nq = print()\na -[out < 2]-> p<value|>\na -> q<value|>\n",
    )
    .expect("parse");
    assert_eq!(
        validate::validate(&g).expect_err("must refuse"),
        "line 4: `a.out` mixes conditional and unconditional edges"
    );
}

#[test]
fn a_node_that_never_fires_is_skipped_even_when_it_waits() {
    // The two numbers a run reports are not exclusive, and the reader who takes
    // them for exclusive will read `2 skipped` and go looking for two nodes that
    // never came up. `batch` holds three arrivals it has not used — the
    // `waiting:` line names it for that — and it also never fired, which is what
    // skipped counts. `p` comes after it and never came up at all.
    let g = build(
        "a1 = lit(value: 1)\na2 = lit(value: 2)\na3 = lit(value: 3)\n\
         batch = collect(n: 5)\na1 -> batch<x|>\na2 -> batch<x|>\na3 -> batch<x|>\n\
         p = print()\nbatch -> p<value|>\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(run.skipped, vec!["batch".to_string(), "p".to_string()]);
    assert_eq!(run.waiting.len(), 1, "only `batch` holds an arrival");
    assert!(
        run.order.len() == 3,
        "the three literals fired: {:?}",
        run.order
    );
}

#[test]
fn push_refuses_a_non_list() {
    // A literal carries its own type, so this is refused while the program is
    // read rather than when `push` is about to run.
    let g = parser::parse("t = lit(value: \"abc\")\nx = push(xs: t, v: t)\n").expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(e.contains("`x.xs` wants List<Dyn>, got Text"), "{e}");
}

#[test]
fn a_value_goes_to_text_and_back() {
    let g = build(include_str!("../../../examples/convert.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("s".to_string(), "out".to_string())),
        Some(&Value::Text("42".to_string()))
    );
    assert_eq!(
        run.values.get(&("m".to_string(), "out".to_string())),
        Some(&Value::Int(42))
    );
}

#[test]
fn a_value_prints_as_text_and_that_is_not_json() {
    // `to_text` renders the way `print` does, so what `print` writes is checked
    // here: containers in brackets, fields in name order, a variant as its name
    // and its fields, and text as itself — no quotes, no escapes.
    let rendered = |src: &str, node: &str| {
        let g = build(src);
        let run = exec::run(&g, false).expect("run");
        match run.values.get(&(node.to_string(), "out".to_string())) {
            Some(Value::Text(t)) => t.clone(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(rendered("t = to_text(v: [])\n", "t"), "[]");
    assert_eq!(rendered("t = to_text(v: {})\n", "t"), "{}");
    assert_eq!(rendered("t = to_text(v: true)\n", "t"), "true");
    assert_eq!(
        rendered("t = to_text(v: [1, \"b\", {k: 1}])\n", "t"),
        "[1, b, {k: 1}]"
    );
    assert_eq!(
        rendered("t = to_text(v: {sku: \"a\", qty: 2})\n", "t"),
        "{qty: 2, sku: a}",
        "fields come out in name order, not the order they were written"
    );
    assert_eq!(
        rendered(
            "enum B { Full { v: Int } }\nf = Full(v: 7)\nt = to_text(v: f)\n",
            "t"
        ),
        "Full {v: 7}"
    );

    // The consequence: text is written as itself, so the number 3 and the text
    // `3` read the same. `to_json` is the rendering that keeps them apart, and
    // the one that comes back through `--in`.
    let three = build("t = to_text(v: 3)\nu = to_text(v: \"3\")\n");
    let run = exec::run(&three, false).expect("run");
    let of = |n: &str| run.values.get(&(n.to_string(), "out".to_string())).cloned();
    assert_eq!(of("t"), of("u"), "the number and the text read the same");

    let json = build("a = to_json(v: 3)\nb = to_json(v: \"3\")\n");
    let run = exec::run(&json, false).expect("run");
    let of = |n: &str| run.values.get(&(n.to_string(), "out".to_string())).cloned();
    assert_eq!(of("a"), Some(Value::Text("3".to_string())));
    assert_eq!(of("b"), Some(Value::Text("\"3\"".to_string())));
}

#[test]
fn to_int_refuses_what_it_cannot_read() {
    let g = build("t = lit(value: \"4x\")\nn = to_int(text: t)\n");
    let e = exec::run(&g, false).expect_err("run");
    assert!(e.contains("cannot read `4x`"), "{e}");
}

#[test]
fn a_record_is_a_dictionary() {
    let g = build(include_str!("../../../examples/dict.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("ks".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Text("a".to_string()),
            Value::Text("b".to_string())
        ]))
    );
    assert_eq!(
        run.values.get(&("yes".to_string(), "out".to_string())),
        Some(&Value::Bool(true))
    );
}

#[test]
fn a_struct_is_not_a_dictionary() {
    let src = "struct Person {\n  name: Text\n  age: Int\n}\np = Person(name: \"ada\", age: 36)\nx = put(r: p, key: \"z\", value: 1)\n";
    let g2 = parser::parse(src).expect("parse");
    let e = validate::validate(&g2).expect_err("a struct is not a record");
    assert!(e.contains("wants Record"), "{e}");
    assert!(e.contains("got Person"), "{e}");
}

#[test]
fn a_field_read_carries_the_field_type() {
    let src = "struct Person {\n  name: Text\n  age: Int\n}\ndef id_int(n: Int) -> (out: Int) {\n  out = add(a: n, b: 0)\n}\np = Person(name: \"ada\", age: 36)\na = get(r: p, key: \"age\")\nok = id_int(n: a)\n";
    let g = build(src);

    let bad = format!(
        "{}def id_text(t: Text) -> (out: Text) {{\n  out = cat(a: t, b: \"\")\n}}\nbad = id_text(t: a)\n",
        src
    );
    let e = parser::parse(&bad).expect_err("a Text port cannot take an Int field");
    assert!(e.contains("wants Text, got Int"), "{e}");
    assert_eq!(g.nodes.iter().filter(|n| n.name == "ok").count(), 1);
}

#[test]
fn a_field_the_struct_lacks_is_rejected() {
    let src = "struct Person {\n  name: Text\n  age: Int\n}\np = Person(name: \"ada\", age: 36)\nx = get(r: p, key: \"nmae\")\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("validate");
    assert!(e.contains("does not have"), "{e}");
}

#[test]
fn a_list_names_what_it_holds() {
    let src = "def total(xs: List<Int>) -> (out: Int) {\n  out = sum(xs: xs)\n}\nxs = range(n: 4)\nt = total(xs: xs)\n";
    let g = build(src);
    assert_eq!(
        g.sigs.get("total").map(|(params, _)| params[0].1.clone()),
        Some(Ty::List(Box::new(Ty::Int)))
    );
    assert!(
        score_lang::render::graph_text(&g).contains("def total(xs: List<Int>) -> (out: Int)"),
        "the element type is part of the signature"
    );
}

#[test]
fn a_list_of_the_wrong_element_is_rejected() {
    let src = "def words(xs: List<Text>) -> (out: Int) {\n  out = len(x: xs)\n}\nxs = range(n: 3)\nw = words(xs: xs)\n";
    let e = parser::parse(src).expect_err("parse");
    assert!(e.contains("wants List<Text>"), "{e}");
    assert!(e.contains("got List<Int>"), "{e}");
}

#[test]
fn no_value_has_an_unknown_type() {
    // `Any` is not a type any more: a port either says what it carries or says
    // `Dyn`, whose shape arrives with the value. What this pins is that the
    // language cannot be asked for the shrug, and that no example is left
    // carrying a type nobody wrote — every node answers, and the listing never
    // says `Any`.
    let g = parser::parse("def f(x: Any) -> (out: Int) {\n  out = lit(value: 1)\n}\n")
        .expect_err("`Any` is refused where it is read");
    assert!(g.contains("`Any` is not a type here"), "{g}");

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).expect("examples dir") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("score") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read");
        let g = build_bound(&src);
        let text = score_lang::render::graph_text(&g);
        assert!(
            !text.contains(": Any"),
            "{}: the listing still says Any\n{text}",
            path.display()
        );
        seen += 1;
    }
    assert!(seen >= 18, "only {seen} examples");
}
#[test]
fn a_run_hands_each_firing_over_as_it_happens() {
    // A journal is only worth writing if it is written while the run goes: a run
    // killed halfway has to leave the entries it made. So the driver offers each
    // entry the moment it is recorded, in the order it recorded them.
    let mut g = build(include_str!("../../../examples/sum.score"));
    let ran = exec::run(&g, false).expect("run");
    let mut seen: Vec<(usize, String, String)> = Vec::new();
    let seed = BTreeMap::new();
    let live = exec::run_from_methods_live(
        &mut g,
        false,
        &seed,
        0,
        &score_core::Methods::std(),
        &mut |r: &journal::Record| {
            if let journal::Record::Fired(e) = r {
                seen.push((e.seq, e.node.clone(), e.port.clone()));
            }
        },
    )
    .expect("run");
    let recorded: Vec<(usize, String, String)> = ran
        .entries
        .iter()
        .map(|e| (e.seq, e.node.clone(), e.port.clone()))
        .collect();
    assert!(!seen.is_empty(), "sum.score fires");
    assert_eq!(seen, recorded, "the same firings, in the same order");
    assert_eq!(live.entries.len(), ran.entries.len());

    // A run with nothing to journal never sees the sink called.
    let mut g = build("a = lit(value: 1)\n");
    let mut none = 0usize;
    exec::run_from_methods_live(
        &mut g,
        false,
        &BTreeMap::new(),
        0,
        &score_core::Methods::std(),
        &mut |_: &journal::Record| none += 1,
    )
    .expect("run");
    assert_eq!(none, 1, "`a` fires once");
}

#[test]
fn what_a_container_s_body_leaves_is_read_before_the_run() {
    // The run has always said `` `filter` wants a Bool from the body, got Int ``;
    // now the same sentence is said while the program is read, because the
    // operator table states what each body has to leave.
    let src = "def bump(x: Int) -> (out: Int) {\n  out = add(a: x, b: 1)\n}\n\
               xs = lit(value: [1, 2])\nys = filter(f: bump, xs: xs)\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("a Bool is wanted");
    assert!(
        e.contains("`ys` (filter) needs a body that leaves Bool, and `bump` leaves Int"),
        "{e}"
    );

    // `fold` says the body leaves whatever the accumulator is, which only the
    // call's own argument says: an Int accumulator with a body handing back a
    // Text is refused here too.
    let src = "def joins(acc: Int, x: Int) -> (out: Text) {\n  out = lit(value: \"x\")\n}\n\
               xs = lit(value: [1, 2])\nt = fold(acc: 0, f: joins, xs: xs)\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("the accumulator is an Int");
    assert!(
        e.contains("`t` (fold) needs a body that leaves Int, and `joins` leaves Text"),
        "{e}"
    );

    // A body whose exit nobody can type is not refused: `Dyn` is not a claim
    // about the value, and the run is where it is found out.
    let ok = "def bump(x: Int) -> (out: Int) {\n  out = add(a: x, b: 1)\n}\n\
              xs = lit(value: [1, 2])\nys = map(f: bump, xs: xs)\n";
    let g = build(ok);
    assert!(score_lang::render::graph_text(&g).contains("ys  map  .out: List<Int>"));
}

#[test]
fn the_table_says_what_an_operator_promises() {
    // `at`, `id`, `fold`, `take`, `push` and `select` name an open type in the
    // table instead of being derived one by one; what the table says is what
    // the node answers, so the two cannot drift apart.
    let g = build(
        "xs = lit(value: [\"a\", \"b\"])\n\
         one = at(xs: xs, index: 0)\nsame = id(v: one)\n\
         kept = take(xs: xs, n: 1)\nback = reverse(xs: kept)\n\
         nums = lit(value: [1])\nmixed = push(xs: nums, v: \"a\")\n\
         b = lit(value: true)\n\
         picked = select(cond: b, then: one, else: \"z\")\n\
         mixed_pick = select(cond: b, then: one, else: 1)\n",
    );
    let text = score_lang::render::graph_text(&g);
    assert!(text.contains("one  at  .out: Text"), "{text}");
    assert!(text.contains("same  id  .out: Text"), "{text}");
    assert!(text.contains("kept  take  .out: List<Text>"), "{text}");
    assert!(text.contains("back  reverse  .out: List<Text>"), "{text}");
    // A list of Ints with a Text pushed in holds both.
    assert!(
        text.contains("mixed  push  .out: List<Int | Text>"),
        "{text}"
    );
    // A select is not narrowed to which arm ran: two Texts name Text, and two
    // different types name both.
    assert!(text.contains("picked  select  .out: Text"), "{text}");
    assert!(
        text.contains("mixed_pick  select  .out: Int | Text"),
        "{text}"
    );

    // A list whose elements nobody knows keeps the shape and loses the element.
    let g = build("r = record(a: 1)\nv = get(r: r, key: \"a\")\nkept = take(xs: v, n: 1)\n");
    let text = score_lang::render::graph_text(&g);
    assert!(text.contains("kept  take  .out: List<Dyn>"), "{text}");
}

#[test]
fn a_generic_def_is_read_at_the_call_site() {
    // `T` is one type per call, bound from what the call was handed: one def
    // serves a list of Ints and a list of Texts, and each call is checked
    // against the binding it made.
    let g = build(
        "def head<T>(xs: List<T>) -> (out: T) {\n  out = at(xs: xs, index: 0)\n}\n\
         nums = lit(value: [1, 2])\nwords = lit(value: [\"a\"])\n\
         h = head(xs: nums)\nw = head(xs: words)\n",
    );
    let text = score_lang::render::graph_text(&g);
    assert!(
        text.contains("def head<T>(xs: List<T>) -> (out: T)"),
        "{text}"
    );
    assert!(text.contains("h  head  .out: Int"), "{text}");
    assert!(text.contains("w  head  .out: Text"), "{text}");

    // What no argument binds stays open, and open is `Dyn`.
    let g = build(
        "def head<T>(xs: List<T>) -> (out: T) {\n  out = at(xs: xs, index: 0)\n}\n\
         r = record(a: 1)\nv = get(r: r, key: \"a\")\nh = head(xs: v)\n",
    );
    let text = score_lang::render::graph_text(&g);
    assert!(text.contains("h  head  .out: Dyn"), "{text}");

    // One type bound two ways is refused, and the sentence names both.
    let g = parser::parse(
        "def pair<T>(a: T, b: T) -> (out: T) {\n  out = id(v: a)\n}\n\
         p = pair(a: 1, b: \"x\")\nprint(value: p)\n",
    )
    .expect("parse");
    let e = validate::validate(&g).expect_err("T cannot be two types");
    assert!(
        e.contains("`T` is one type per call")
            && e.contains("`b`")
            && e.contains("Int")
            && e.contains("Text"),
        "{e}"
    );
}

#[test]
fn a_host_that_describes_its_methods_types_their_nodes() {
    // The binding is the only thing that knows what `recall` carries, so the
    // node is `Dyn` until the host says: then the whole chain below it is
    // checkable, and a port that cannot take it is refused while the program
    // is read.
    let src = "hits = recall(query: \"q\")\nn = len(x: hits)\nprint(value: n)\n";

    let mut g = build_bound(src);
    let text = score_lang::render::graph_text(&g);
    assert!(text.contains("hits  recall  .out: Dyn"), "{text}");

    let iface = score_core::Interface::new(
        "recall",
        vec![score_core::Param::new("query", Ty::Text)],
        Ty::List(Box::new(Ty::Text)),
    );
    score_core::interface::bind(&mut g, &[iface]);
    score_core::types::record_derived(&mut g);
    let text = score_lang::render::graph_text(&g);
    assert!(text.contains("hits  recall  .out: List<Text>"), "{text}");

    // And a method that says it hands back an Int is refused where a list is
    // wanted, which is the point of describing it at all.
    let mut g = build_bound(src);
    score_core::interface::bind(
        &mut g,
        &[score_core::Interface::new(
            "recall",
            vec![score_core::Param::new("query", Ty::Text)],
            Ty::Int,
        )],
    );
    let e = validate::validate(&g).expect_err("`len` cannot count an Int");
    assert!(e.contains("`n.x` wants"), "{e}");
}

#[test]
fn a_layer_declares_what_its_steps_carry_and_the_nodes_get_it() {
    // The other half of "the node is the method's interface": the table is asked
    // at check time, so a run's own layer describes the graph it is about to
    // check. Before this, only the parameters were read — a declared return type
    // never reached the node, and the whole chain below a host step was `Dyn`.
    let table = score_core::Methods::std().layer(score_core::collections::Rand::new());

    let mut g = build("x = rand.int(lo: 1, hi: 6)\ny = add(a: x, b: 1)\n");
    validate::validate_with(&mut g, &table).expect("`rand.int` declares an Int");
    let text = score_lang::render::graph_text(&g);
    assert!(text.contains("x  rand.int  .out: Int"), "{text}");

    // And the chain is checked against that type: an Int is not a list.
    let mut bad = build("x = rand.int(lo: 1, hi: 6)\nn = len(x: x)\n");
    let e = validate::validate_with(&mut bad, &table).expect_err("`len` cannot count an Int");
    assert!(e.contains("`n.x` wants"), "{e}");

    // A declared glob is expanded to the nodes the graph writes, the same way a
    // layer's name is matched: `http.*` speaks for `http.get`.
    struct Family;
    impl score_core::MethodTable for Family {
        fn signatures(&self) -> Vec<score_core::Interface> {
            vec![score_core::Interface::new(
                "http.*",
                vec![score_core::Param::new("path", Ty::Text)],
                Ty::Int,
            )]
        }
        fn invoke(&self, _op: &str, _ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
            Ok(Answer::Value(Value::Int(0)))
        }
    }
    let table = score_core::Methods::std().layer(Family);
    let mut g = build("code = http.get(path: \"/\")\nn = add(a: code, b: 1)\n");
    validate::validate_with(&mut g, &table).expect("`http.*` declares an Int");
    let text = score_lang::render::graph_text(&g);
    assert!(text.contains("code  http.get  .out: Int"), "{text}");
}

#[test]
fn a_known_input_makes_the_output_known() {
    // The sum, the field read off a case, the field read off a struct, the
    // `select` that could hand on either, the `id`, and the `fold` whose
    // accumulator is written down: each node's type follows from what feeds
    // it, and `graph` says so instead of leaving the line blank.
    let g = build(
        "enum Shape {\n  Circle { r: Int }\n  Rect { w: Int, h: Int }\n}\n\
         struct P { name: Text, age: Int }\n\
         first = lit(value: 1)\ns = Circle(r: 5)\n\
         f = get(r: s, key: \"r\")\no = P(name: \"ada\", age: 36)\n\
         nm = get(r: o, key: \"name\")\nb = gt(a: first, b: 1)\n\
         sel = select(cond: b, then: first, else: s)\nsame = id(v: first)\n\
         def bump(acc: Int, x: Int) -> (out: Int) {\n  out = add(a: acc, b: x)\n}\n\
         xs = lit(value: [1, 2])\ntotal = fold(f: bump, acc: first, xs: xs)\n",
    );
    let text = score_lang::render::graph_text(&g);
    for want in [
        "f  get  .out: Int",
        "nm  get  .out: Text",
        "sel  select  .out: Int | Shape",
        "same  id  .out: Int",
        "total  fold  .out: Int",
    ] {
        assert!(text.contains(want), "{want} missing from\n{text}");
    }
}

#[test]
fn a_field_no_case_has_is_refused_where_it_is_read() {
    let src = "enum Shape {\n  Circle { r: Int }\n  Rect { w: Int, h: Int }\n}\n\
               s = Circle(r: 5)\nf = get(r: s, key: \"nope\")\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(
        e.contains("no case of `Shape` has")
            && e.contains("Circle has r")
            && e.contains("Rect has w, h"),
        "{e}"
    );
}

#[test]
fn a_variant_test_needs_a_value_with_cases() {
    // A list and a text have no cases, and the refusal comes while the program
    // is read rather than at the first arrival.
    let cases = [
        (
            "xs = lit(value: [1, 2])\np = print()\nxs -[out |= Circle]-> p<value|>\n",
            "`|=` tests a sum, got List<Int>",
        ),
        (
            "t = lit(value: \"ab\")\np = print()\nt -[out |= Circle]-> p<value|>\n",
            "`|=` tests a sum, got Text",
        ),
    ];
    for (src, want) in cases {
        let g = parser::parse(src).expect("parse");
        let e = validate::validate(&g).expect_err("must be invalid");
        assert!(e.contains(want), "{src}\n{e}");
    }

    // A record is the dynamic side: what is in it is settled when it arrives,
    // so `|=` on one is a run-time question, not a reading one.
    let g = parser::parse("r = record(a: 1)\np = print()\nr -[out |= Circle]-> p<value|>\n")
        .expect("parse");
    assert!(validate::validate(&g).is_ok());
}
#[test]
fn an_arm_carries_the_sum_and_the_def_it_feeds_takes_it() {
    let g = build(include_str!("../../../examples/match.score"));
    // The label defs take `Shape` and give `Text`; nothing in the graph has to
    // guess which case a value is.
    assert!(
        score_lang::render::graph_text(&g).contains(".out: Text"),
        "the type shows in the rendering"
    );
    let e = validate::validate(&g);
    assert!(e.is_ok(), "{e:?}");
}

#[test]
fn a_variant_reports_its_tag_and_fields() {
    let src = "enum Shape {\n  Circle { r: Int }\n  Rect { w: Int, h: Int }\n}\ns = Circle(r: 7)\nt = tag(v: s)\nr = get(r: s, key: \"r\")\nt -> print\nr -> print\n";
    let g = build(src);
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("t".to_string(), "out".to_string())),
        Some(&Value::Text("Circle".to_string()))
    );
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::Int(7))
    );
}

#[test]
fn a_guard_dispatches_on_the_tag() {
    let g = build(
        "enum S {\n  A { v: Int }\n  B { v: Int }\n}\n\
         a = A(v: 1)\nb = B(v: 2)\nx = id()\ny = id()\n\
         a -[A |= A]-> x<v|>\na -[A |= B]-> y<v|>\n\
         b -[B |= A]-> x<v|>\nb -[B |= B]-> y<v|>\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert!(matches!(
        run.values.get(&("x".to_string(), "out".to_string())),
        Some(Value::Variant { tag, .. }) if tag == "A"
    ));
    assert!(matches!(
        run.values.get(&("y".to_string(), "out".to_string())),
        Some(Value::Variant { tag, .. }) if tag == "B"
    ));
}

#[test]
fn a_port_that_tests_cases_accounts_for_every_one() {
    // Adding a variant has to break the arms that forgot it: that is the one
    // thing `match` bought, and it is kept on the arms themselves.
    let src = "enum S {\n  A { v: Int }\n  B { v: Int }\n}\n\
               a = A(v: 1)\nx = id()\na -[A |= A]-> x<v|>\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("validate");
    assert!(e.contains("miss `B`"), "{e}");
}

#[test]
fn a_declared_type_can_name_a_port() {
    let src = "enum Shape {\n  Circle { r: Int }\n}\n\ndef f(s: Shape) -> (out: Text) {\n  out = lit(value: \"ok\")\n}\n";
    let g = build(src);
    assert_eq!(
        g.sigs.get("f").map(|(params, _)| params[0].1.clone()),
        Some(Ty::Named("Shape".to_string()))
    );
}

#[test]
fn an_undeclared_type_name_is_rejected() {
    let src = "def f(x: Shap) -> (out: Int) {\n  out = lit(value: 1)\n}\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("validate");
    assert!(e.contains("does not declare"), "{e}");
}

#[test]
fn a_graph_renders_back_to_text() {
    let g = build(include_str!("../../../examples/enum.score"));
    let text = score_lang::render::graph_text(&g);
    assert!(
        text.contains("enum Shape = Circle { r: Int } | Rect { w: Int, h: Int }"),
        "{text}"
    );
    assert!(text.contains("c.Circle -> print_1.value"), "{text}");

    // A value is spelled the way the reader spells it, so a text cannot be
    // read as a name: the listing has `@` for a reference and nothing else.
    assert!(text.contains("name=\"ada\""), "{text}");
    assert!(
        text.contains("value=\"a shape\""),
        "a text in a body: {text}"
    );

    let ring = build(include_str!("../../../examples/ring.score"));
    assert!(
        score_lang::render::graph_text(&ring).contains("acc.out -> acc.a when out < 5"),
        "the back edge keeps its condition"
    );

    let lists = build(include_str!("../../../examples/literal_value.score"));
    let text = score_lang::render::graph_text(&lists);
    assert!(
        text.contains("(value={gift: true, qty: 3, sku: \"a\"})"),
        "a record prints the way it is written: {text}"
    );
}

#[test]
fn integer_arithmetic_is_checked() {
    // i64, and the operations report rather than wrap (or panic in debug).
    let g = build("a = lit(value: 9223372036854775807)\nb = lit(value: 1)\ns = add(a: a, b: b)\n");
    let e = exec::run(&g, false).expect_err("must fail");
    assert!(e.contains("overflows"), "{e}");

    let g = build("a = lit(value: 9223372036854775807)\nb = lit(value: 2)\np = mul(a: a, b: b)\n");
    let e = exec::run(&g, false).expect_err("must fail");
    assert!(e.contains("`mul` overflows"), "{e}");

    let g = build(
        "a = lit(value: 9223372036854775807)\nb = lit(value: 1)\ns = sub(a: a, b: b)\nprint(value: s)\n",
    );
    let run = exec::run(&g, false).expect("no overflow at the edge");
    assert_eq!(
        run.values.get(&("s".to_string(), "out".to_string())),
        Some(&Value::Int(9223372036854775806))
    );
}

#[test]
fn a_default_arm_covers_the_rest() {
    let g = build(include_str!("../../../examples/default_arm.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("ok_a".to_string(), "out".to_string())),
        Some(&Value::Text("ok".to_string()))
    );
    assert_eq!(
        run.values.get(&("other_b".to_string(), "out".to_string())),
        Some(&Value::Text("other".to_string()))
    );
}

#[test]
fn the_fingerprint_ignores_the_order_defs_were_written_in() {
    // A body carries the defs that had been read before it; that is not part
    // of what the body means, so it stays out of the hash.
    let one = build(
        "def a() -> (out: Int) {\n  out = lit(value: 1)\n}\ndef b() -> (out: Int) {\n  out = lit(value: 2)\n}\nx = a()\ny = b()\n",
    );
    let two = build(
        "def b() -> (out: Int) {\n  out = lit(value: 2)\n}\ndef a() -> (out: Int) {\n  out = lit(value: 1)\n}\nx = a()\ny = b()\n",
    );
    assert_eq!(one.fingerprint(), two.fingerprint());
}

#[test]
fn a_slot_that_no_one_drains_stops_at_its_limit() {
    // One side of a zip that never arrives: everything piles up on `a` and
    // the run refuses to grow past the slot's bound.
    let mut src = String::from(
        "never = lit(value: 5)\nsink = print()\np = zip()\nnever -[out < 0]-> p<b|>\nnever -[*]-> sink<value|>\n",
    );
    for i in 0..1100 {
        src.push_str(&format!("x{i} = lit(value: {i})\nx{i} -> p<a|>\n"));
    }
    let g = build(&src);
    // The bound is the caller's, not the engine's (ADR-0012 §5): a host that
    // would rather have an error than a growing queue asks for one.
    let e = exec::run_limited(
        &g,
        false,
        exec::Limits {
            backlog: Some(exec::BACKLOG_LIMIT),
            ..exec::Limits::none()
        },
    )
    .expect_err("must stop");
    assert!(e.contains("runs ahead of its consumer"), "{e}");
}

#[test]
fn an_element_comes_out_typed_and_a_push_widens_the_list() {
    // `at` gives back what the list holds, so it cannot go into a Text port.
    let e = parser::parse(
        "def wants_text(t: Text) -> (out: Text) {\n  out = upper(text: t)\n}\n\
         xs = range(n: 4)\nfirst = at(xs: xs, index: 2)\nbad = wants_text(t: first)\n",
    )
    .expect_err("must be invalid");
    assert!(e.contains("wants Text, got Int"), "{e}");

    // A fold gives back what its body declared for the accumulator.
    let e = parser::parse(
        "def plus(acc: Int, x: Int) -> (out: Int) {\n  out = add(a: acc, b: x)\n}\n\
         def wants_text(t: Text) -> (out: Text) {\n  out = upper(text: t)\n}\n\
         xs = range(n: 4)\ntotal = fold(f: plus, acc: 0, xs: xs)\nbad = wants_text(t: total)\n",
    )
    .expect_err("must be invalid");
    assert!(e.contains("wants Text, got Int"), "{e}");

    // A push may widen: onto a `List<Int>`, a text makes a list of either,
    // which is no longer a `List<Int>`; another int keeps it one.
    let e = parser::parse(
        "def wants_ints(xs: List<Int>) -> (out: Int) {\n  out = sum(xs: xs)\n}\n\
         xs = range(n: 4)\nys = push(xs: xs, v: \"a\")\nok = wants_ints(xs: ys)\n",
    )
    .expect_err("must be invalid");
    assert!(e.contains("wants List<Int>, got List<Int | Text>"), "{e}");

    let g = build(
        "def wants_ints(xs: List<Int>) -> (out: Int) {\n  out = sum(xs: xs)\n}\n\
         xs = range(n: 4)\nys = push(xs: xs, v: 5)\nok = wants_ints(xs: ys)\n\
         print(value: ok)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("ok".to_string(), "out".to_string())),
        Some(&Value::Int(11))
    );
}

#[test]
fn map_takes_the_element_type_its_body_promises() {
    // A def that declares `out: Int` makes `map` give a `List<Int>`; before
    // this it was `List<Any>` and went into a `List<Text>` port unnoticed.
    let e = parser::parse(
        "def dbl(n: Int) -> (out: Int) {\n  out = mul(a: n, b: n)\n}\n\
         def first_text(xs: List<Text>) -> (out: Text) {\n  out = at(xs: xs, index: 0)\n}\n\
         xs = range(n: 3)\nys = map(xs: xs, f: dbl)\nr = first_text(xs: ys)\n",
    )
    .expect_err("must be invalid");
    assert!(e.contains("wants List<Text>, got List<Int>"), "{e}");

    // Cutting or reordering a list does not change what it holds.
    let e = parser::parse(
        "def first_text(xs: List<Text>) -> (out: Text) {\n  out = at(xs: xs, index: 0)\n}\n\
         xs = range(n: 3)\nys = take(xs: xs, n: 2)\nr = first_text(xs: ys)\n",
    )
    .expect_err("must be invalid");
    assert!(e.contains("got List<Int>"), "{e}");

    // And when the body does promise text, the same program is fine.
    let g = build(
        "def shout(t: Text) -> (out: Text) {\n  out = upper(text: t)\n}\n\
         xs = split(text: \"a,b\", on: \",\")\nys = map(xs: xs, f: shout)\n\
         zs = reverse(xs: ys)\nprint(value: zs)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("zs".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Text("B".to_string()),
            Value::Text("A".to_string())
        ]))
    );
}

#[test]
fn a_declaration_may_fit_on_its_line() {
    // The compact form the README shows is the same declaration as the spread
    // out one: the fingerprint is the graph, and both read to the same graph.
    let inline = build(
        "enum S { A { x: Int } B { y: Int } }\nstruct P { n: Text, a: Int }\n\
         a = A(x: 1)\np = P(n: \"ada\", a: 36)\nprint(value: a)\n",
    );
    let split = build(
        "enum S {\n  A { x: Int }\n  B { y: Int }\n}\n\
         struct P {\n  n: Text\n  a: Int\n}\n\
         a = A(x: 1)\np = P(n: \"ada\", a: 36)\nprint(value: a)\n",
    );
    assert_eq!(
        inline.fingerprint(),
        split.fingerprint(),
        "the same declaration, written two ways"
    );
}

#[test]
fn a_sum_is_dispatched_at_the_edge_that_leaves_it() {
    // Dispatch is a property of the edge, not of the def that receives the
    // value: the arms pick, and the def it feeds takes the whole sum.
    let g = build(include_str!("../../../examples/visitor.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("a".to_string(), "out".to_string())),
        Some(&Value::Int(12))
    );
    assert_eq!(
        run.values.get(&("b".to_string(), "out".to_string())),
        Some(&Value::Int(10))
    );
}

#[test]
fn a_journal_cut_mid_record_says_where_it_stopped() {
    // A journal is one record per firing. A file cut in the middle of one used
    // to be read as a shorter run — the value came back as whatever the half
    // record happened to parse into. A record now says its own length, so a cut
    // inside one is named: it is the firing the file stops in.
    let g = build("a = lit(value: 1)\nprint(value: a)\n");
    let run = exec::run(&g, false).expect("run");
    let bytes = score_core::journal::write(g.fingerprint(), &run.entries);
    let cut = &bytes[..bytes.len() - 3];
    let e = match score_core::journal::read(cut) {
        Ok(_) => panic!("a cut journal must be refused"),
        Err(e) => e,
    };
    assert!(e.contains("stops in the middle of a record"), "{e}");
    assert!(
        e.starts_with("record "),
        "the refusal names the record: {e}"
    );

    // Cutting on a record boundary is a journal with fewer firings, and that is
    // a journal: it reads, and it holds one firing less.
    let whole = score_core::journal::cut(&bytes, run.entries.len() - 1);
    let back = score_core::journal::read(&whole).expect("a journal cut on a boundary reads");
    assert_eq!(
        back.fired().len() + 1,
        score_core::journal::read(&bytes)
            .expect("read")
            .fired()
            .len(),
        "one firing went with the cut record"
    );
}

#[test]
fn a_fallback_edge_is_still_in_flight_when_the_run_resumes() {
    // The condition does not hold, so the `[*]` arm is the one that delivers.
    let g = build("n = lit(value: 3)\nn -[out >= 5]-> print\nn -[*]-> print\n");
    let full = exec::run(&g, false).expect("run");
    let printed = |run: &exec::Run| run.entries.iter().filter(|e| e.node == "print_2").count();
    assert_eq!(printed(&full), 1, "only the fallback fires");

    let text = score_core::journal::write(g.fingerprint(), &full.entries);
    let back = score_core::journal::read(&text).expect("read");

    // Cut right after the literal: it fired, and nothing has taken the value.
    let cut: Vec<exec::Entry> = back
        .fired()
        .into_iter()
        .filter(|e| e.seq <= 1)
        .collect();
    assert_eq!(cut.len(), 1, "the literal is all that is on record");

    let again = exec::resume(&g, false, &cut, &BTreeMap::new(), 1).expect("resume");
    assert_eq!(
        again.entries.iter().filter(|e| e.node == "print_2").count(),
        1,
        "the fallback arrival was in flight and had to be delivered"
    );
}

#[test]
fn a_node_fires_only_when_every_input_has_arrived() {
    // Conjunction is the graph's: two inputs, both must be there. So a value
    // that a guard refused to deliver is the same as a value that never came —
    // the node simply does not fire, and nothing downstream is required to
    // have a value.
    let g = build(
        "f = lit(value: 1)\nn = lit(value: 2)\nno = gt(a: n, b: 99)\nz = id(v: f)\n\
         s = add()\nf -> s<a|>\nz -[no]-> s<b|>\nprint(value: s)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("s".to_string(), "out".to_string())),
        None,
        "one input never arrived, so the node never fired"
    );

    // Disjunction is the graph's too: a port with two in-edges takes each
    // arrival as its own turn, so either side is enough to fire it.
    let g = build(
        "a = lit(value: 1)\nb = lit(value: 2)\np = print()\n\
         a -[out > 5]-> p<value|>\nb -[out > 0]-> p<value|>\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("p".to_string(), "value".to_string())),
        Some(&Value::Int(2)),
        "the second arrival is what fired it"
    );
}

#[test]
fn text_comes_apart_and_goes_back_together() {
    let g = build(
        "line = trim(text: \"  a, b  \")\nparts = split(text: line, on: \", \")\n\
         dashed = replace(text: line, from: \", \", to: \"-\")\n\
         found = contains(text: line, needle: \"b\")\nn = len(x: parts)\n",
    );
    let run = exec::run(&g, false).expect("run");
    let out = |run: &exec::Run, node: &str| {
        run.values
            .get(&(node.to_string(), "out".to_string()))
            .cloned()
    };
    assert_eq!(out(&run, "line"), Some(Value::Text("a, b".to_string())));
    assert_eq!(
        out(&run, "parts"),
        Some(Value::List(vec![
            Value::Text("a".to_string()),
            Value::Text("b".to_string())
        ]))
    );
    assert_eq!(out(&run, "dashed"), Some(Value::Text("a-b".to_string())));
    assert_eq!(out(&run, "found"), Some(Value::Bool(true)));
    assert_eq!(out(&run, "n"), Some(Value::Int(2)));

    // An empty text splits into one empty piece, so the pieces always join
    // back to what came in; splitting on nothing is refused.
    let g = build("t = lit(value: \"\")\nxs = split(text: t, on: \",\")\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        out(&run, "xs"),
        Some(Value::List(vec![Value::Text(String::new())]))
    );

    let g = build("t = lit(value: \"ab\")\nxs = split(text: t, on: \"\")\n");
    let e = exec::run(&g, false).expect_err("must fail");
    assert!(e.contains("needs something to split on"), "{e}");
}

#[test]
fn a_range_may_say_where_it_starts_and_how_it_steps() {
    let ints = |xs: Vec<i64>| Some(Value::List(xs.into_iter().map(Value::Int).collect()));
    let out = |run: &exec::Run, node: &str| {
        run.values
            .get(&(node.to_string(), "out".to_string()))
            .cloned()
    };

    // Left alone they are the 0, 1, 2 it always was.
    let g = build(
        "up = range(n: 3)\nby_ten = range(n: 3, from: 5, step: 10)\n\
                   down = range(n: 4, from: 10, step: -3)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(out(&run, "up"), ints(vec![0, 1, 2]));
    assert_eq!(out(&run, "by_ten"), ints(vec![5, 15, 25]));
    assert_eq!(out(&run, "down"), ints(vec![10, 7, 4, 1]));

    let g = build("xs = range(n: 2, step: 0)\n");
    let e = exec::run(&g, false).expect_err("must fail");
    assert!(e.contains("step that is not zero"), "{e}");

    // Stepping past the end of the integer is reported, not wrapped.
    let g = build("xs = range(n: 3, from: 9223372036854775807, step: 1)\n");
    let e = exec::run(&g, false).expect_err("must fail");
    assert!(e.contains("`range` overflows"), "{e}");
}

#[test]
fn one_name_answers_for_two_shapes() {
    // `len` is one question: how many characters, how many items.
    let g = build(
        "t = lit(value: \"abcd\")\nn = len(x: t)\nxs = range(n: 3)\nm = len(x: xs)\n\
         print(value: n)\nprint(value: m)\n",
    );
    let run = exec::run(&g, false).expect("run");
    let int = |run: &exec::Run, node: &str| {
        run.values
            .get(&(node.to_string(), "out".to_string()))
            .cloned()
    };
    assert_eq!(int(&run, "n"), Some(Value::Int(4)));
    assert_eq!(int(&run, "m"), Some(Value::Int(3)));

    // `cat` joins two texts or two lists, and says so when they disagree.
    let g = build("a = lit(value: \"ab\")\nb = lit(value: \"cd\")\nc = cat(a: a, b: b)\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(int(&run, "c"), Some(Value::Text("abcd".to_string())));

    let g = build("a = lit(value: \"ab\")\nxs = range(n: 2)\nc = cat(a: a, b: xs)\n");
    let e = exec::run(&g, false).expect_err("must fail");
    assert!(e.contains("joins two texts or two lists"), "{e}");

    // Two lists of the same element type stay that type: the union is only
    // what the table can say, and the checker narrows it when both sides
    // agree — so `cat` of two List<Int> is refused where a Text is wanted.
    let g = parser::parse(
        "xs = range(n: 2)\nys = range(n: 2)\nzs = cat(a: xs, b: ys)\nt = upper(text: zs)\n",
    )
    .expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(e.contains("wants Text, got List<Int>"), "{e}");

    // A union on a port takes either shape, and nothing narrows it back.
    let g = build(
        "def f(x: Text | List<Dyn>) -> (out: Int) {\n  out = len(x: x)\n}\n\
         xs = range(n: 2)\nn = f(x: xs)\nprint(value: n)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(int(&run, "n"), Some(Value::Int(2)));

    let g = parser::parse("def f(x: Text | List<Dyn>) -> (out: Int) {\n  out = range(n: x)\n}\n")
        .expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    // A union prints in canonical order, so the same set written either way
    // is one type.
    assert!(e.contains("wants Int, got List<Dyn> | Text"), "{e}");
}

#[test]
#[ignore = "a million firings: run it with --ignored"]
fn a_run_can_be_given_a_step_budget_and_stops_at_it() {
    // The engine has no ceiling of its own (ADR-0012 §5), so a host that wants
    // "an error rather than a hang" asks for one. Slow by nature — a million
    // firings — so it is asked for rather than paid for on every run.
    let g = build(
        "zero = lit(value: 0)\none = lit(value: 1)\ni = add(b: one)\nzero -> i<a|>\ni -[out < 100000000]-> i<a|>\np = print()\ni -[*]-> p<value|>\n",
    );
    let e = match exec::run_limited(
        &g,
        false,
        exec::Limits {
            steps: Some(1_000_000),
            ..exec::Limits::none()
        },
    ) {
        Ok(_) => panic!("the guard never fails, so nothing settles"),
        Err(e) => e,
    };
    assert_eq!(e, "the run passed the 1000000 steps it was given");
}

/// A segment of a rotating journal starts with the state, not with the story: a
/// journal holding one `From` record resumes on its own and carries the run on
/// exactly where the segment began (ADR-0012 §5).
#[test]
fn a_segment_snapshot_is_a_run_that_can_carry_on() {
    let src = concat!(
        "zero = lit(value: 0)\n",
        "one = lit(value: 1)\n",
        "acc = add(b: one)\n",
        "zero -> acc<a|>\n",
        "acc -[out < 5]-> acc<a|>\n",
        "c = collect(n: 2)\n",
        "acc -[out < 5]-> c<x|>\n",
        "print(value: c)\n",
    );
    let g = build(src);
    let methods = score_core::Methods::std();
    let mut inst = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        std::sync::Arc::new(methods.clone()),
        0,
    )
    .expect("an instance");
    let at_three = inst
        .run_at_most(Some(3), false, &mut |_| {})
        .expect("three firings");
    assert!(!at_three.finished, "three firings are not the end");
    let snap = inst.snapshot().expect("the frame is the whole state");
    assert!(!snap.values.is_empty(), "there is state to carry");
    let seq = snap.seq;

    // The segment: a header, one record, nothing else.
    let fp = g.content_fingerprint();
    let bytes = score_core::journal::write_with(fp, &BTreeMap::new(), &[journal::Record::From(snap)]);
    let j = score_core::journal::read(&bytes).expect("a segment");
    assert_eq!(j.records.len(), 1, "one record is the whole segment");
    let carried = exec::resume_instance(&g, &j.records, &BTreeMap::new(), seq, &methods)
        .expect("a segment resumes");
    let from_segment = carried.run(false, None).expect("run on");

    // The same run, driven straight through from the start.
    let whole = inst.run(false, None).expect("run on");
    // `seq` is the last one used, which is what a resume is given as its base:
    // the segment starts numbering after it.
    let tail: Vec<_> = whole
        .entries
        .iter()
        .filter(|e| e.seq > seq)
        .cloned()
        .collect();
    assert_eq!(
        from_segment.entries, tail,
        "the segment carried on where the run was, not somewhere else"
    );
    assert_eq!(
        from_segment.values, whole.values,
        "same state at the end, whichever way it got there"
    );
}

/// `collect` counts arrivals, so what feeds it has to be an edge. A name reads
/// once, the count never comes, nothing is waiting, and the run says `ok` — a
/// program that cannot finish reporting success is the worst shape of a bug, so
/// the reading itself is refused.
#[test]
fn collect_refuses_a_value_where_it_needs_a_series() {
    let e = parser::parse("a = lit(value: 1)\nc = collect(n: 2, x: a)\n")
        .and_then(|g| validate::validate(&g).map(|_| g))
        .expect_err("a name is not a series");
    assert!(
        e.contains("`c.x` is given a value, but `collect` counts arrivals"),
        "{e}"
    );
    assert!(e.contains("feed it with an edge"), "{e}");

    // The same value, as an edge, is a batch of one: legal, and the count says
    // how many it is still short of.
    let g = build("a = lit(value: 1)\nc = collect(n: 2)\na -> c<x|>\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(run.entries.len(), 1, "`a` fires, `c` does not");
}

#[test]
fn a_recursion_stops_because_the_other_arm_never_fires() {
    let g = build(include_str!("../../../examples/recursion.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::Int(120))
    );

    // Two defs may call each other: neither is "before" the other, because the
    // headers of the whole file are read first. Each level still needs its own
    // guard, since a merge takes whichever arm fired.
    let g = build(include_str!("../../../examples/mutual.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("a".to_string(), "out".to_string())),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        run.values.get(&("b".to_string(), "out".to_string())),
        Some(&Value::Bool(true))
    );

    // A condition that never holds means the value never arrives: the node it
    // feeds simply never fires, and nothing downstream is required to have a
    // value — that is how a recursive arm is skipped.
    let g = build(
        "a = lit(value: 1)\nz = id(v: a)\nnever = lit(value: false)\nb = add()\na -> b<a|>\nz -[never]-> b<b|>\nprint(value: a)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert!(run.skipped.contains(&"b".to_string()), "{:?}", run.skipped);

    // The condition has to be a Bool, and a literal knows its own type, so this
    // is refused while the program is read.
    let g = parser::parse("a = lit(value: 1)\nb = add()\na -> b<a|>\na -[out]-> b<b|>\n")
        .expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(e.contains("a condition must be Bool, got Int"), "{e}");
}

#[test]
fn group_by_keeps_the_order_keys_first_showed_up_in() {
    let g = build(include_str!("../../../examples/group_by.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("sizes".to_string(), "out".to_string())),
        Some(&Value::List(vec![Value::Int(3), Value::Int(2)]))
    );

    // [0, 2, 2, 1] grouped by itself: the keys come out 0, 2, 1 — the order
    // they first appeared, not a sorted one.
    let g = build(
        "def itself(x: Int) -> (out: Int) {\n  out = add(a: x, b: 0)\n}\n\
         a = range(n: 1)\nb = push(xs: a, v: 2)\nc = push(xs: b, v: 2)\n\
         d = push(xs: c, v: 1)\ngs = group_by(f: itself, xs: d)\n",
    );
    let run = exec::run(&g, false).expect("run");
    let keys: Vec<Value> = match run.values.get(&("gs".to_string(), "out".to_string())) {
        Some(Value::List(groups)) => groups
            .iter()
            .map(|g| match g {
                Value::Record(fields) => fields.get("key").cloned().expect("a key"),
                other => panic!("expected a group record, got {other:?}"),
            })
            .collect(),
        other => panic!("expected a list of groups, got {other:?}"),
    };
    assert_eq!(keys, vec![Value::Int(0), Value::Int(2), Value::Int(1)]);

    // What `group_by` produces is a list of records, each carrying a key and
    // its items — so the def that reads a group takes a `Record`, and the
    // elements of the groups come from the list it was given.
    let g = build(include_str!("../../../examples/group_by.score"));
    assert_eq!(
        score_core::types::known_ty(
            &g,
            &g.nodes.iter().map(|x| (x.name.as_str(), x)).collect(),
            g.nodes.iter().find(|x| x.name == "groups").expect("groups"),
            0
        ),
        score_core::value::Ty::List(Box::new(score_core::value::Ty::Record))
    );

    // A key has to be something a list could be ordered by, and that is settled
    // while the program is read: the run's own check stays as a backstop for a
    // key only a value could reveal.
    let g = parser::parse(
        "def flag(x: Int) -> (out: Bool) {\n  out = lit(value: true)\n}\nxs = range(n: 2)\ngs = group_by(f: flag, xs: xs)\n",
    )
    .expect("parse");
    let e = validate::validate(&g).expect_err("a Bool is not a key");
    assert!(
        e.contains("`gs` (group_by) needs a body that leaves Int | Text, and `flag` leaves Bool"),
        "{e}"
    );
}

#[test]
fn sort_by_orders_a_list_with_a_key_the_body_computes() {
    let g = build(include_str!("../../../examples/sort_by.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("order".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Int(3),
            Value::Int(2),
            Value::Int(1),
            Value::Int(0)
        ]))
    );

    // Equal keys keep the order the list came in: the sort is stable.
    let stable = build(
        "def same(x: Int) -> (out: Int) {\n  out = lit(value: 0)\n}\nxs = range(n: 4)\nys = sort_by(f: same, xs: xs)\n",
    );
    let run = exec::run(&stable, false).expect("run");
    assert_eq!(
        run.values.get(&("ys".to_string(), "out".to_string())),
        Some(&Value::List((0..4).map(Value::Int).collect::<Vec<_>>()))
    );

    // A key has to be orderable, and that is read-time too.
    let g = parser::parse(
        "def flag(x: Int) -> (out: Bool) {\n  out = lit(value: true)\n}\nxs = range(n: 2)\nys = sort_by(f: flag, xs: xs)\n",
    )
    .expect("parse");
    let e = validate::validate(&g).expect_err("a Bool is not a key");
    assert!(
        e.contains("`ys` (sort_by) needs a body that leaves Int | Text, and `flag` leaves Bool"),
        "{e}"
    );
}

#[test]
fn a_slot_that_goes_past_its_limit_names_itself() {
    // A producer that outruns its consumer stops the run instead of dropping
    // values, and the refusal names the slot: the queue is bounded at 1024, so
    // one more arrival is the one that is told about.
    let program = |feeder: usize| {
        let mut src = String::new();
        for i in 0..feeder {
            src.push_str(&format!("a{i} = lit(value: {i})\n"));
        }
        src.push_str("b = lit(value: 9)\nz = zip()\n");
        for i in 0..feeder {
            src.push_str(&format!("a{i} -> z<a|>\n"));
        }
        src.push_str("b -> z<b|>\nprint(value: z)\n");
        src
    };

    // 1025 arrivals, one of them consumed: the queue stops exactly at its limit.
    let at_the_limit = build(&program(1025));
    let run = exec::run(&at_the_limit, false).expect("a queue of 1024 is allowed");
    assert_eq!(
        run.values.get(&("z".to_string(), "out".to_string())),
        Some(&Value::Record(
            [
                ("a".to_string(), Value::Int(0)),
                ("b".to_string(), Value::Int(9))
            ]
            .into_iter()
            .collect()
        ))
    );

    let past = build(&program(1026));
    // `Run` has no `Debug`, so `expect_err` is not available; the match says the
    // same thing in the form clippy accepts. The ceiling is the caller's
    // (ADR-0012 §5): the engine has none, so this run asks for one.
    let e = match exec::run_limited(
        &past,
        false,
        exec::Limits {
            backlog: Some(exec::BACKLOG_LIMIT),
            ..exec::Limits::none()
        },
    ) {
        Ok(_) => panic!("must refuse"),
        Err(e) => e,
    };
    assert_eq!(
        e,
        "`z.a` already holds 1024 values its node has not used (limit 1024): the producer runs ahead of its consumer"
    );
}

#[test]
fn a_collect_lifts_the_limit_to_its_own_n() {
    // A batch that asks for 1100 values cannot be served by a queue of 1024, so
    // `n` raises the ceiling for the slot it counts on.
    let mut src = String::new();
    for i in 0..1100 {
        src.push_str(&format!("a{i} = lit(value: {i})\n"));
    }
    src.push_str("c = collect(n: 1100)\n");
    for i in 0..1100 {
        src.push_str(&format!("a{i} -> c<x|>\n"));
    }
    src.push_str("p = print()\nc -> p<value|>\n");

    let g = build(&src);
    let run = exec::run(&g, false).expect("the ceiling lifts to n");
    let Value::List(values) = run
        .values
        .get(&("c".to_string(), "out".to_string()))
        .expect("the batch")
    else {
        panic!("a collect gives a list");
    };
    assert_eq!(values.len(), 1100);
}

#[test]
fn collect_waits_for_n_then_fires_once() {
    let g = build(include_str!("../../../examples/batch.score"));
    let run = exec::run(&g, false).expect("run");
    let batches: Vec<Value> = run
        .entries
        .iter()
        .filter(|e| e.node == "batch")
        .map(|e| e.value.clone())
        .collect();
    assert_eq!(
        batches,
        vec![
            Value::List(vec![Value::Int(1), Value::Int(2)]),
            Value::List(vec![Value::Int(3), Value::Int(4)]),
        ],
        "the fifth value is one short of a batch and stays queued"
    );
}

#[test]
fn a_journal_cut_between_two_batches_still_owes_the_second() {
    // A crash between two batches: the values that filled the first batch are on
    // record, and so is the batch — but the ones queued behind it are only in
    // the queue, which is not in the file. They have to come back, and a batch
    // already taken must not happen twice.
    let g = build(include_str!("../../../examples/batch.score"));
    let full = exec::run(&g, false).expect("run");
    let text = score_core::journal::write(g.fingerprint(), &full.entries);
    let back = score_core::journal::read(&text).expect("read");
    let batches = |entries: &[exec::Entry]| -> Vec<Value> {
        entries
            .iter()
            .filter(|e| e.node == "batch")
            .map(|e| e.value.clone())
            .collect()
    };
    let first = Value::List(vec![Value::Int(1), Value::Int(2)]);
    let second = Value::List(vec![Value::Int(3), Value::Int(4)]);
    assert_eq!(batches(&full.entries), vec![first.clone(), second.clone()]);

    // Cut after 2, 4 and 6 entries: before the first batch, after its four
    // values, and after the batch itself. What was on record plus what the
    // resume does is the whole run, in order, once each.
    for cut_after in [2, 4, 6] {
        let cut: Vec<exec::Entry> = back
            .fired()
            .into_iter()
            .filter(|e| e.seq <= cut_after)
            .collect();
        let again = exec::resume(&g, false, &cut, &BTreeMap::new(), cut.len()).expect("resume");
        let mut seen = batches(&cut);
        seen.extend(batches(&again.entries));
        assert_eq!(
            seen,
            vec![first.clone(), second.clone()],
            "cut at {cut_after}"
        );
        // The fifth value is still one short of a batch, as it was before.
        assert!(
            again.waiting.iter().any(|(node, _)| node == "batch"),
            "cut at {cut_after}: {:?}",
            again.waiting
        );
    }
}

#[test]
fn zip_pairs_one_from_each_side_in_order() {
    let g = build(include_str!("../../../examples/zip.score"));
    let run = exec::run(&g, false).expect("run");
    let pairs: Vec<Value> = run
        .entries
        .iter()
        .filter(|e| e.node == "pair")
        .map(|e| e.value.clone())
        .collect();
    assert_eq!(pairs.len(), 2, "{pairs:?}");
    let rec = |a: i64, b: i64| {
        let mut m = BTreeMap::new();
        m.insert("a".to_string(), Value::Int(a));
        m.insert("b".to_string(), Value::Int(b));
        Value::Record(m)
    };
    assert_eq!(pairs[0], rec(1, 10));
    assert_eq!(pairs[1], rec(2, 20));

    // An unbalanced side queues: it is never reused as a stale value.
    let uneven = build(
        "x1 = lit(value: 1)\nx2 = lit(value: 2)\ny = lit(value: 10)\np = zip()\nx1 -> p<a|>\nx2 -> p<a|>\ny -> p<b|>\n",
    );
    let run = exec::run(&uneven, false).expect("run");
    assert_eq!(run.entries.iter().filter(|e| e.node == "p").count(), 1);
}

#[test]
fn del_removes_one_key() {
    let g = build(include_str!("../../../examples/record.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("left".to_string(), "out".to_string())),
        Some(&Value::Bool(false))
    );

    let missing = build("r = record(a: 1)\ns = del(r: r, key: \"b\")\n");
    let e = exec::run(&missing, false).expect_err("must fail");
    assert!(e.contains("no field"), "{e}");
}

#[test]
fn a_const_survives_the_export() {
    let g = build("const N = 3\na = lit(value: N)\nprint(value: a)\n");
    let text = score_lang::render::source(&g);
    assert!(text.contains("const N = 3"), "{text}");
    let again = parser::parse(&text).expect("re-parse");
    assert_eq!(g.fingerprint(), again.fingerprint(), "{text}");
}

#[test]
fn the_waiting_line_says_what_each_node_is_short_of() {
    // A run that ends says what it left holding, and the line has to name the
    // reason a reader can act on. Four shapes exist and each is reachable; the
    // count was not, until a `collect` whose `n` is a node's value stopped
    // printing `has 1 of ?`, and a port supplied by an argument whose node never
    // fired stopped printing "holding an arrival" with no word about the port.
    let cases: [(&str, &str, &str); 4] = [
        (
            "a batch short of its count",
            include_str!("../../../examples/batch.score"),
            "`collect` has 1 of 2",
        ),
        (
            "a count taken from a name",
            "k = lit(value: 3)\na1 = lit(value: 1)\nc = collect(n: k)\na1 -> c<x|>\n\
             print(value: c)\n",
            "`collect` has 1 of 3",
        ),
        (
            "a count whose own node never fired",
            "k3 = lit(value: 3)\nno = lit(value: false)\nk = id()\nk3 -[no]-> k<v|>\n\
             a1 = lit(value: 1)\nc = collect(n: k)\na1 -> c<x|>\nprint(value: c)\n",
            "`collect` has 1, and the count it wants has not arrived",
        ),
        (
            "a port whose value never arrives",
            "p = lit(value: 1)\nq = lit(value: 2)\nno = lit(value: false)\nr = add()\n\
             p -> r<a|>\nq -[no]-> r<b|>\nprint(value: r)\n",
            "waiting on `b`",
        ),
    ];
    for (what, src, want) in cases {
        let g = build(src);
        let run = exec::run(&g, false).unwrap_or_else(|e| panic!("{what}: {e}"));
        let reasons: Vec<&str> = run.waiting.iter().map(|(_, r)| r.as_str()).collect();
        assert!(
            reasons.contains(&want),
            "{what}: wanted {want:?}, got {reasons:?}"
        );
        assert!(
            !reasons.iter().any(|r| r.contains('?')),
            "{what}: a reason is not a question: {reasons:?}"
        );
        // Every name the line prints is accounted for: it fired, or it is one of
        // the nodes that did not. A name that is neither would be a node the run
        // forgot.
        for (name, _) in &run.waiting {
            let fired = run.order.iter().any(|n| n == name);
            let counted = run.skipped.contains(name);
            assert!(
                fired || counted,
                "{what}: `{name}` is neither fired nor skipped"
            );
        }
    }

    // The other half of that account: a node can be reported and not counted,
    // because it did fire — a `collect` holding the start of its next batch. The
    // line and the count are not the same list, and this is the case that shows
    // why.
    let batch = build(include_str!("../../../examples/batch.score"));
    let run = exec::run(&batch, false).expect("run");
    assert_eq!(run.waiting.len(), 1, "one node is holding something");
    assert!(
        run.order.iter().any(|n| n == "batch"),
        "and it is a node that fired"
    );
    assert!(run.skipped.is_empty(), "so the count is zero");
}

#[test]
fn every_example_runs() {
    // Each example is a claim that the surface can say something. Building them
    // checks the text; running them checks the run. The five with an entry are
    // given a value here, because a program with an entry is refused without
    // one on purpose.
    let entries: BTreeMap<&str, (&str, &str)> = BTreeMap::from([
        ("entry.score", ("budget", "2")),
        (
            "purchase.score",
            (
                "purchase",
                "{\"sku\":\"a\",\"qty\":3,\"buyer\":{\"name\":\"ada\",\"vip\":true}}",
            ),
        ),
        ("lines.score", ("lines", "[{\"sku\":\"a\",\"qty\":2}]")),
        (
            "policy.score",
            (
                "order",
                "{\"id\":\"o1\",\"tier\":{\"variant\":\"Gold\",\"fields\":{}},\"lines\":[{\"sku\":\"a\",\"qty\":2,\"unit\":500}]}",
            ),
        ),
        ("ledger.score", ("raw", "\"a:2:100\nb:3:50\n\nc:1:25\"")),
    ]);

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).expect("examples dir") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("score") {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).expect("a name");
        let src = std::fs::read_to_string(&path).expect("read");
        let g = build_bound(&src);
        let mut seed = BTreeMap::new();
        if let Some((node, value)) = entries.get(name) {
            let v = score_core::journal::value_text(value)
                .unwrap_or_else(|e| panic!("{name}: the entry value: {e}"));
            seed.insert((node.to_string(), "out".to_string()), v);
        }
        let run = exec::run_from_methods(&g, false, &seed, 0, &bound_table())
            .unwrap_or_else(|e| panic!("{name} does not run: {e}"));
        assert!(
            !run.entries.is_empty(),
            "{name} parsed, validated and ran without firing anything"
        );
        // Whatever the run reports as holding has to be a node the run accounted
        // for: it fired, or it is one of the nodes that did not. A name in
        // `waiting` that is in neither list is a node the report forgot.
        for (held, why) in &run.waiting {
            let fired = run.order.iter().any(|n| n == held);
            let counted = run.skipped.contains(held);
            assert!(
                fired || counted,
                "{name}: `{held}` ({why}) is neither fired nor skipped"
            );
            assert!(!why.contains('?'), "{name}: `{held}` ({why})");
        }
        seen += 1;
    }
    assert!(seen >= 18, "only {seen} examples in {}", dir.display());
}

#[test]
fn every_operator_appears_in_an_example() {
    // The examples are how the language is shown, and an operator no example
    // calls is one a reader never sees used. `input` and `param` are node kinds,
    // not steps, so they are not called anywhere by design.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut text = String::new();
    let mut seen = 0usize;
    for entry in std::fs::read_dir(&dir).expect("the examples directory") {
        let path = entry.expect("an entry").path();
        if path.extension().is_some_and(|e| e == "score") {
            text.push_str(&std::fs::read_to_string(&path).expect("a readable example"));
            text.push('\n');
            seen += 1;
        }
    }
    assert!(seen > 40, "read {seen} examples from {}", dir.display());
    let mut unshown: Vec<&str> = score_core::ops::names()
        .into_iter()
        .filter(|op| *op != "input" && *op != "param")
        .filter(|op| !text.contains(&format!("{op}(")) && !text.contains(&format!("{op}<")))
        .collect();
    unshown.retain(|op| !text.contains(&format!("{op}(")) && !text.contains(&format!("{op}<")));
    assert!(
        unshown.is_empty(),
        "no example calls: {}",
        unshown.join(", ")
    );
}

#[test]
fn a_name_reads_the_last_value_and_an_edge_queues_every_one() {
    // Two producers, one consumer, and the same shape written twice. `p` fires
    // twice — `1`, then `2` — and `r` cannot fire until `n` arrives, which is
    // after the second one.
    //
    // Read by name, `r` fires once, with `2`: a name is the value its node last
    // produced, so the first one is never delivered to it. Over edges, the same
    // program fires twice — `3`, then `4` — because an arrival is queued for the
    // port rather than read off the producer. Both are the model; the difference
    // is that an edge is an arrival and a name is a look at what is there.
    let name = build(
        "a1 = lit(value: 1)\na2 = lit(value: 2)\nc = collect(n: 1)\na1 -> c<x|>\na2 -> c<x|>\n\
         p = at(xs: c, index: 0)\nq = collect(n: 2)\np -> q<x|>\nn = len(x: q)\n\
         r = add(a: p, b: n)\nprint(value: r)\n",
    );
    let run = exec::run(&name, false).expect("run");
    assert_eq!(
        run.order.iter().filter(|n| *n == "p").count(),
        2,
        "the producer fires twice either way"
    );
    assert_eq!(
        run.order.iter().filter(|n| *n == "r").count(),
        1,
        "read by name, the consumer fires once"
    );
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::Int(4)),
        "and it reads the value the producer last produced, 2 + 2"
    );

    let edge = build(
        "a1 = lit(value: 1)\na2 = lit(value: 2)\nc = collect(n: 1)\na1 -> c<x|>\na2 -> c<x|>\n\
         p = at(xs: c, index: 0)\nq = collect(n: 2)\nn = len(x: q)\nr = add()\n\
         p -> q<x|>\np -> r<a|>\nn -> r<b|>\nprint(value: r)\n",
    );
    let run = exec::run(&edge, false).expect("run");
    assert_eq!(
        run.order.iter().filter(|n| *n == "r").count(),
        2,
        "an edge queues the arrival it never read"
    );
    let r_values: Vec<&Value> = run
        .entries
        .iter()
        .filter(|e| e.node == "r")
        .map(|e| &e.value)
        .collect();
    assert_eq!(
        r_values,
        vec![&Value::Int(3), &Value::Int(4)],
        "the queued arrival is paired with `n` first, then the newer one"
    );
}

#[test]
fn every_prefix_of_a_journal_resumes_to_the_same_end() {
    // The claim a journal rests on: an interrupted run resumed from its journal
    // is the same run, not a different one wearing the file. Cut one point short
    // and it is easy to look right; cut at every firing, and anything kept
    // outside the recorded firings shows up — a `collect` whose batch was taken
    // but whose arrivals behind it were not is exactly such state, and `batch`
    // ends with a leftover holding.
    let cases: [(&str, &str); 5] = [
        ("batch", include_str!("../../../examples/batch.score")),
        ("ring", include_str!("../../../examples/ring.score")),
        ("grow", include_str!("../../../examples/grow.score")),
        ("sum", include_str!("../../../examples/sum.score")),
        ("order", include_str!("../../../examples/order.score")),
    ];
    for (name, src) in cases {
        let g = build(src);
        let given: BTreeMap<String, Value> = BTreeMap::new();
        let full = exec::run_with(&g, false, &given).expect("run");
        assert!(full.entries.len() > 3, "{name}: too few firings to cut");
        let bytes = journal::write_with(
            g.fingerprint(),
            &given,
            &full.entries.iter().cloned().map(journal::Record::Fired).collect::<Vec<_>>(),
        );
        assert_eq!(
            score_core::journal::read(&bytes)
                .expect("the whole journal reads")
                .fired()
                .len(),
            full.entries.len(),
            "{name}: a record per firing"
        );

        for k in 0..=full.entries.len() {
            let cut = journal::cut(&bytes, k);
            let j = journal::read(&cut).expect("a prefix of a journal is a journal");
            assert_eq!(j.fired().len(), k, "{name}: {k} entries read back");
            let seq_base = j.fired().last().map_or(0, |e| e.seq);
            let seed: BTreeMap<(String, String), Value> = BTreeMap::new();
            let r = exec::resume(&g, false, &j.fired(), &seed, seq_base)
                .unwrap_or_else(|e| panic!("{name}: resuming after {k} firings failed: {e}"));
            // the run that ends the same way
            assert_eq!(r.values, full.values, "{name}: values after {k} firings");
            assert_eq!(r.waiting, full.waiting, "{name}: waiting after {k} firings");
            assert_eq!(r.skipped, full.skipped, "{name}: skipped after {k} firings");
            // and fires exactly what the full run fired from there on
            let fired = |es: &[exec::Entry]| -> Vec<String> {
                es.iter()
                    .map(|e| format!("{} {} {} {:?}", e.node, e.op, e.port, e.value))
                    .collect()
            };
            // The same firings, in whatever order the resumed host happens to
            // make them: a resume does not pick up inside the pass its
            // predecessor stopped in, and the language does not promise an order
            // within a phase (ADR-0012 §3). What it promises is the same work.
            let (mut mine, mut theirs) = (fired(&r.entries), fired(&full.entries[k..]));
            mine.sort();
            theirs.sort();
            assert_eq!(
                mine, theirs,
                "{name}: what is left to fire after {k} firings"
            );
            // the count the command line prints is the run's own, so a resumed
            // run must not lose the firings it replayed
            assert_eq!(
                k + r.order.len(),
                full.order.len(),
                "{name}: firings counted after {k}"
            );
        }
    }
}

#[test]
fn every_shape_is_written_out_the_way_it_reads_back() {
    // `source` promises a file this tool wrote reads back into the same graph.
    // The examples cover the shapes a reader meets, so these are the ones where
    // writing is easy to get wrong rather than reading: text that holds the
    // quote and the backslash that delimit it, a value's own spelling for an
    // empty list, an empty record, a negative number and the largest one, and
    // an attribute whose value is quoted text — an attribute was written out
    // raw, so `@doc("says "hi"")` came back as a parse error.
    let cases: [(&str, &str); 5] = [
        (
            "an attribute whose value is quoted text",
            "@doc(\"says \\\"hi\\\" to whoever, and back\\\\slash\")\n\
             n = lit(value: 1)\nprint(value: n)\n",
        ),
        (
            "text that holds its own delimiters",
            "t = lit(value: \"a \\\"quoted\\\" word\")\nu = lit(value: \"back\\\\slash\")\n\
             v = lit(value: \"line\\nbreak\\ttab\")\nprint(value: t)\nprint(value: u)\nprint(value: v)\n",
        ),
        (
            "the shapes a value can have",
            "e = lit(value: [])\nr = lit(value: {})\nz = lit(value: -7)\n\
             big = lit(value: 9223372036854775807)\nprint(value: e)\nprint(value: r)\n\
             print(value: z)\nprint(value: big)\n",
        ),
        (
            "nested literals and a count taken from a name",
            "k = lit(value: 2)\na1 = lit(value: 1)\nc = collect(n: k)\na1 -> c<x|>\n\
             x = lit(value: [{a: [1, 2]}, {a: []}])\nprint(value: c)\nprint(value: x)\n",
        ),
        (
            "a chain, an unnamed step and a gate",
            "n = lit(value: 8)\nn -> half -> print\ng = add(a: n, b: n)\n\
             print(value: g)\ndef half(x: Int) -> (out: Int) {\n  two = lit(value: 2)\n\
             \x20 out = div(a: x, b: two)\n}\n",
        ),
    ];
    for (what, src) in cases {
        let g = build(src);
        let text = score_lang::render::source(&g);
        let again = parser::parse(&text).unwrap_or_else(|e| panic!("{what}: {e}\n{text}"));
        assert_eq!(
            g.fingerprint(),
            again.fingerprint(),
            "{what}: the source changed the graph\n{text}"
        );
        // The listing writes the same values, and an attribute is part of what
        // the listing shows, so it goes through the same spelling.
        let listed = score_lang::render::graph_text(&g);
        assert!(
            !listed.contains("\"hi\""),
            "{what}: the listing left a quote unescaped\n{listed}"
        );
    }
}

#[test]
fn every_example_round_trips_through_source() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).expect("examples dir") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("score") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read");
        let g = build_bound(&src);
        let text = score_lang::render::source(&g);
        let again =
            parser::parse(&text).unwrap_or_else(|e| panic!("{}: {e}\n{text}", path.display()));
        assert_eq!(
            g.fingerprint(),
            again.fingerprint(),
            "{}: the source changed the graph\n{text}",
            path.display()
        );
        seen += 1;
    }
    assert!(seen >= 18, "only {seen} examples in {}", dir.display());
}

#[test]
fn a_step_inside_a_body_is_still_the_hosts_to_answer() {
    // A body is a graph of its own, and so is a container template. Whoever calls
    // the program has to answer those steps too, so they belong in the list a
    // caller composes its layers against — the list is not just the top level.
    let g = build(
        "def fetch(x: Text) -> (out: Text) {\n  out = recall(query: x)\n}\n\
         hit = fetch(x: \"a\")\nprint(value: hit)\n",
    );
    let wanted = score_core::needs(&g);
    let ops: Vec<&str> = wanted.iter().map(|n| n.op.as_str()).collect();
    assert_eq!(ops, vec!["recall"], "{ops:?}");
    assert_eq!(wanted[0].ports, vec!["query".to_string()]);
    assert_eq!(wanted[0].out, "out");

    // The same one level further in: the body of a container's `f`.
    let g = build(
        "def probe(x: Int) -> (out: Text) {\n  out = recall(query: \"x\")\n}\n\
         xs = range(n: 2)\nys = map(f: probe, xs: xs)\n",
    );
    let wanted = score_core::needs(&g);
    let ops: Vec<&str> = wanted.iter().map(|n| n.op.as_str()).collect();
    assert_eq!(ops, vec!["recall"], "{ops:?}");
}

#[test]
fn a_caller_reads_the_needs_as_json() {
    // The list is the shape a caller composes against, so it is written the way a
    // machine reads it — and it carries no types: names and ports are the text's,
    // shapes are the caller's to declare (`Interface`).
    let g = build("hits = recall(query: \"q\", k: 2)\nhits -> len -> print\n");
    assert_eq!(
        score_core::interface::needs_json(&score_core::needs(&g)),
        r#"[{"op":"recall","ports":["k","query"],"out":"out"}]"#
    );

    // A program that asks for nothing says so, with an empty list rather than a
    // missing line.
    let g = build(include_str!("../../../examples/sum.score"));
    assert_eq!(
        score_core::interface::needs_json(&score_core::needs(&g)),
        "[]"
    );
}

#[test]
fn a_step_the_table_lacks_is_the_tables_answer_at_the_firing() {
    // `recall` is not the language's: it is whatever the run's table puts under
    // that name. The parser reads it, the validator lets it stand, and the table
    // answers it — or does not, in its own words, when the step fires.
    let mut g = build_bound(include_str!("../../../examples/bound.score"));

    // What the program asks for stays readable, because a caller composes its
    // layers against exactly this list.
    let wanted = score_core::needs(&g);
    assert_eq!(wanted.len(), 1, "{wanted:?}");
    assert_eq!(wanted[0].op, "recall");
    assert_eq!(wanted[0].ports, vec!["query".to_string()]);
    assert_eq!(wanted[0].out, "out");

    // The language's own table has no `recall`, and says so where a reader looks:
    // the node, the line, and the table's own sentence.
    let e = exec::run(&g, false).expect_err("std has no recall");
    assert!(e.contains("`hits` (line "), "{e}");
    assert!(e.contains("no method `recall` in this table"), "{e}");

    // A step nothing answers, on a path that never runs: the run finishes. The
    // language assumes every name exists, so a dead path costs nothing — the
    // same trade the caller makes when it checks the graph before loading it.
    let cold = build_bound(
        r#"a = lit(value: 1)
b = collect(n: 2)
a -> b<x|>
hits = recall(query: b)
hits -> len -> print
"#,
    );
    let run = exec::run(&cold, false).expect("a dead path is not a missing method");
    assert!(
        !run.order.iter().any(|n| n == "hits"),
        "the step never fired: {:?}",
        run.order
    );

    // With the layer in place the ports arrive as the program wired them, and
    // the value goes on to the next step like any other step's.
    // A layer is shared by every step of a phase, so its state is behind a
    // lock, not behind `Rc` (ADR-0012: steps may run on several threads).
    struct Echo(std::sync::Arc<std::sync::Mutex<Vec<String>>>);
    impl score_core::MethodTable for Echo {
        fn signatures(&self) -> Vec<score_core::Interface> {
            vec![score_core::Interface::new(
                "recall",
                vec![score_core::Param::new("query", Ty::Text)],
                Ty::List(Box::new(Ty::Int)),
            )]
        }
        fn invoke(&self, op: &str, ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
            self.0.lock().unwrap().push(format!("{op}:{ports:?}"));
            Ok(Answer::Value(Value::List(vec![
                Value::Int(1),
                Value::Int(2),
                Value::Int(3),
            ])))
        }
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let table = score_core::Methods::std().layer(Echo(seen.clone()));
    let run =
        exec::run_with_methods(&mut g, false, &BTreeMap::new(), &table).expect("with a layer");
    assert_eq!(
        run.values.get(&("n".to_string(), "out".to_string())),
        Some(&Value::Int(3)),
        "the layer's answer went on to the next step"
    );
    // One fire is one call: the answer is a value in the run, so the steps after
    // it read a value rather than calling again.
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "one fire, one call: {seen:?}");
    assert!(seen[0].starts_with("recall:"), "{}", seen[0]);
    assert!(seen[0].contains("上周的预算"), "{}", seen[0]);
}

#[test]
fn layers_shadow_each_other_and_the_fallback_takes_the_rest() {
    // A layer is a name list (or globs) plus a way to run one. The stack is asked
    // in order, so an earlier layer shadows a later one — including `std`, which
    // is why a caller may redefine `len` and a run that brings nothing else still
    // behaves like the language.
    struct Tag(&'static str, Vec<String>);
    impl score_core::MethodTable for Tag {
        fn signatures(&self) -> Vec<score_core::Interface> {
            self.1
                .iter()
                .map(|n| score_core::Interface::new(n, Vec::new(), Ty::Dyn))
                .collect()
        }
        fn invoke(&self, op: &str, _ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
            Ok(Answer::Value(Value::Text(format!("{}:{op}", self.0))))
        }
    }
    let table = score_core::Methods::new()
        .layer(Tag("net", vec!["http.*".to_string()]))
        .layer(score_core::Std)
        .fallback(Tag("rest", vec!["*".to_string()]));

    // First match wins, `*` last — and each hit says which layer and what shape.
    let (layer, sig) = table.resolve("http.get").expect("http.*");
    assert_eq!((layer, sig.name.as_str()), (0, "http.*"));
    assert_eq!(table.resolve("len").expect("std").0, 1);
    let (layer, sig) = table.resolve("recall").expect("the fallback");
    assert_eq!((layer, sig.name.as_str()), (2, "*"));
    // The declared shape travels with the hit: `len`'s parameters are std's.
    let len = table.interface("len").expect("std declares len");
    assert_eq!(len.params.len(), 1, "{len:?}");
    // std still runs through the stack: an arity error is std's own, from below
    // the network layer that did not claim the name.
    let e = table
        .invoke("len", &BTreeMap::new())
        .expect_err("len needs an argument");
    assert!(!e.contains("no method"), "{e}");
    assert_eq!(
        value_of(table.invoke("http.get", &BTreeMap::new()).unwrap()),
        Value::Text("net:http.get".to_string())
    );
    // What no layer names falls to the fallback, which answers everything.
    assert_eq!(
        value_of(table.invoke("recall", &BTreeMap::new()).unwrap()),
        Value::Text("rest:recall".to_string())
    );

    // A denied name is not offered by the layers it was denied on: it keeps
    // falling. `store.*` here is the sandbox's, and the fallback is what decides
    // what happens to it.
    let table = score_core::Methods::std().deny("len");
    let e = table.invoke("len", &BTreeMap::new()).expect_err("denied");
    assert!(e.contains("denied"), "{e}");

    // And the whole thing on a graph: a program naming something the table has
    // never heard of still runs, because the fallback answers it.
    let mut g = build(
        r#"x = anything(q: 1)
x -> print
"#,
    );
    let table = score_core::Methods::new().fallback(Tag("rest", vec!["*".to_string()]));
    let run = exec::run_with_methods(&mut g, false, &BTreeMap::new(), &table).expect("a fallback");
    assert_eq!(
        run.values.get(&("x".to_string(), "out".to_string())),
        Some(&Value::Text("rest:anything".to_string())),
        "the fallback answered the step"
    );
}

#[test]
fn the_rand_collection_is_a_layer_the_language_does_not_carry() {
    // `rand.int` and `rand.pick` are a collection, not operators: they sit in a
    // table of their own, so a host opts in by stacking it and a program naming
    // them runs only where that layer is. The stack the CLI builds has this
    // shape, and this is the test that says so without going through the CLI.
    let table = score_core::Methods::std().layer(score_core::Rand::seeded(7));

    // Who declares the names is the point: `std` does not, the layer does.
    assert!(
        score_core::Methods::std().interface("rand.int").is_none(),
        "the language should not carry rand itself"
    );
    let declared = table
        .interface("rand.int")
        .expect("the layer declares rand.int");
    assert_eq!(declared.params.len(), 2, "{declared:?}");
    assert_eq!(
        table.resolve("rand.pick").expect("rand.pick").0,
        1,
        "the layer, above std"
    );

    // Two steps, two draws: each answer is inside the half-open range, which is
    // the whole promise `rand.int` makes. The seed fixes the sequence, not the
    // assertion: a range this wide would have to be broken to fail by chance.
    let mut g = build(
        r#"a = rand.int(lo: 10, hi: 20)
b = rand.int(lo: 10, hi: 20)
"#,
    );
    validate::validate_with(&mut g, &table).expect("the declared interface types the nodes");
    let run = exec::run_with_methods(&mut g, false, &BTreeMap::new(), &table).expect("run");
    for node in ["a", "b"] {
        let v = run
            .values
            .get(&(node.to_string(), "out".to_string()))
            .unwrap_or_else(|| panic!("`{node}` never fired: {:?}", run.order));
        match v {
            Value::Int(n) => assert!((10..20).contains(n), "`{node}` rolled {n}"),
            other => panic!("`{node}` is not an Int: {other:?}"),
        }
    }

    // A pick is one of the list's own elements, not a new value of the same
    // shape.
    let mut pick = build(
        r#"xs = lit(value: [10, 20, 30])
picked = rand.pick(of: xs)
"#,
    );
    let run = exec::run_with_methods(&mut pick, false, &BTreeMap::new(), &table).expect("run");
    let picked = run
        .values
        .get(&("picked".to_string(), "out".to_string()))
        .expect("the pick fired");
    assert!(
        matches!(picked, Value::Int(10 | 20 | 30)),
        "not an element of the list: {picked:?}"
    );

    // Nothing to pick from is the method's own failure, said in its own name.
    let mut empty = build("xs = lit(value: [])\nempty = rand.pick(of: xs)\n");
    let e = exec::run_with_methods(&mut empty, false, &BTreeMap::new(), &table)
        .expect_err("an empty list has no element to pick");
    assert!(e.contains("`rand.pick`"), "{e}");

    // And an empty range is refused rather than answered with `lo`, which is
    // what the exclusive `hi` would have to mean.
    let e = table
        .invoke(
            "rand.int",
            &BTreeMap::from([("lo", Value::Int(5)), ("hi", Value::Int(5))]),
        )
        .expect_err("an empty range has no answer");
    assert!(e.contains("`rand.int`"), "{e}");
}

#[test]
fn a_declared_interface_types_the_node_that_calls_it() {
    // The node is the method's interface: a layer that declares `query: Text`
    // makes that parameter a port with a type, so a program that wires an `Int`
    // into it is refused before it runs — by the table the run would have used,
    // not by a list the language keeps.
    struct Typed;
    impl score_core::MethodTable for Typed {
        fn signatures(&self) -> Vec<score_core::Interface> {
            vec![score_core::Interface::new(
                "recall",
                vec![score_core::Param::new("query", Ty::Text)],
                Ty::List(Box::new(Ty::Text)),
            )]
        }
        fn invoke(&self, _op: &str, _ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
            Ok(Answer::Value(Value::List(Vec::new())))
        }
    }
    let table = score_core::Methods::std().layer(Typed);

    let mut good = parser::parse("hits = recall(query: \"x\")\nn = len(x: hits)\n").expect("parse");
    validate::validate_with(&mut good, &table).expect("a text query is what the method takes");

    let mut bad = parser::parse("hits = recall(query: 1)\n").expect("parse");
    let e = validate::validate_with(&mut bad, &table).expect_err("an Int query");
    assert!(e.contains("query"), "{e}");
    // And the same program against a table with no declaration is not an error:
    // nobody said what the shape is, so nothing is claimed.
    let quiet = score_core::Methods::std();
    validate::validate_with(&mut bad, &quiet).expect("no declared shape, no check");
}

#[test]
fn a_caller_can_describe_what_it_brings_and_read_json_back() {
    // The tool list a caller builds from `needs`, and the rendering a model or a
    // schema consumer takes. Both are library code: the interpreter never reads
    // either.
    let g = build_bound(include_str!("../../../examples/bound.score"));
    let interfaces: Vec<score_core::Interface> = score_core::needs(&g)
        .iter()
        .map(|n| {
            score_core::Interface::new(
                &n.op,
                n.ports
                    .iter()
                    .map(|p| score_core::Param::new(p, Ty::Text))
                    .collect(),
                Ty::List(Box::new(Ty::Text)),
            )
            .describe("recall, as this deployment implements it")
        })
        .collect();
    let schema = score_core::Interface::to_tool_calls(&interfaces);
    assert!(schema.contains("\"name\":\"recall\""), "{schema}");
    assert!(schema.contains("\"query\""), "{schema}");
    assert!(schema.contains("\"required\":[\"query\"]"), "{schema}");
    assert!(schema.contains("\"type\":\"array\""), "{schema}");

    // The value face the other way: a host that is not Rust hands text, score
    // hands back its own value, and the two round-trip.
    let v = score_core::value::from_json(r#"{"hits": [1, 2, "three", null, {"k": true}]}"#)
        .expect("read");
    let Value::Record(fields) = &v else {
        panic!("a record: {v:?}");
    };
    assert_eq!(fields["hits"].to_json(), r#"[1,2,"three",null,{"k":true}]"#);
    // A float is refused by name: the language has integers, and rounding would
    // be the reader inventing an answer.
    let e = score_core::value::from_json("1.5").expect_err("a float");
    assert!(e.contains("integers only"), "{e}");
}

#[test]
fn a_text_blob_is_split_into_rows_and_summed() {
    // The shape a program that reads text has: one `Text` at the entry, split
    // into lines, blank lines dropped, each row split again, and the parts
    // turned into numbers. Nothing here needs a new operator — it is `split`,
    // `trim`, `to_int` and a container body.
    let g = build(include_str!("../../../examples/ledger.score"));
    let mut entry = BTreeMap::new();
    entry.insert(
        ("raw".to_string(), "out".to_string()),
        Value::Text("a:2:100\nb:3:50\n\nc:1:25".to_string()),
    );
    let run = exec::run_from(&g, false, &entry, 0).expect("run");
    assert_eq!(
        run.values.get(&("text".to_string(), "out".to_string())),
        Some(&Value::Text("{\"lines\":3,\"total\":375}".to_string()))
    );

    // A row that is not a number names the element it came from — an index into
    // the list the body was handed, which is not the file's line number once a
    // blank line has been dropped.
    let mut entry = BTreeMap::new();
    entry.insert(
        ("raw".to_string(), "out".to_string()),
        Value::Text("a:2:100\nb:x:50".to_string()),
    );
    let e = exec::run_from(&g, false, &entry, 0).expect_err("must fail");
    assert_eq!(
        e,
        "`totals` (line 23): `map` on `xs[1]`: `totals/n` (line 16): `to_int` cannot read `x` as an integer"
    );
}

#[test]
fn division_truncates_toward_zero_and_the_remainder_keeps_the_dividend_sign() {
    // Written down because the other rule is the one a hand expects: `-7 % 3` is
    // -1 here, not 2, and a policy that counted on 2 would be quietly off.
    let g = build(
        "a = lit(value: -7)\nb = lit(value: 3)\nc = lit(value: 7)\nd = lit(value: -3)\nq = div(a: a, b: b)\nr = mod(a: a, b: b)\ns = div(a: c, b: d)\nt = mod(a: c, b: d)\nprint(value: q)\n",
    );
    let run = exec::run(&g, false).expect("run");
    for (node, want) in [("q", -2), ("r", -1), ("s", -2), ("t", 1)] {
        assert_eq!(
            run.values.get(&(node.to_string(), "out".to_string())),
            Some(&Value::Int(want)),
            "{node}"
        );
    }
}

#[test]
fn the_smallest_integer_has_a_spelling() {
    // `-9223372036854775808` is the one integer whose magnitude does not fit in
    // a positive literal, so the sign has to be read with the digits; negating
    // a positive value cannot reach it.
    let g = build("x = lit(value: -9223372036854775808)\nprint(value: x)\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("x".to_string(), "out".to_string())),
        Some(&Value::Int(i64::MIN))
    );

    // With that end of the range writable, the three operations that have no
    // answer there have to refuse it: a wrap or a panic would be a wrong number
    // handed on as a right one.
    for (src, want) in [
        (
            "x = lit(value: -9223372036854775808)\ny = abs(x: x)\n",
            "`y` (line 2): `abs` overflows: -9223372036854775808",
        ),
        (
            "x = lit(value: -9223372036854775808)\nm = lit(value: -1)\ny = div(a: x, b: m)\n",
            "`y` (line 3): `div` overflows: -9223372036854775808 / -1",
        ),
        (
            "x = lit(value: -9223372036854775808)\nm = lit(value: -1)\ny = mod(a: x, b: m)\n",
            "`y` (line 3): `mod` overflows: -9223372036854775808 % -1",
        ),
    ] {
        let e = exec::run(&build(src), false).expect_err("must refuse");
        assert_eq!(e, want);
    }
}

#[test]
fn a_journal_from_another_version_is_not_replayed() {
    // A format this tool does not read is refused rather than read field by
    // field as if nothing had moved. The version is one byte after the magic, so
    // a future format is exactly that: a byte this tool does not know.
    let g = build(include_str!("../../../examples/sum.score"));
    let run = exec::run(&g, false).expect("run");
    let bytes = score_core::journal::write(g.fingerprint(), &run.entries);
    let refused = |b: &[u8]| score_core::journal::read(b).err().expect("must refuse");

    assert_eq!(&bytes[..4], b"SCRJ", "the magic says what the file is");
    assert_eq!(bytes[4], score_core::journal::VERSION);

    let mut future = bytes.clone();
    future[4] = score_core::journal::VERSION + 1;
    assert_eq!(
        refused(&future),
        format!(
            "this journal is version {}, and this tool reads version {}",
            score_core::journal::VERSION + 1,
            score_core::journal::VERSION
        )
    );

    // Bytes that are not a journal say so once, not field by field.
    let mut wrong = bytes.clone();
    wrong[0] = b'X';
    assert_eq!(
        refused(&wrong),
        "this is not a score journal: the bytes do not begin with `SCRJ`"
    );

    // Nothing at all is not a run either, but nothing was asked of it: it reads
    // as an empty journal rather than as a broken file.
    let empty = score_core::journal::read(&[]).expect("an empty file is not a broken one");
    assert!(empty.fired().is_empty());
    assert_eq!(empty.graph, None);
}

#[test]
fn the_operator_list_in_the_readme_is_the_table() {
    // A list written out in prose drifts from the table in silence, and the prose
    // is the half a reader trusts. The count is in words, so it is checked too.
    let readme = include_str!("../../../README.md");
    let line = readme
        .lines()
        .find(|l| l.starts_with("Implemented today"))
        .expect("the surface line");
    let start = line.find("(`lit`").expect("the operator list") + 1;
    let body = &line[start..];
    let mut depth = 1usize;
    let mut end = body.len();
    for (i, c) in body.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = i;
                    break;
                }
            }
            _ => {}
        }
    }
    let mut said: Vec<&str> = body[..end]
        .split(", ")
        .map(|n| n.trim().trim_matches('`'))
        .collect();

    // `input` and `param` are node kinds the table declares but no step
    // computes, and `match` is spoken about separately on the same line.
    let mut table: Vec<&str> = score_core::ops::names()
        .into_iter()
        .filter(|n| *n != "input" && *n != "param")
        .collect();
    said.sort_unstable();
    table.sort_unstable();
    assert_eq!(said, table, "the README lists what the table holds");

    // The other half of the pair lists the same ones, in the same words.
    let zh = include_str!("../../../README.zh-CN.md");
    let zh_line = zh
        .lines()
        .find(|l| l.starts_with("今天已实现"))
        .expect("the surface line");
    let zh_start = zh_line.find("`lit`").expect("the operator list");
    let zh_end = zh_line[zh_start..].find('）').expect("a closing mark") + zh_start;
    let mut zh_said: Vec<&str> = zh_line[zh_start..zh_end]
        .split(", ")
        .map(|n| n.trim().trim_matches('`'))
        .collect();
    zh_said.sort_unstable();
    assert_eq!(zh_said, said, "both halves list the same operators");

    // And the number said in words is the number listed.
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let n = said.len();
    let word = match n {
        0..=19 => ONES[n].to_string(),
        _ if n.is_multiple_of(10) => TENS[n / 10].to_string(),
        _ => format!("{}-{}", TENS[n / 10], ONES[n % 10]),
    };
    assert!(
        line.contains(&word),
        "{n} operators, so the line says `{word}`"
    );
}

#[test]
fn a_line_that_begins_with_the_long_arrow_forks_from_the_head() {
    // `v -> enrich` continues from v; `--> aa` on the next line goes back to the
    // head of the group, so aa is v's other branch and not enrich's downstream.
    let forked =
        build("v = lit(value: 1)\nenrich = id()\naa = id()\nv -> enrich<v|>\n--> aa<v|>\n");
    let kept = build("v = lit(value: 1)\nenrich = id()\naa = id()\nv -> enrich<v|>\n-> aa<v|>\n");
    let branch_of = |g: &Graph| {
        g.edges
            .iter()
            .find(|e| e.to == ("aa".to_string(), "v".to_string()))
            .map(|e| e.from.0.clone())
            .expect("an edge into aa")
    };
    assert_eq!(branch_of(&forked), "v", "`-->` went back to the head");
    assert_eq!(branch_of(&kept), "enrich", "`->` continued the path");

    // And it begins a line: a step is not a place to go back to the head from.
    assert_eq!(
        parser::parse("v = lit(value: 1)\nenrich = id()\naa = id()\nv -> enrich<v|> --> aa<v|>\n")
            .expect_err("must refuse"),
        "line 4: `-->` begins a line: it goes back to the head of the group, and cannot continue a step — write the fork on its own line"
    );
}

#[test]
fn a_port_hands_one_value_to_one_arm_unless_no_arm_is_guarded() {
    // No guard on the port is not a decision: the value goes to every edge, and
    // that is how fan-out is written.
    let g = build("a = lit(value: 7)\nc = print()\nd = print()\na -> c<value|>\na -> d<value|>\n");
    let run = exec::run(&g, false).expect("run");
    for node in ["c", "d"] {
        assert_eq!(
            run.values.get(&(node.to_string(), "value".to_string())),
            Some(&Value::Int(7)),
            "{node}"
        );
    }

    // A guarded port is a decision taken together: while the back edge holds,
    // the `[*]` arm does not, so a ring prints once, at the end, not per turn.
    let g = build(
        "const N = 4\nzero = lit(value: 0)\none = lit(value: 1)\ni = add(b: one)\np = print()\nzero -> i<a|>\ni -[out < N]-> i<a|>\ni -[*]-> p<value|>\n",
    );
    let run = exec::run(&g, false).expect("run");
    let prints = run.entries.iter().filter(|e| e.node == "p").count();
    assert_eq!(prints, 1, "the `[*]` arm took the last value only");
    assert_eq!(
        run.values.get(&("p".to_string(), "value".to_string())),
        Some(&Value::Int(4))
    );
}

#[test]
fn a_second_default_arm_is_refused() {
    // It would never fire: the first `[*]` takes every value the guards did not,
    // so the edge would be a line that does nothing.
    // Parsed but not built: the program is meant to fail validation, and `build`
    // insists that it passes.
    let g = parser::parse(
        "a = lit(value: 1)\nc = print()\nd = print()\na -[*]-> c<value|>\na -[*]-> d<value|>\n",
    )
    .expect("parse");
    assert_eq!(
        validate::validate(&g).expect_err("must refuse"),
        "line 4: `a.out` has 2 `[*]` arms, and a port takes one: the first written takes every value the guards did not, and the others would never fire"
    );
}

#[test]
fn select_takes_one_of_two_values_that_were_both_computed() {
    // There is no branch to skip: both sides are values before `select` fires, so
    // the unchosen one fired too.
    let g = build(
        "t = lit(value: true)\none = lit(value: 1)\nnine = lit(value: 9)\ns = select(cond: t, then: one, else: nine)\nprint(value: s)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("s".to_string(), "out".to_string())),
        Some(&Value::Int(1))
    );
    assert!(
        run.values
            .contains_key(&("nine".to_string(), "out".to_string())),
        "the side that was not chosen still ran"
    );

    // Which is why an unchosen side that fails takes the run down with it, with
    // the condition holding all the while.
    let g = build(
        "t = lit(value: true)\none = lit(value: 1)\nz = div(a: 1, b: 0)\ns = select(cond: t, then: one, else: z)\nprint(value: s)\n",
    );
    assert_eq!(
        exec::run(&g, false).expect_err("must fail"),
        "`z` (line 3): `div` by zero: 1 / 0"
    );
}

#[test]
fn a_parse_refusal_says_what_the_reader_wrote() {
    // The parser's own types are not words in this language: a refusal that read
    // `got Some(Int(0))` was describing the tool to the person who wrote `0`.
    for (src, want) in [
        ("x = 0\n", "line 1: expected an operator, got `0`"),
        (
            "x = add(a: 1, b: 2\n",
            "line 1: expected `,` or `)`, got the end of the line",
        ),
        (
            "x = lit(value: [1, 2)\n",
            "line 1: expected `,` or `]` in a list, got `)`",
        ),
        (
            "enum S { A { n Int } }\n",
            "line 1: field `n` needs `: Type`",
        ),
        ("const = 5\n", "line 1: `const` needs a name"),
        (
            "def f(x: Int -> (out: Int) {\n  out = add(a: x, b: 1)\n}\n",
            "line 1: `def f`: expected `,` or `)`, got `->`",
        ),
    ] {
        assert_eq!(parser::parse(src).expect_err("must refuse"), want, "{src}");
    }

    // And no refusal of any kind quotes the tool's own shape at a reader.
    for src in [
        "x = 0\n",
        "x = add(a: 1, b: 2\n",
        "x = add(a: 1, b: 2))\n",
        "x = lit(value: {a: 1)\n",
        "zero = lit(value: 0)\ni = add(b: zero)\nzero -> i<a|>\ni -[out < ]-> i<a|>\n",
    ] {
        let e = parser::parse(src).expect_err("must refuse");
        for leak in ["Some(", "None", "Tok::"] {
            assert!(!e.contains(leak), "{leak} in a refusal: {e}");
        }
    }
}

#[test]
fn a_number_past_either_end_says_which_end() {
    for (src, want) in [
        (
            "x = lit(value: 9223372036854775808)\n",
            "line 1: `9223372036854775808` is too big: the largest integer is 9223372036854775807",
        ),
        (
            "x = lit(value: -9223372036854775809)\n",
            "line 1: `-9223372036854775809` is too small: the smallest integer is -9223372036854775808",
        ),
    ] {
        let e = parser::parse(src).expect_err("must refuse");
        assert_eq!(e, want);
    }

    // The one that does fit reads wherever a value is written: in a list, in a
    // record, and as a const.
    let g = build(
        "xs = lit(value: [-9223372036854775808, 1])\nr = record(a: -9223372036854775808)\nconst N = -9223372036854775808\nm = lit(value: N)\nprint(value: xs)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("m".to_string(), "out".to_string())),
        Some(&Value::Int(i64::MIN))
    );
    assert_eq!(
        run.values.get(&("xs".to_string(), "out".to_string())),
        Some(&Value::List(vec![Value::Int(i64::MIN), Value::Int(1)]))
    );
}

#[test]
fn a_value_written_by_hand_says_how_to_write_it() {
    // The reader wrote `--in name=ada`. The answer is how a text is written, not
    // the parser's own word for what went wrong.
    let e = score_core::journal::value_text("ada").expect_err("a bare word is not a value");
    assert_eq!(
        e,
        "`ada` is not a value: a text is written with quotes (`\"ada\"`), a number as `5`, a list as `[1, 2]`, a record as `{\"a\": 1}`"
    );

    // There are no floats here, and `3.5` is what a hand writes expecting one.
    let e = score_core::journal::value_text("3.5").expect_err("no float");
    assert_eq!(
        e,
        "`3.5` has no reading: this language has Int and no float"
    );

    // An escape the reader does bring is named, rather than reported as a value
    // that was not one.
    let e = score_core::journal::value_text("\"a\\qb\"").expect_err("bad escape");
    assert_eq!(
        e,
        "`\\q` is not an escape; a string here has \\n \\t \\r \\\\ \\\" and \\u"
    );

    assert_eq!(
        score_core::journal::value_text("\"ok\"").expect("a text"),
        Value::Text("ok".to_string())
    );
}

#[test]
fn a_file_may_start_with_a_byte_order_mark_and_a_name_is_ascii() {
    // A byte order mark is the file's encoding, not its text: an editor on
    // another platform writes one, and it used to come back as `bad identifier`
    // with no line at all.
    let g = build("\u{feff}x = lit(value: 1)\nprint(value: x)\n");
    let run = exec::run(&g, false).expect("a mark at the start is not a character of the program");
    assert_eq!(
        run.values.get(&("x".to_string(), "out".to_string())),
        Some(&Value::Int(1))
    );

    // Text is UTF-8 everywhere it is text, and a name is not text: it is ASCII
    // letters, digits and `_`. Saying so beats `bad identifier`.
    let g = build("x = lit(value: \"\u{4f60}\u{597d}\u{ff0c} world\")\nprint(value: x)\n");
    exec::run(&g, false).expect("a string holds any utf-8");
    let e = parser::parse("\u{6570}\u{91cf} = lit(value: 1)\n").expect_err("a name is ASCII");
    assert_eq!(
        e,
        "line 1: `\u{6570}` cannot be part of a name: names are ASCII letters, digits and `_`"
    );
}

#[test]
fn a_condition_reads_a_port_a_literal_a_const_or_another_node() {
    // A `const` is a value the reader already knows, so it belongs in a guard.
    let g = build(
        "const N = 3\nzero = lit(value: 0)\none = lit(value: 1)\ni = add(b: one)\nzero -> i<a|>\ni -[out < N]-> i<a|>\ni -[*]-> print\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("i".to_string(), "out".to_string())),
        Some(&Value::Int(3))
    );

    // Another node is readable too: a condition may ask a value that is
    // produced elsewhere, and the arrival waits on its edge until the answer
    // exists. Same ring, with the bound computed by a step instead of declared.
    let g = build(
        "xs = lit(value: [4, 5, 6])\nzero = lit(value: 0)\none = lit(value: 1)\nn = len(x: xs)\ni = add(b: one)\nzero -> i<a|>\ni -[out < n]-> i<a|>\ni -[*]-> print\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("i".to_string(), "out".to_string())),
        Some(&Value::Int(3)),
        "the ring stopped where `n` said, not where a literal did"
    );

    // A name that is neither is still refused, and the sentence says which two
    // things a condition may name.
    let g = parser::parse(
        "n = lit(value: 5)\np = print()\nn -[value > 5]-> p<value|>\nn -[*]-> p<value|>\n",
    )
    .expect("parse");
    let e = validate::validate(&g).expect_err("neither a port nor a node");
    assert!(
        e.contains("`value` is neither a port of `n` nor a node of this graph"),
        "{e}"
    );
}

#[test]
fn a_failure_in_a_body_says_which_element_it_was() {
    // A container runs one template per element, so a failure inside it is
    // about one value out of many: the index is the difference between "the
    // body failed" and a place to look.
    let g = build(
        "xs = lit(value: [\"1\", \"x\"])\ndef conv(s: Text) -> (out: Int) {\n  out = to_int(text: s)\n}\nys = map(xs: xs, f: conv)\nprint(value: ys)\n",
    );
    let e = exec::run(&g, false).expect_err("must fail");
    assert_eq!(
        e,
        "`ys` (line 5): `map` on `xs[1]`: `ys/out` (line 3): `to_int` cannot read `x` as an integer"
    );

    // `fold` counts the same way, and names the step that went wrong.
    let g = build(
        "xs = lit(value: [1, 0])\nacc0 = lit(value: 10)\nr = fold(xs: xs, f: div_by, acc: acc0)\nprint(value: r)\n\ndef div_by(acc: Int, x: Int) -> (out: Int) {\n  out = div(a: acc, b: x)\n}\n",
    );
    let e = exec::run(&g, false).expect_err("must divide by zero");
    assert_eq!(
        e,
        "`r` (line 3): `fold` on `xs[1]`: `r/out` (line 7): `div` by zero: 10 / 0"
    );

    // And a container that reads a Bool is placed the same way.
    let g = build(
        "xs = lit(value: [\"9\", \"bad\"])\nfs = filter(xs: xs, f: num)\nprint(value: fs)\n\ndef num(s: Text) -> (out: Bool) {\n  n = to_int(text: s)\n  out = gt(a: n, b: 0)\n}\n",
    );
    let e = exec::run(&g, false).expect_err("must fail");
    assert_eq!(
        e,
        "`fs` (line 2): `filter` on `xs[1]`: `fs/n` (line 6): `to_int` cannot read `bad` as an integer"
    );
}

#[test]
fn a_body_that_wants_a_clone_is_finished_before_it_is_copied() {
    // A container copies a body, so the body has to be whole — including the
    // copies its own lines asked for. The outer `map` here clones `outer`,
    // whose `map` names a def written below the file: before the copies were
    // ordered, the clone carried an empty body and the run failed inside it
    // with a message about a list.
    let g = build(
        "def outer(x: Int) -> (out: List<Int>) {\n  xs = range(n: x)\n  ys = map(xs: xs, f: inc)\n  out = id(v: ys)\n}\nxs = range(n: 3)\nr = map(xs: xs, f: outer)\nprint(value: r)\n\ndef inc(x: Int) -> (out: Int) {\n  out = add(a: x, b: 1)\n}\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::List(vec![]),
            Value::List(vec![Value::Int(1)]),
            Value::List(vec![Value::Int(1), Value::Int(2)]),
        ]))
    );

    // A body that asks for a copy of itself has no bottom, and is refused as a
    // program rather than run as a clone with nothing in it.
    let e = parser::parse(
        "def f(xs: List<Int>) -> (out: List<Int>) {\n  ys = map(xs: xs, f: f)\n  out = id(v: ys)\n}\nxs = range(n: 3)\nr = f(xs: xs)\nprint(value: r)\n",
    )
    .expect_err("a body cannot copy itself");
    assert_eq!(
        e,
        "`map` in `ys` copies `f`, and `f` is a body that asks for a copy of itself: a container copies its body, so that has no bottom"
    );
}

#[test]
fn the_listing_shows_the_types_the_checker_worked_out() {
    // A field read is typed by the declaration, and the listing now says so
    // instead of leaving the reader to work it out from the operator table —
    // which for `get` only ever says `Any`.
    let g = build(
        "struct Order { id: Text, qty: Int }\ninput o: Order\nq = get(r: o, key: \"qty\")\nd = mul(a: q, b: 2)\nprint(value: d)\n",
    );
    let text = score_lang::render::graph_text(&g);
    assert!(
        text.contains("q  get  .out: Int  (key=\"qty\", r=@o)"),
        "{text}"
    );
    // The operator table already says `mul` is an `Int`; saying it again on the
    // line is noise, so the annotation is only where the program decided.
    assert!(text.contains("d  mul  .out  (a=@q, b=2)"), "{text}");

    // A field of a record built at run time is not known until then: the
    // listing says the dynamic type rather than nothing, because "nothing" is
    // how a reader used to be told a value had no type at all.
    let g = build("r = record(a: 1)\nv = get(r: r, key: \"a\")\n");
    let text = score_lang::render::graph_text(&g);
    assert!(
        text.contains("v  get  .out: Dyn  (key=\"a\", r=@r)"),
        "{text}"
    );

    // Inside a body as well, and a call carries the def's declared output.
    let g = build(include_str!("../../../examples/policy.score"));
    let text = score_lang::render::graph_text(&g);
    assert!(text.contains("tier  get  .out: Tier"), "{text}");
    assert!(text.contains("pct  rate  .out: Int"), "{text}");
    assert!(text.contains("amounts  map  .out: List<Int>"), "{text}");
}

#[test]
fn a_container_shows_which_def_it_runs() {
    let g = build(include_str!("../../../examples/containers.score"));
    let text = score_lang::render::graph_text(&g);
    assert!(text.contains("f=@inc"), "{text}");
    assert!(text.contains("f=@plus"), "{text}");
}

#[test]
fn a_def_body_shows_in_the_listing() {
    let g = build(include_str!("../../../examples/def.score"));
    let text = score_lang::render::graph_text(&g);
    assert!(
        text.contains("def double(x: Int) -> (result: Dyn)"),
        "{text}"
    );
    assert!(text.contains("body of double"), "{text}");
    assert!(text.contains("result  add  .out  (a=@x, b=@x)"), "{text}");
}

#[test]
fn a_call_is_journaled_under_its_defs_name() {
    // The journal wrote "call" where the graph says the def's name, so a resume
    // compared the two, disagreed, and refused every program with a def in it.
    let g = build(include_str!("../../../examples/def.score"));
    let run = exec::run(&g, false).expect("run");
    let call = run
        .entries
        .iter()
        .find(|e| e.node == "m")
        .expect("the call fired");
    assert_eq!(call.op, "double");

    let text = score_core::journal::write(g.fingerprint(), &run.entries);
    let back = score_core::journal::read(&text).expect("read");
    let seed: BTreeMap<(String, String), Value> = back
        .fired()
        .iter()
        .map(|e| ((e.node.clone(), e.port.clone()), e.value.clone()))
        .collect();
    let again = exec::run_from(&g, false, &seed, back.fired().len()).expect("resume");
    assert!(again.entries.is_empty(), "a finished run has nothing left");
    assert_eq!(
        again.values.get(&("m".to_string(), "result".to_string())),
        Some(&Value::Int(42))
    );
}

#[test]
fn layout_does_not_change_the_graph() {
    // A declaration on one line and the same declaration spread out are one
    // declaration; a chain on one line and the same chain written down in steps
    // are one graph. Line numbers and layout are not in the fingerprint, which
    // is what lets a program be reformatted without its journal going stale.
    let flat = build(
        "enum S { A { x: Int } B { y: Int } }\nstruct P { n: Text, a: Int }\np = print()\nt = lit(value: 1)\nt -> p<value|>\n",
    );
    let spread = build(
        "enum S {\n  A { x: Int }\n  B { y: Int }\n}\nstruct P {\n  n: Text,\n  a: Int\n}\np = print()\nt = lit(value: 1)\nt -> p<value|>\n",
    );
    assert_eq!(flat.fingerprint(), spread.fingerprint());

    let chain = build("x = lit(value: 1)\ny = id()\nz = id()\nx -> y<v|> -> z<v|>\n");
    let stepped = build("x = lit(value: 1)\ny = id()\nz = id()\nx -> y<v|>\n-> z<v|>\n");
    assert_eq!(chain.fingerprint(), stepped.fingerprint());
    assert_eq!(chain.edges.len(), 2);
}

#[test]
fn an_unnamed_step_takes_the_next_number() {
    // A chain step that names a node already made (`a -> c<v|>`) joins it and
    // makes nothing, so it must not take a number — the names would skip and a
    // trace would look as though a step were missing.
    let g = build("a = lit(value: 1)\na -> print\nc = id()\na -> c<v|>\nc -> print\n");
    let names: Vec<&str> = g.nodes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, vec!["a", "print_1", "c", "print_2"]);

    // And they start at one, with no bare `print`.
    let g = build("a = lit(value: 1)\na -> print\na -> print\n");
    let names: Vec<&str> = g.nodes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, vec!["a", "print_1", "print_2"]);
}

#[test]
fn a_checker_refusal_is_pinned_where_a_program_can_reach_it() {
    // The parser's sentences have a table; the checker's did not, so a rule
    // could be reworded — or lose the fact that it is a rule — without a test
    // going red. Every line here is a program a person can write, and the
    // message is what they get back. Placement is part of it: a check error
    // carries the line of the thing it is about.
    let cases: [(&str, &str); 6] = [
        // a step that names an output the operator does not have
        (
            "x = add<|bad>(a: 1, b: 2)\nprint(value: x)\n",
            "`add` has no output port `bad`; it leaves through `out`",
        ),
        // one port fed twice: an argument and an edge
        (
            "n = lit(value: 1)\nx = add(a: n, b: 2)\nn -> x<a|>\nprint(value: x)\n",
            "input `x.a` has both an argument and an edge",
        ),
        // `|=` wants a sum on its left, not an Int
        (
            "n = lit(value: 5)\np = print()\nn -[out |= Circle]-> p<value|>\n",
            "`|=` tests a sum, got Int",
        ),
        // `get` on a named type asks for a field that type declares
        (
            "struct P { a: Int }\np = P(a: 1)\nv = get(r: p, key: \"nope\")\nprint(value: v)\n",
            "`v` reads `nope`, which `P` does not have (it has a)",
        ),
        // a name no step makes
        ("print(value: nope)\n", "unknown node `nope`"),
        // a declared type has to exist — the entry used to be the one place
        // where that was left to the run
        (
            "input p: Nope\nprint(value: p)\n",
            "`p` names the type `Nope`, which this program does not declare",
        ),
    ];
    for (src, want) in cases {
        let g = parser::parse(src).expect(src);
        let e = validate::validate(&g).expect_err(src);
        assert!(e.contains(want), "{src}\n{e}");
        assert!(e.starts_with("line "), "{src}\n{e}");
    }
}

#[test]
fn a_runtime_refusal_says_which_node_and_which_line() {
    // The checker's refusals carry a line; a run's used to be free to say
    // nothing about where they happened — `division by zero` with no node and no
    // line sent the reader looking for a `div` that was not written, and a call
    // whose body never produced its exit named the call but not its place.
    // Both are placed now, and this is the table that keeps them that way.
    let cases: [(&str, &str); 5] = [
        // arithmetic in a guard is read at the node the arrow leaves
        (
            "n = lit(value: 1)\nm = print()\nn -[out / 0 > 1]-> m\nn -[*]-> m\n",
            "`n` (line 3): division by zero",
        ),
        // a body that never produces its declared exit: the call is where to
        // look, not the body, because that is the line the reader wrote
        (
            "def f(x: Int) -> (out: Int) {\n  no = lit(value: false)\n  z = id(v: x)\n  out = id()\n\
             z -[no]-> out<v|>\n}\n\
             y = f(x: 1)\nprint(value: y)\n",
            "`y` (line 7): the body produced no `out`",
        ),
        // a container given a value the checker could not see through: `get`
        // off a record answers `Dyn`, so what is in it is decided at the run
        (
            "def inc(x: Int) -> (out: Int) {\n  out = add(a: x, b: 1)\n}\n\
             r = record(a: 5)\ngot = get(r: r, key: \"a\")\n\
             ys = map(f: inc, xs: got)\nprint(value: ys)\n",
            "`ys` (line 6): `map` needs a list in `xs`",
        ),
        // the operators that refuse a zero say which one and what it was given
        (
            "one = lit(value: 1)\nzero = lit(value: 0)\nq = div(a: one, b: zero)\nprint(value: q)\n",
            "`q` (line 3): `div` by zero: 1 / 0",
        ),
        (
            "one = lit(value: 1)\nzero = lit(value: 0)\nq = mod(a: one, b: zero)\nprint(value: q)\n",
            "`q` (line 3): `mod` by zero: 1 % 0",
        ),
    ];
    for (src, want) in cases {
        let g = parser::parse(src).expect(src);
        validate::validate(&g).expect(src);
        let e = match exec::run(&g, false) {
            Ok(_) => panic!("must refuse: {src}"),
            Err(e) => e,
        };
        assert!(e.contains(want), "{src}\n{e}");
        assert!(e.contains("(line "), "a run failure says where: {src}\n{e}");
    }
}

#[test]
fn unnamed_steps_are_numbered_once_across_the_file() {
    // The README said a step without a name is "named after its operator and a
    // number from one — `print_1`, `print_2`", which reads as one count per
    // operator. It is one count per file: after `a -> dbl -> print`, the print is
    // `print_2` and it is the only print written. These names are what a trace, a
    // journal and an error carry, so the rule has to be the one the code uses.
    let one = build(
        "def dbl(x: Int) -> (out: Int) {\n  out = add(a: x, b: x)\n}\n\
         a = lit(value: 1)\na -> dbl -> print\n",
    );
    let names = |g: &Graph| g.nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>();
    assert!(
        names(&one).contains(&"dbl_1".to_string()),
        "{:?}",
        names(&one)
    );
    assert!(
        names(&one).contains(&"print_2".to_string()),
        "the number counts unnamed steps, not prints: {:?}",
        names(&one)
    );

    // A chain step that joins a node already made takes that name and no number,
    // so the unnamed steps after it do not skip.
    let joined = build(
        "a = lit(value: 1)\nb = lit(value: 2)\nbig = add(a: a)\n\
         a -> print\nb -> big<b|> -> print\n",
    );
    let got = names(&joined);
    assert!(got.contains(&"print_1".to_string()), "{got:?}");
    assert!(got.contains(&"print_2".to_string()), "{got:?}");
    let run = exec::run(&joined, false).expect("run");
    assert_eq!(run.entries.len(), 5, "a, b, big, print_1, print_2");
}

#[test]
fn a_node_s_move_down_the_file_is_not_a_change() {
    // README: "The line is not part of what a node is: moving a node down the
    // file leaves the fingerprint alone, so a journal still resumes the program."
    // The other half of what the fingerprint covers is that it does cover the
    // graph: a changed literal and a reordered file are different programs, and
    // a journal must not be carried across those.
    let plain =
        build("a = lit(value: 1)\nb = lit(value: 2)\nt = add(a: a, b: b)\nprint(value: t)\n");
    let shifted = build(
        "# a comment\n\na = lit(value: 1)\n\n# another\nb = lit(value: 2)\n\
         t = add(a: a, b: b)\nprint(value: t)\n",
    );
    let relit =
        build("a = lit(value: 1)\nb = lit(value: 3)\nt = add(a: a, b: b)\nprint(value: t)\n");
    let reordered =
        build("b = lit(value: 2)\na = lit(value: 1)\nt = add(a: a, b: b)\nprint(value: t)\n");

    assert_eq!(
        plain.fingerprint(),
        shifted.fingerprint(),
        "a blank line and a comment are not the program"
    );
    assert_ne!(plain.fingerprint(), relit.fingerprint(), "a literal is");
    assert_ne!(
        plain.fingerprint(),
        reordered.fingerprint(),
        "and so is the order the nodes are written in"
    );

    // Which is the point of the number: the journal written before the comment
    // was added still describes this program, so it resumes to nothing.
    let run = exec::run(&plain, false).expect("run");
    let again = exec::resume(
        &shifted,
        false,
        &run.entries,
        &BTreeMap::new(),
        run.entries.len(),
    )
    .expect("resume");
    assert!(
        again.entries.is_empty(),
        "nothing was left to do: {:?}",
        again.entries.len()
    );
}

#[test]
fn a_name_from_another_scope_says_which_scope() {
    // A body is a scope: its inside reads its parameters and the steps it writes,
    // and nothing else — that is the constraint a subgraph rests on. It was
    // enforced, but all three refusals came back as "move the line down", advice
    // that cannot work for a name that is outside the body at all, and the entry
    // made it as far as validation, which could only say the node was unknown.
    let cases: [(&str, &str); 7] = [
        (
            "a = lit(value: 1)\ndef f(x: Int) -> (out: Int) {\n  out = add(a: a, b: x)\n}\n\
             r = f(x: 2)\nprint(value: r)\n",
            "`a` is a step outside `f`'s body (line 1): a body reads its parameters, not the program around it",
        ),
        (
            "input n: Int\ndef f(x: Int) -> (out: Int) {\n  out = add(a: n, b: x)\n}\n\
             r = f(x: 2)\nprint(value: r)\n",
            "`n` is this program's input (line 1): a body reads its parameters, not the entry",
        ),
        // one body's names are not another's
        (
            "def a(y: Int) -> (out: Int) {\n  inner = lit(value: 1)\n  out = add(a: inner, b: y)\n}\n\
             def b(x: Int) -> (out: Int) {\n  out = add(a: inner, b: x)\n}\n\
             r = b(x: 2)\nprint(value: r)\n",
            "`inner` is a step in `a`'s body (line 2), and a body's names are its own",
        ),
        // nor the program's
        (
            "def a(y: Int) -> (out: Int) {\n  inner = lit(value: 1)\n  out = add(a: inner, b: y)\n}\n\
             r = a(y: 2)\nprint(value: inner)\n",
            "`inner` is a step in `a`'s body (line 2), and a body's names are its own",
        ),
        // while a name of the same body written below keeps the ordering sentence
        (
            "def f(x: Int) -> (out: Int) {\n  out = add(a: y, b: x)\n  y = lit(value: 1)\n}\n\
             r = f(x: 2)\nprint(value: r)\n",
            "`y` is a step on line 3, and a step's value is read after it fires",
        ),
        // A parameter is a name inside its own body, and a body that reads
        // somebody else's used to be taken as a reference: validation said the
        // node was unknown, and a container's clone said `x` is not a node of
        // `out`. Both were about the wrong thing.
        (
            "def f(x: Int) -> (out: Int) {\n  out = add(a: x, b: 1)\n}\n\
             def tall(y: Int) -> (out: Int) {\n  out = add(a: x, b: y)\n}\n\
             r = tall(y: 2)\nprint(value: r)\n",
            "`x` is a parameter of `f`, not of `tall`: a body reads its own parameters, and the rest are bound at the call site",
        ),
        (
            "def f(x: Int) -> (out: Int) {\n  out = add(a: x, b: 1)\n}\n\
             r = f(x: 2)\nprint(value: x)\n",
            "`x` is a parameter of `f`: a parameter is a name inside its body, and the program around it cannot read one",
        ),
    ];
    for (src, want) in cases {
        let e = match parser::parse(src) {
            Ok(_) => panic!("must be refused: {src}"),
            Err(e) => e,
        };
        assert!(e.contains(want), "{src}\n{e}");
        assert!(e.contains("line "), "the refusal says where: {src}\n{e}");
    }

    // A body's own extra parameter, bound at the call site, still reads.
    let bound = build(
        "def tall(y: Int, x: Int) -> (out: Int) {\n  out = add(a: x, b: y)\n}\n\
         xs = lit(value: [1, 2])\nn = lit(value: 3)\nr = map(f: tall, xs: xs, x: n)\n\
         print(value: r)\n",
    );
    let run = exec::run(&bound, false).expect("run");
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::List(vec![Value::Int(4), Value::Int(5)])),
        "the parameter bound at the call site is what the body reads"
    );
}

#[test]
fn an_attribute_renders_but_stays_out_of_the_graph() {
    // README: "An attribute never becomes a value and never changes what a run
    // does, so it stays out of the graph fingerprint." That sentence carries
    // weight — a journal is matched to its program by that number — so editing a
    // comment must not invalidate a journal written before it. Nothing asserted
    // it, and `@tag` had no test at all.
    let plain = build(
        "def f(x: Int) -> (out: Int) {\n  out = add(a: x, b: 1)\n}\n\
         struct P { a: Int }\np = P(a: 1)\nq = f(x: 1)\nprint(value: q)\n",
    );
    let dressed = build(
        "@doc(\"why it exists\")\ndef f(x: Int) -> (out: Int) {\n  out = add(a: x, b: 1)\n}\n\
         @tag(v2)\nstruct P { a: Int }\np = P(a: 1)\n@doc(\"the call\")\nq = f(x: 1)\nprint(value: q)\n",
    );
    assert_eq!(
        plain.fingerprint(),
        dressed.fingerprint(),
        "an attribute is not part of what the graph is"
    );

    // It is still carried, and it renders where it was written — on the def, on
    // the declaration, on the node.
    let text = score_lang::render::graph_text(&dressed);
    assert!(text.contains("@doc(\"why it exists\")"), "{text}");
    // A `@tag` name comes back quoted: the listing spells a value the way the
    // reader does, so `@tag(v2)` and `@tag("v2")` are the same tag.
    assert!(text.contains("@tag(\"v2\")"), "{text}");
    assert!(text.contains("@doc(\"the call\")"), "{text}");
    assert!(
        !score_lang::render::graph_text(&plain).contains("@doc"),
        "and nowhere else"
    );

    // And a run cannot tell: the same values, from the same nodes.
    let a = exec::run(&plain, false).expect("run");
    let b = exec::run(&dressed, false).expect("run");
    assert_eq!(a.values, b.values, "a run does not read attributes");
}

#[test]
fn a_name_declared_twice_is_refused_not_overwritten() {
    // Every one of these used to keep the second declaration and say nothing,
    // so the file said two things and the machine quietly picked one.
    let cases = [
        (
            "a = lit(value: 1)\na = lit(value: 2)\n",
            "`a` is bound twice",
        ),
        (
            "def f(x: Int) -> (out: Int) {\n  out = id(v: x)\n}\nf = lit(value: 3)\n",
            "`f` is already a def; a step cannot take that name",
        ),
        (
            "def f(x: Int) -> (out: Int) {\n  out = id(v: x)\n}\ndef f(x: Int) -> (out: Int) {\n  out = id(v: x)\n}\n",
            "`def f` is declared twice",
        ),
        (
            "struct P { a: Int, a: Text }\n",
            "`a` is declared twice in this shape",
        ),
        (
            "struct P { a: Int }\nstruct P { b: Int }\n",
            "`struct P` is declared twice",
        ),
        (
            "enum E { A }\nenum E { B }\n",
            "`E` is already an enum; an enum cannot take that name",
        ),
        (
            "enum E { A }\nenum F { A }\n",
            "`A` is already a variant of `E`",
        ),
        ("const K = 1\nconst K = 2\n", "`const K` is declared twice"),
        (
            "def f(a: Int, b: Int) -> (out: Int) {\n  out = add(a: a, b: b)\n}\nn = lit(value: 1)\nr = f(a: n, a: 2, b: n)\n",
            "`a` is given twice",
        ),
        // The same principle inside a signature: a parameter twice, or a
        // parameter wearing the exit's name, is two things called one thing.
        (
            "def f(x: Int, x: Int) -> (out: Int) {\n  out = add(a: x, b: x)\n}\n",
            "`def f` declares `x` twice",
        ),
        (
            "def f(out: Int) -> (out: Int) {\n  out = add(a: out, b: 1)\n}\n",
            "`def f` uses `out` as both a parameter and the exit",
        ),
        // A const is a name too, and a step used to shadow it in silence.
        ("const K = 1\nK = lit(value: 2)\n", "`K` is already a const"),
        // The entry is a name, and it is not a second binding of the same thing:
        // nothing in the file makes that value.
        (
            "input a: Int\na = lit(value: 5)\n",
            "`a` is this program's input; a step cannot take that name",
        ),
        ("a = lit(value: 1)\nconst a = 1\n", "`a` is already a step"),
        // And an attribute written twice on one element kept the last.
        (
            "@doc(\"a\")\n@doc(\"b\")\nx = lit(value: 1)\n",
            "`@doc` is given twice",
        ),
        // One name covers one thing, and the operators are in that namespace
        // too: each of these used to be accepted, and the table read first won
        // — `def add` made every `add(…)` in the file a call of that def, while
        // `struct add` left the operator uncallable, and neither said a word.
        (
            "def add(a: Int, b: Int) -> (out: Int) {\n  out = mul(a: a, b: b)\n}\n",
            "`add` is already an operator; a def cannot take that name",
        ),
        (
            "struct add { a: Int, b: Int }\n",
            "`add` is already an operator; a struct cannot take that name",
        ),
        (
            "enum E { add { a: Int } }\n",
            "`add` is already an operator; a variant cannot take that name",
        ),
        (
            "add = lit(value: 1)\n",
            "`add` is already an operator; a step cannot take that name",
        ),
        (
            "const get = 1\n",
            "`get` is already an operator; a const cannot take that name",
        ),
        (
            "input add: Int\n",
            "`add` is already an operator; the entry cannot take that name",
        ),
        // `match` is handled beside the operator table rather than in it, and
        // its name is just as taken.
        (
            "map = lit(value: 1)\n",
            "`map` is already an operator; a step cannot take that name",
        ),
        // The same namespace across the declarations themselves: whether the
        // type or the value came first used to decide which one a use meant.
        (
            "struct Circle { r: Int }\nenum Shape { Circle { r: Int } }\n",
            "`Circle` is already a struct; a variant cannot take that name",
        ),
        (
            "def Foo(x: Int) -> (out: Int) {\n  out = id(v: x)\n}\nenum E { Foo { x: Int } }\n",
            "`Foo` is already a def; a variant cannot take that name",
        ),
        (
            "Foo = lit(value: 1)\nenum E { Foo { x: Int } }\n",
            "`Foo` is already a step; a variant cannot take that name",
        ),
        (
            "S = lit(value: 1)\nenum S { A { x: Int } }\n",
            "`S` is already a step; an enum cannot take that name",
        ),
        (
            "enum E { A { x: Int } }\nconst A = 1\n",
            "`A` is already a variant of `E`; a const cannot take that name",
        ),
        (
            "input Circle: Int\nstruct Circle { r: Int }\n",
            "`Circle` is already this program's input; a struct cannot take that name",
        ),
        // A parameter is a name in the body's graph, and it is checked there:
        // `add(…)` would reach the operator while `add` alone read the
        // parameter, and a parameter named after a def would make `g(…)` the
        // def in its own body.
        (
            "def f(add: Int) -> (out: Int) {\n  out = id(v: add)\n}\n",
            "`add` is already an operator; a parameter cannot take that name",
        ),
        (
            "def g(x: Int) -> (out: Int) {\n  out = id(v: x)\n}\ndef f(g: Int) -> (out: Int) {\n  out = id(v: g)\n}\n",
            "`g` is already a def; a parameter cannot take that name",
        ),
    ];
    for (src, want) in cases {
        let e = parser::parse(src).expect_err(src);
        assert!(e.contains(want), "{src}\n{e}");
        // Placed, like every other reading error.
        assert!(e.starts_with("line "), "{src}\n{e}");
    }
}

#[test]
fn a_guard_is_checked_where_it_is_read() {
    // Both sides of a comparison are static — a port's type and a literal's —
    // so a guard that cannot hold is a reading error, not a run that dies at
    // the first arrival with a message naming no line.
    let e = parser::parse("n = lit(value: 5)\nn -[out > \"x\"]-> print\nn -[*]-> print\n")
        .expect("parse");
    let e = validate::validate(&e).expect_err("must be invalid");
    assert_eq!(
        e,
        "line 2: `>` compares Int with Int or Text with Text, got Int and Text"
    );

    let g = parser::parse("n = lit(value: 5)\nn -[out]-> print\nn -[*]-> print\n").expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert_eq!(e, "line 2: a condition must be Bool, got Int");

    // Arithmetic and the connectives are checked the same way.
    let g = parser::parse("t = lit(value: \"a\")\nt -[out + 1 > 2]-> print\nt -[*]-> print\n")
        .expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert_eq!(e, "line 2: `+` works on Int, got Text and Int");

    // A guard over a dynamic port cannot be decided by reading, so it is left
    // to the run rather than refused.
    let g = parser::parse(
        "r = record(a: 1)\nv = get(r: r, key: \"a\")\nv -[out > 0]-> print\nv -[*]-> print\n",
    )
    .expect("parse");
    validate::validate(&g).expect("a record's field is not known until the run");

    // A condition that ends early says so instead of naming `None`.
    let e = parser::parse("n = lit(value: 5)\nn -[out >]-> print\nn -[*]-> print\n")
        .expect_err("must not parse");
    assert!(
        e.contains("a condition ends early: an operator needs a value on both sides"),
        "{e}"
    );
}

#[test]
fn a_name_is_a_step_and_an_alias_says_so() {
    // `b = a` used to be accepted and dropped: the program lost the line and
    // then failed on a node nobody could see.
    let e = parser::parse("a = lit(value: 1)\nb = a\n").expect_err("must not parse");
    assert_eq!(
        e,
        "line 2: `b = a` names a value without making a step, and a name here is a step: write `b = id(v: a)`"
    );
    let e = parser::parse("a = lit(value: 1)\nb = a<|out>\n").expect_err("must not parse");
    assert!(e.contains("write `b = id(v: a)`"), "{e}");
    // A call is still a call, including one with a port spec — and the spec
    // goes before the arguments, as everywhere else.
    assert!(parser::parse("a = lit(value: 1)\nb = id<|out>(v: a)\n").is_ok());
    let e = parser::parse("a = lit(value: 1)\nb = id(v: a)<|out>\n").expect_err("spec after args");
    assert!(e.contains("trailing tokens"), "{e}");
}

#[test]
fn a_def_can_hand_its_input_back() {
    let g = build(include_str!("../../../examples/echo.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("ys".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Int(0),
            Value::Int(1),
            Value::Int(2)
        ]))
    );
    assert_eq!(
        run.values.get(&("total".to_string(), "out".to_string())),
        Some(&Value::Int(3))
    );

    // Through a def called once, too: the exit is a step like any other.
    let g = build(
        "def same(x: Int) -> (out: Int) {\n  out = id(v: x)\n}\nn = lit(value: 7)\nr = same(x: n)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::Int(7))
    );
}

#[test]
fn json_reads_what_json_writes() {
    // UTF-16 surrogate pairs are how JSON writes what one escape cannot hold,
    // and they are legal input: a reader that refuses them refuses real data.
    let v = score_core::journal::value_text("\"\\ud83d\\ude80\"").expect("an emoji");
    assert_eq!(v, Value::Text("🚀".to_string()));
    assert_eq!(v.to_json(), "\"🚀\"");
    // Half of a pair is not a character.
    let e = score_core::journal::value_text("\"\\ud83d\"").expect_err("a lone high surrogate");
    assert!(e.contains("lone surrogate"), "{e}");
    let e = score_core::journal::value_text("\"\\ude80\"").expect_err("a lone low surrogate");
    assert!(e.contains("lone surrogate"), "{e}");
    // 128 levels is the bound, and it is a message, not a stack overflow.
    let ok = format!("{}1{}", "[".repeat(128), "]".repeat(128));
    assert!(
        score_core::journal::value_text(&ok).is_ok(),
        "128 levels fit"
    );
    let too_deep = format!("{}1{}", "[".repeat(129), "]".repeat(129));
    let e = score_core::journal::value_text(&too_deep).expect_err("129 levels do not");
    assert_eq!(e, "the value nests deeper than 128 levels");
}

#[test]
fn a_value_can_answer_in_json() {
    // The boundary reads JSON — the entry, the journal — so a program that has
    // to hand something back should be able to write it.
    let g = build(
        "r = record(name: \"ada\", age: 36)\nxs = range(n: 3)\nt = to_json(v: r)\nq = to_json(v: xs)\n",
    );
    let run = exec::run(&g, false).expect("run");
    let t = run.values.get(&("t".to_string(), "out".to_string()));
    assert_eq!(
        t,
        Some(&Value::Text("{\"age\":36,\"name\":\"ada\"}".to_string()))
    );
    assert_eq!(
        run.values.get(&("q".to_string(), "out".to_string())),
        Some(&Value::Text("[0,1,2]".to_string()))
    );

    // It is the encoding the journal reads, so it round-trips: a value written
    // out and read back is the same value, variants included.
    let v = Value::Variant {
        tag: "Circle".to_string(),
        fields: [("r".to_string(), Value::Int(2))].into_iter().collect(),
    };
    let text = v.to_json();
    assert_eq!(text, "{\"variant\":\"Circle\",\"fields\":{\"r\":2}}");
    assert_eq!(
        score_core::journal::value_text(&text).expect("reads back"),
        v
    );

    // Text is escaped, not pasted: the output has to parse.
    let g = build("t = to_json(v: \"a \\\"q\\\" b\")\n");
    let run = exec::run(&g, false).expect("run");
    let t = run
        .values
        .get(&("t".to_string(), "out".to_string()))
        .cloned();
    let Value::Text(text) = t.expect("text") else {
        panic!("not text")
    };
    assert_eq!(
        score_core::journal::value_text(&text).expect("reads back"),
        Value::Text("a \"q\" b".to_string())
    );
}

#[test]
fn a_wrong_port_name_is_answered_with_the_ports_there_are() {
    // A port name is a typo ninety-nine times in a hundred, and the fix is to
    // see the right one rather than to go and read the operator's table.
    let g = parser::parse("xs = range(n: 3)\nv = at(xs: xs, i: 0)\n").expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert_eq!(
        e,
        "line 2: `at` has no input port `i`; it takes `xs`, `index`"
    );

    let g = parser::parse("xs = range(n: 3)\nt = join(xs: xs, on: \"-\")\n").expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(e.contains("takes `xs`, `sep`"), "{e}");

    // A container also takes the body's own parameters, and says so.
    let e = parser::parse(
        "def inc(x: Int) -> (out: Int) {\n  out = add(a: x, b: 1)\n}\nxs = range(n: 2)\nys = map(xs: xs, f: inc, init: 1)\n",
    )
    .expect_err("must not parse");
    assert!(e.contains("has no port `init`"), "{e}");
}

#[test]
fn a_failure_says_what_it_was_computing() {
    // A number that is wrong is worse than a stop: say what the sum was.
    let g = build("a = lit(value: 1)\nz = sub(a: a, b: 1)\nq = div(a: a, b: z)\nprint(value: q)\n");
    let e = exec::run_from(&g, false, &BTreeMap::new(), 0).expect_err("must divide by zero");
    assert_eq!(e, "`q` (line 3): `div` by zero: 1 / 0");

    // The same for a container whose argument is unusable: which node, where.
    // `x` comes in by edge — a name there is refused when the graph is read.
    let g = build("a = lit(value: 1)\nc = collect(n: 0)\na -> c<x|>\nprint(value: c)\n");
    let e = exec::run_from(&g, false, &BTreeMap::new(), 0).expect_err("must refuse n");
    assert_eq!(e, "`c` (line 2): `collect` needs a positive `n`");
}

#[test]
fn a_deep_shape_is_checked_to_the_bottom() {
    // The walk used to stop at eight levels and answer Ok, so a struct nine deep
    // admitted any garbage at the bottom — the entry promised and did not check.
    let mut src = String::from("struct L1 { v: Int }\n");
    for i in 2..=10 {
        src.push_str(&format!("struct L{i} {{ a: L{} }}\n", i - 1));
    }
    src.push_str("input d: L10\nt = to_text(v: d)\n");
    let g = build(&src);

    let mut good = String::from("{\"v\":1}");
    for _ in 1..10 {
        good = format!("{{\"a\":{good}}}");
    }
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "d".to_string(),
        score_core::journal::value_text(&good).expect("value"),
    );
    exec::run_with(&g, false, &inputs).expect("a shape that fits is admitted");

    let mut bad = String::from("{\"v\":\"nope\"}");
    for _ in 1..10 {
        bad = format!("{{\"a\":{bad}}}");
    }
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "d".to_string(),
        score_core::journal::value_text(&bad).expect("value"),
    );
    let e = exec::run_with(&g, false, &inputs).expect_err("must be refused");
    assert!(
        e.contains("`d.a.a.a.a.a.a.a.a.a.v` is Int here, and this run gives it Text"),
        "{e}"
    );
}

#[test]
fn a_sum_can_come_in_through_the_entry() {
    // A variant crosses the way `to_json` writes it, so an object can carry a
    // sum field. The tag has to belong to that sum and the fields have to be
    // the ones it declares — the entry is where a promise is made.
    let g = build(include_str!("../../../examples/policy.score"));
    let given = |json: &str| {
        let mut m = BTreeMap::new();
        m.insert(
            "order".to_string(),
            score_core::journal::value_text(json).expect("value"),
        );
        m
    };
    let run = exec::run_with(
        &g,
        false,
        &given(r#"{"id":"o1","tier":{"variant":"Gold","fields":{}},"lines":[{"sku":"a","qty":2,"unit":500}]}"#),
    )
    .expect("run");
    assert_eq!(
        run.values.get(&("total".to_string(), "out".to_string())),
        Some(&Value::Int(880))
    );
    assert_eq!(
        run.values.get(&("verdict".to_string(), "out".to_string())),
        Some(&Value::Text("auto approved".to_string()))
    );

    // The tag has to be a variant of the declared sum.
    let e = exec::run_with(
        &g,
        false,
        &given(r#"{"id":"o1","tier":{"variant":"Diamond","fields":{}},"lines":[]}"#),
    )
    .expect_err("no such variant");
    assert!(
        e.contains("`order.tier` is the sum `Tier`, and no variant is called `Diamond`"),
        "{e}"
    );

    // And the fields have to be that variant's.
    let e = exec::run_with(
        &g,
        false,
        &given(r#"{"id":"o1","tier":{"variant":"Gold","fields":{"x":1}},"lines":[]}"#),
    )
    .expect_err("not a field");
    assert!(
        e.contains("`order.tier.x` is not a field of `Tier.Gold`"),
        "{e}"
    );

    // A variant with fields is checked field by field, at the entry.
    let g = build(
        "enum Shape { Circle { r: Int } Rect { w: Int } }\nstruct Box { s: Shape }\ninput b: Box\n",
    );
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "b".to_string(),
        score_core::journal::value_text(r#"{"s":{"variant":"Circle","fields":{"r":"big"}}}"#)
            .expect("value"),
    );
    let e = exec::run_with(&g, false, &inputs).expect_err("must be refused");
    assert!(
        e.contains("`b.s.r` is Int here, and this run gives it Text"),
        "{e}"
    );
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "b".to_string(),
        score_core::journal::value_text(r#"{"s":{"variant":"Rect","fields":{}}}"#).expect("value"),
    );
    let e = exec::run_with(&g, false, &inputs).expect_err("must be refused");
    assert!(
        e.contains("`b.s.w` is missing: `Shape.Rect` declares it as Int"),
        "{e}"
    );

    // A variant of a different sum is not this sum's variant.
    let g = build("enum A { One }\nenum B { Two }\nstruct P { x: A }\ninput p: P\n");
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "p".to_string(),
        score_core::journal::value_text(r#"{"x":{"variant":"Two","fields":{}}}"#).expect("value"),
    );
    let e = exec::run_with(&g, false, &inputs).expect_err("belongs elsewhere");
    assert!(
        e.contains(
            "`p.x` is the sum `A`, and this run gives the variant `Two`, which belongs to `B`"
        ),
        "{e}"
    );
}

#[test]
fn a_variant_leaves_on_the_nodes_own_port() {
    // The slot a value goes out on is the node's own port. It used to be
    // renamed to the variant's tag for every node that produced one, so a
    // `get` returning a variant put it on a port no edge named: the node fired
    // and nothing downstream did, with no error to say so.
    let g = build(
        "enum Tier { Plain Gold }\nstruct Order { tier: Tier }\ninput o: Order\nt = get(r: o, key: \"tier\")\nprint(value: t)\n",
    );
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "o".to_string(),
        score_core::journal::value_text(r#"{"tier":{"variant":"Gold","fields":{}}}"#)
            .expect("value"),
    );
    let run = exec::run_with(&g, false, &inputs).expect("run");
    assert!(
        run.entries.iter().any(|e| e.node == "print_1"),
        "the print fired: {:?}",
        run.entries.iter().map(|e| &e.node).collect::<Vec<_>>()
    );

    // And a variant read out of a struct is a value `match` can consume: this
    // is the shape the misnamed slot broke.
    let g = build(
        "enum Tier { Plain Gold }\nstruct Order { tier: Tier }\ninput o: Order\nt = get(r: o, key: \"tier\")\nz = lit(value: 0)\ntw = lit(value: 12)\nr = id()\nz -[t |= Plain]-> r<v|>\ntw -[t |= Gold]-> r<v|>\nprint(value: r)\n",
    );
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "o".to_string(),
        score_core::journal::value_text(r#"{"tier":{"variant":"Gold","fields":{}}}"#)
            .expect("value"),
    );
    let run = exec::run_with(&g, false, &inputs).expect("run");
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::Int(12))
    );

    // The same through a call: a def that hands its parameter back leaves the
    // variant on the port the def declares.
    let g = build(
        "enum Tier { Plain Gold }\ndef same(v: Tier) -> (out: Tier) {\n  out = id(v: v)\n}\nstruct Order { tier: Tier }\ninput o: Order\nt = get(r: o, key: \"tier\")\nw = same(v: t)\nprint(value: w)\n",
    );
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "o".to_string(),
        score_core::journal::value_text(r#"{"tier":{"variant":"Gold","fields":{}}}"#)
            .expect("value"),
    );
    let run = exec::run_with(&g, false, &inputs).expect("run");
    assert_eq!(
        run.values.get(&("w".to_string(), "out".to_string())),
        Some(&Value::Variant {
            tag: "Gold".to_string(),
            fields: BTreeMap::new(),
        })
    );

    // And the journal carries the port the graph has, so the run still
    // resumes: the entry comes back from the header, not from an entry.
    let text = score_core::journal::write(g.fingerprint(), &run.entries);
    let back = score_core::journal::read(&text).expect("read");
    let slots: BTreeMap<(String, String), Value> = inputs
        .iter()
        .map(|(k, v)| ((k.clone(), "out".to_string()), v.clone()))
        .collect();
    let again = exec::resume(&g, false, &back.fired(), &slots, back.fired().len()).expect("resume");
    assert!(again.entries.is_empty(), "{:?}", again.entries);
}

#[test]
fn a_shape_the_language_does_not_have_says_what_to_write_instead() {
    // Nesting is an edge here, so a call inside an argument is refused with the
    // node the reader meant to make.
    let e = parser::parse("x = record(a: 1)\np = print(value: keys(r: x))\n")
        .expect_err("must not parse");
    assert_eq!(
        e,
        "line 2: an argument is a name or a literal, not a call: give `keys` a node of its own (`x = keys(…)`) and pass `value: x`"
    );

    // An assignment is one call; a chain is a line of its own.
    let e = parser::parse("n = lit(value: 1)\nx = n -> print\n").expect_err("must not parse");
    assert_eq!(
        e,
        "line 2: `x = ` takes one call, not a chain: assign the first step (`x = …`) and give the chain a line of its own"
    );
}

#[test]
fn a_later_error_is_placed_too() {
    // Validate: the node that is missing a source, on the line it was written.
    let g = parser::parse("a = lit(value: 1)\nb = add(a: a)\nprint(value: b)\n").expect("parse");
    let e = validate::validate(&g).expect_err("must not validate");
    assert_eq!(e, "line 2: input `b.b` has no source");

    // A port that mixes a conditional edge with an unconditional one is placed
    // at the port's edge: the guards of one port are judged together.
    let g =
        parser::parse("s = lit(value: 1)\np = print()\ns -> p<value|>\ns -[out > 0]-> p<value|>\n")
            .expect("parse");
    let e = validate::validate(&g).expect_err("must not validate");
    assert!(e.starts_with("line 3: `s.out` mixes conditional"), "{e}");

    // Run: an operator that fails says which node, and where it was written.
    let g =
        build("m = lit(value: 9223372036854775807)\nbig = add(a: m, b: 1)\nprint(value: big)\n");
    let e = exec::run_from(&g, false, &BTreeMap::new(), 0).expect_err("must overflow");
    assert_eq!(
        e,
        "`big` (line 2): `add` overflows: 9223372036854775807 + 1"
    );

    // The line is where a node was written, not part of what it is: a program
    // moved down the file is the same graph, so a journal still resumes it.
    let tight =
        parser::parse("m = lit(value: 1)\nn = add(a: m, b: 1)\nprint(value: n)\n").expect("parse");
    let loose =
        parser::parse("\n\n# moved\nm = lit(value: 1)\n\nn = add(a: m, b: 1)\n\nprint(value: n)\n")
            .expect("parse");
    assert_eq!(tight.fingerprint(), loose.fingerprint());
    assert_ne!(
        tight.node("n").map(|n| n.line),
        loose.node("n").map(|n| n.line)
    );
}

#[test]
fn an_error_names_the_line_it_came_from() {
    let e =
        parser::parse("# a comment\na = lit(value: 1)\nc = oops(broken here\nd = lit(value: 3)\n")
            .expect_err("must not parse");
    assert_eq!(e, "line 3: expected `:` after `broken`");

    // A body is read by a nested call, and its lines are the file's lines —
    // labelled once, not once per nesting level.
    let e = parser::parse(
        "# a comment\ndef f(x: Int) -> (out: Int) {\n  out = oops(nope\n}\nprint(value: f(x: 1))\n",
    )
    .expect_err("must not parse");
    assert_eq!(e, "line 3: expected `:` after `nope`");

    // A declaration that is refused is placed as well.
    let e = parser::parse(
        "def g(a: Text) -> (x: Text, y: Text) {\n  x = lit(value: 1)\n  y = lit(value: 2)\n}\nprint(value: g(a: \"q\")<|x>)\n",
    )
    .expect_err("must not parse");
    assert!(
        e.starts_with("line 1: `def g` declares several exits"),
        "{e}"
    );
}

#[test]
fn an_entry_list_is_checked_element_by_element() {
    // `List<Int>` used to admit `List<Any>` — any list at all — so `["a"]`
    // crossed the entry and failed in the middle of the run. The entry is
    // where the promise is made, so the elements are checked there, by index.
    let g = build("input xs: List<Int>\ntotal = sum(xs: xs)\nprint(value: total)\n");
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "xs".to_string(),
        Value::List(vec![Value::Int(1), Value::Int(2)]),
    );
    let run = exec::run_with(&g, false, &inputs).expect("run");
    assert_eq!(
        run.values.get(&("total".to_string(), "out".to_string())),
        Some(&Value::Int(3))
    );
    let mut bad = BTreeMap::new();
    bad.insert(
        "xs".to_string(),
        Value::List(vec![Value::Int(1), Value::Text("a".to_string())]),
    );
    let e = exec::run_with(&g, false, &bad).expect_err("must be refused");
    assert!(
        e.contains("`xs[1]` is Int here, and this run gives it Text"),
        "{e}"
    );

    // A list of declared shapes is walked the whole way down.
    let g = build(include_str!("../../../examples/lines.score"));
    let mut inputs = BTreeMap::new();
    inputs.insert(
        "lines".to_string(),
        Value::List(vec![Value::Record(
            [
                ("sku".to_string(), Value::Text("a".to_string())),
                ("qty".to_string(), Value::Int(2)),
            ]
            .into_iter()
            .collect(),
        )]),
    );
    let run = exec::run_with(&g, false, &inputs).expect("run");
    assert_eq!(
        run.values.get(&("total".to_string(), "out".to_string())),
        Some(&Value::Int(2))
    );
    let mut bad = BTreeMap::new();
    bad.insert(
        "lines".to_string(),
        Value::List(vec![Value::Record(
            [("sku".to_string(), Value::Text("a".to_string()))]
                .into_iter()
                .collect(),
        )]),
    );
    let e = exec::run_with(&g, false, &bad).expect_err("must be refused");
    assert!(
        e.contains("`lines[0].qty` is missing: `Line` declares it as Int"),
        "{e}"
    );
}

#[test]
fn the_journal_carries_the_entry_so_a_resume_is_the_same_run() {
    let g = build(include_str!("../../../examples/entry.score"));
    let mut inputs = BTreeMap::new();
    inputs.insert("budget".to_string(), Value::Int(2));
    let run = exec::run_with(&g, false, &inputs).expect("run");

    let bytes = score_core::journal::write_with(
        g.fingerprint(),
        &inputs,
        &run.entries.iter().cloned().map(journal::Record::Fired).collect::<Vec<_>>(),
    );
    assert_eq!(&bytes[..4], b"SCRJ", "the header says what the file is");
    assert_eq!(
        u64::from_le_bytes(bytes[5..13].try_into().expect("eight bytes")),
        g.fingerprint(),
        "the header names the program"
    );
    let back = score_core::journal::read(&bytes).expect("read");
    assert_eq!(back.inputs.get("budget"), Some(&Value::Int(2)));

    // A resume takes the entry from the journal, so the caller does not have to
    // remember it — and the seed it produces is the one the run started with.
    let seed = exec::input_seed(&g, &back.inputs).expect("seed");
    assert_eq!(
        seed.get(&("budget".to_string(), "out".to_string())),
        Some(&Value::Int(2))
    );

    // A different entry is a different run wearing the same history: refused.
    let mut other = BTreeMap::new();
    other.insert("budget".to_string(), Value::Int(7));
    let e = exec::merge_inputs(&back.inputs, &other).expect_err("must be refused");
    assert!(
        e.contains("the journal ran with `budget` = 2, and this resume gives 7"),
        "{e}"
    );
    // Repeating the same entry is not a conflict.
    let same = exec::merge_inputs(&back.inputs, &back.inputs).expect("same");
    assert_eq!(same, back.inputs);

    // A journal of a program with no entry carries none: the header says what
    // was given, and nothing was.
    let none = score_core::journal::write(g.fingerprint(), &run.entries);
    let back = score_core::journal::read(&none).expect("read");
    assert!(back.inputs.is_empty());
}

#[test]
fn an_entry_of_a_declared_shape_is_checked_where_it_crosses() {
    fn rec(pairs: &[(&str, Value)]) -> Value {
        Value::Record(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    }
    let buyer = rec(&[
        ("name", Value::Text("ada".to_string())),
        ("vip", Value::Bool(true)),
    ]);
    let g = build(include_str!("../../../examples/purchase.score"));

    let mut inputs = BTreeMap::new();
    inputs.insert(
        "purchase".to_string(),
        rec(&[
            ("sku", Value::Text("a".to_string())),
            ("qty", Value::Int(3)),
            ("buyer", buyer.clone()),
        ]),
    );
    let run = exec::run_with(&g, false, &inputs).expect("run");
    assert_eq!(
        run.values.get(&("price".to_string(), "out".to_string())),
        Some(&Value::Int(6))
    );

    // A field left out, a field nobody declared, and a nested field of the
    // wrong type are each refused by path while the run is being set up.
    let refused = |v: Value| {
        let mut m = BTreeMap::new();
        m.insert("purchase".to_string(), v);
        exec::run_with(&g, false, &m).expect_err("must be refused")
    };
    let e = refused(rec(&[
        ("sku", Value::Text("a".to_string())),
        ("qty", Value::Int(3)),
        ("buyer", rec(&[("vip", Value::Bool(true))])),
    ]));
    assert!(
        e.contains("`purchase.buyer.name` is missing: `Buyer` declares it as Text"),
        "{e}"
    );
    let e = refused(rec(&[
        ("sku", Value::Text("a".to_string())),
        ("qty", Value::Int(3)),
        ("coupon", Value::Text("x".to_string())),
        ("buyer", buyer.clone()),
    ]));
    assert!(
        e.contains("`purchase.coupon` is not a field of `Purchase`"),
        "{e}"
    );
    let e = refused(rec(&[
        ("sku", Value::Text("a".to_string())),
        ("qty", Value::Int(3)),
        (
            "buyer",
            rec(&[("name", Value::Int(1)), ("vip", Value::Bool(true))]),
        ),
    ]));
    assert!(
        e.contains("`purchase.buyer.name` is Text here, and this run gives it Int"),
        "{e}"
    );

    // A sum crosses as a variant, and anything else is refused at the entry.
    let g =
        parser::parse("enum Shape {\n  Circle { r: Int }\n}\ninput s: Shape\nprint(value: s)\n")
            .expect("parse");
    let mut sum = BTreeMap::new();
    sum.insert("s".to_string(), Value::Int(1));
    let e = exec::run_with(&g, false, &sum).expect_err("must be refused");
    assert!(
        e.contains("`s` is the sum `Shape` here, and this run gives it Int"),
        "{e}"
    );
    let mut sum = BTreeMap::new();
    sum.insert(
        "s".to_string(),
        Value::Variant {
            tag: "Circle".to_string(),
            fields: BTreeMap::from([("r".to_string(), Value::Int(2))]),
        },
    );
    exec::run_with(&g, false, &sum).expect("a variant is what a sum is");
}

#[test]
fn a_def_has_one_exit() {
    // Several exits would make a call site pick which view of the same call it
    // wants; a def leaves through one, and a body that must publish two things
    // builds one value to leave through.
    let e = parser::parse(
        "def f(t: Text) -> (head: Text, tail: Text) {\n  head = trim(text: t)\n  tail = upper(text: t)\n}\n",
    )
    .expect_err("two exits");
    assert!(e.contains("declares several exits (head, tail)"), "{e}");

    let e = parser::parse("def f() -> () {\n  none = lit(value: 0)\n}\n").expect_err("no exit");
    assert!(e.contains("declares no exit"), "{e}");
}

#[test]
fn a_type_is_checked_on_what_it_names() {
    // What a type carries is what a reader can check before the run: a list's
    // element type, a struct's fields. `Record` carries none — it stands for a
    // record of anything — so a record's shape is settled by the value it is
    // given, and that is the one shape question that waits for the run. The
    // README says all three; this follows each to where it is answered.
    let list = "def count(rs: List<Int>) -> (out: Int) {\n  out = len(x: rs)\n}\n\
                t = lit(value: [\"a\", \"b\"])\nn = count(rs: t)\nprint(value: n)\n";
    let e = parser::parse(list).expect_err("a list of texts is not a list of ints");
    assert!(
        e.contains("`count.rs` wants List<Int>, got List<Text>"),
        "the element is part of the type: {e}"
    );

    // One `Record` parameter, two shapes: the extra field is not a mistake.
    let any = "def field(r: Record) -> (out: Text) {\n  out = get(r: r, key: \"a\")\n}\n\
               p = lit(value: {a: \"x\"})\nq = lit(value: {a: \"y\", b: 1})\n\
               r1 = field(r: p)\nr2 = field(r: q)\nprint(value: r1)\nprint(value: r2)\n";
    let g = build(any);
    let run = exec::run(&g, false).expect("a record of anything takes both shapes");
    // The calls are the root frame's firings; the body's own firings are the
    // trace's, one level down.
    for (call, want) in [("r1", "x"), ("r2", "y")] {
        assert_eq!(
            run.values.get(&(call.to_string(), "out".to_string())),
            Some(&Value::Text(want.to_string())),
            "`{call}` read the field out of its own shape"
        );
    }

    // And a field a `Record` does not have is a run-time refusal, because the
    // type never said which fields there are.
    let missing = "def field(r: Record) -> (out: Text) {\n  out = get(r: r, key: \"a\")\n}\n\
                   q = lit(value: {b: 1})\nr2 = field(r: q)\nprint(value: r2)\n";
    let g = build(missing);
    let e = exec::run(&g, false).expect_err("the field is not there");
    assert!(
        e.contains("`out` (line 2): `get`: the record has no field `a`"),
        "{e}"
    );

    // A struct names its fields, so the same read is refused before the run —
    // and the refusal lists what the struct does have.
    let named = "struct Point {\n  x: Int\n  y: Int\n}\np = Point(x: 1, y: 2)\n\
                 g = get(r: p, key: \"z\")\nprint(value: g)\n";
    let g = parser::parse(named).expect("the file parses; the field is not a parse question");
    let e = validate::validate(&g).expect_err("Point has no `z`");
    assert!(
        e.contains("line 6: `g` reads `z`, which `Point` does not have (it has x, y)"),
        "{e}"
    );
}

#[test]
fn a_complaint_about_an_edge_says_which_line_it_is_on() {
    // An edge is written on one line, and a reader's fix is on that line: widen a
    // type, rename a port, add a condition. The guard's complaint carried the
    // line while a type that does not fit, a port that is not there and a ring
    // without a condition came back with no line at all — so the line is added in
    // one place for the whole loop now, and this holds every sentence to it.
    let ring = "n = lit(value: 3)\nseed = lit(value: 0)\nacc = add()\nseed -> acc<b|>\n\
                n -> acc<a|>\nacc -> acc<b|>\nacc -[*]-> print<value|>\n";
    let cases: [(&str, &str, &str, &str); 9] = [
        (
            "a type that does not fit",
            "t = lit(value: \"x\")\nn = add(a: 0, b: 0)\nt -> n<a|>\nb = lit(value: 1)\n\
             b -> n<b|>\nprint(value: n)\n",
            "t -> n<a|>",
            "edge `t.out` -> `n.a` feeds Text into Int",
        ),
        (
            "a port that is not there",
            "n = lit(value: 1)\np = print()\nn -> p<nope|>\n",
            "n -> p<nope|>",
            "`print` has no input port `nope`; it takes `value`",
        ),
        (
            "a ring whose back edge has no condition",
            ring,
            "acc -> acc<b|>",
            "edge `acc.out` -> `acc.b` closes a ring; a back edge ends on its condition",
        ),
        (
            "a condition that compares two kinds",
            "xs = lit(value: 1)\nxs -[out > \"x\"]-> print\n",
            "xs -[out > \"x\"]-> print",
            "`>` compares Int with Int or Text with Text, got Int and Text",
        ),
        (
            "an edge into a constructor",
            "enum Shape {\n  Circle { r: Int }\n}\nn = lit(value: 1)\nc = Circle(r: 1)\n\
             n -> c\nprint(value: c)\n",
            "n -> c",
            "`c` is a `Circle`: a constructor is built from its fields",
        ),
        (
            "a condition that is not Bool",
            "xs = lit(value: 1)\nxs -[! out]-> print\n",
            "xs -[! out]-> print",
            "`!` wants Bool, got Int",
        ),
        (
            "an `&&` with a side that is not Bool",
            "xs = lit(value: 1)\nxs -[out > 1 && out]-> print\n",
            "xs -[out > 1 && out]-> print",
            "`&&` wants Bool, got Bool and Int",
        ),
        (
            "an `||` with a side that is not Bool",
            "xs = lit(value: 1)\nxs -[out > 1 || out]-> print\n",
            "xs -[out > 1 || out]-> print",
            "`||` wants Bool, got Bool and Int",
        ),
        (
            "a port that tests cases and misses one",
            "enum Shape {\n  Circle { r: Int }\n  Rect { w: Int }\n}\n\
             c = Circle(r: 1)\nx = id()\nc -[Circle |= Circle]-> x<v|>\n",
            "c -[Circle |= Circle]-> x<v|>",
            "`c.Circle` is `Shape` and its arms miss `Rect`: a port that tests cases with `|=` accounts for all of them, or takes a `[*]` arm",
        ),
    ];
    for (what, src, marker, want) in cases {
        let line = src
            .lines()
            .position(|l| l.contains(marker))
            .unwrap_or_else(|| panic!("{what}: no line holds {marker:?}"))
            + 1;
        // The refusal comes from one pass or the other — a constructor takes no
        // input edge, and the parser is the first to know — so both are asked and
        // the first answer is the one a reader would see.
        let e = match parser::parse(src) {
            Err(e) => e,
            Ok(g) => validate::validate(&g).expect_err(what),
        };
        let want = format!("line {line}: {want}");
        assert!(e.starts_with(&want), "{what}: wanted {want:?}, got {e:?}");
    }
}

#[test]
fn a_complaint_about_a_node_says_which_line_it_is_on() {
    // The line number is the one thing a reader can grep: a name the parser
    // invented (`print_1`) or a clone's (`ys/out`) is not in the file. So the
    // number is taken from the source itself here rather than written down, and
    // the shapes that renumber are the ones worth holding: a body (its lines are
    // the file's, not the body's), a clone (one body, many copies), a clone
    // inside a clone, and a `match` arm (one def per variant).
    let div =
        "def half(x: Int) -> (out: Int) {\n  zero = lit(value: 0)\n  out = div(a: x, b: zero)\n}\n";
    let direct = format!("{div}n = lit(value: 8)\nr = half(x: n)\nprint(value: r)\n");
    let container =
        format!("{div}xs = lit(value: [8, 4])\nys = map(f: half, xs: xs)\nprint(value: ys)\n");
    let nested = "def inner(x: Int) -> (out: Int) {\n  zero = lit(value: 0)\n  out = div(a: x, b: zero)\n}\n\
                  def outer(xs: List<Int>) -> (out: List<Int>) {\n  out = map(f: inner, xs: xs)\n}\n\
                  groups = lit(value: [[1, 2]])\nys = map(f: outer, xs: groups)\nprint(value: ys)\n";

    // What the run says about a node, and the line the node is written on: the
    // line is looked up in the source, because writing it down would test the
    // test rather than the tool.
    struct Case<'a> {
        what: &'a str,
        src: &'a str,
        wants: &'a [(&'a str, &'a str)],
    }
    let cases = [
        Case {
            what: "a body, called",
            src: &direct,
            wants: &[("out = div", "out")],
        },
        Case {
            what: "a body, copied by a container",
            src: &container,
            wants: &[("ys = map", "ys"), ("out = div", "ys/out")],
        },
        Case {
            what: "a body, copied by a container inside a container",
            src: nested,
            wants: &[
                ("ys = map", "ys"),
                ("out = map", "ys/out"),
                ("out = div", "out/out"),
            ],
        },
    ];
    for Case { what, src, wants } in cases {
        let g = build(src);
        let e = exec::run(&g, false).expect_err(what);
        for (marker, node) in wants {
            let line = src
                .lines()
                .position(|l| l.contains(marker))
                .unwrap_or_else(|| panic!("{what}: no line holds {marker:?}"))
                + 1;
            let want = format!("`{node}` (line {line})");
            assert!(e.contains(&want), "{what}: wanted {want:?} in {e}");
        }
    }

    // The entry is given from outside, but the shape it has to have is written
    // in the file: a refusal names the declaration's line, like any other.
    let entry = "struct Buyer {\n  name: Text\n}\nstruct Purchase {\n  sku: Text\n  buyer: Buyer\n}\n\
                 input purchase: Purchase\nprint(value: purchase)\n";
    let g = build(entry);
    let mut given = BTreeMap::new();
    given.insert(
        "purchase".to_string(),
        score_core::journal::value_text("{\"sku\":\"a\",\"buyer\":{}}").expect("a value"),
    );
    let e = exec::run_with(&g, false, &given).expect_err("must be refused");
    let input_line = entry
        .lines()
        .position(|l| l.starts_with("input purchase"))
        .expect("the entry line")
        + 1;
    let want = format!("`purchase` (line {input_line}): `purchase.buyer.name` is missing");
    assert!(e.contains(&want), "wanted {want:?} in {e}");
}

#[test]
fn a_run_is_given_its_entry_and_nothing_else_will_do() {
    // A program declares one entry, of a declared type; a run that does not
    // supply it is refused rather than run on a guess.
    let g = build(include_str!("../../../examples/entry.score"));
    let e = exec::run(&g, false).expect_err("must be refused");
    assert!(
        e.contains("`budget` (line 4): is this program's input"),
        "{e}"
    );

    let mut inputs = BTreeMap::new();
    inputs.insert("budget".to_string(), Value::Int(2));
    let run = exec::run_with(&g, false, &inputs).expect("run");
    assert_eq!(
        run.values.get(&("over".to_string(), "out".to_string())),
        Some(&Value::Bool(true))
    );

    // The declared type is checked: a Text is not a budget.
    let mut wrong = BTreeMap::new();
    wrong.insert("budget".to_string(), Value::Text("2".to_string()));
    let e = exec::run_with(&g, false, &wrong).expect_err("must be refused");
    assert!(e.contains("is Int here, and this run gives it Text"), "{e}");

    // One entry: a second declaration is refused, and so is a name that is
    // not the program's entry.
    let e =
        parser::parse("input a: Int\ninput b: Int\nprint(value: a)\n").expect_err("two entries");
    assert!(e.contains("already declares an input"), "{e}");
    let mut stray = BTreeMap::new();
    stray.insert("budget".to_string(), Value::Int(1));
    stray.insert("other".to_string(), Value::Int(1));
    let e = exec::run_with(&g, false, &stray).expect_err("no such input");
    assert!(e.contains("has no input `other`"), "{e}");

    // It is not a step, so a body cannot declare one, and the value is never
    // an argument: `input` reached as an operator is a mistake.
    let e = parser::parse(
        "input n: Int\ndef f(x: Int) -> (out: Int) {\n  input m: Int\n  out = x\n}\n",
    )
    .expect_err("a body has no entry of its own");
    assert!(e.contains("cannot declare an `input`"), "{e}");
}

#[test]
fn a_roll_that_already_happened_is_not_rolled_again() {
    // `rand` is an effect, so two fresh runs may differ — but the journal
    // records the value that came out, and a resumed run replays it. Without
    // that, a resume would not continue the run a crash interrupted: it would
    // be a different run wearing its journal.
    let g = build("r = rand(sides: 1000000)\np = print(value: r)\n");
    let full = exec::run(&g, false).expect("run");
    let rolled = full
        .values
        .get(&("r".to_string(), "out".to_string()))
        .cloned();
    assert!(
        matches!(rolled, Some(Value::Int(n)) if (1..=1_000_000).contains(&n)),
        "{rolled:?}"
    );

    let text = score_core::journal::write(g.fingerprint(), &full.entries);
    let back = score_core::journal::read(&text).expect("read");
    let cut = back
        .fired()
        .iter()
        .find(|e| e.node == "r")
        .expect("the roll is in the journal")
        .seq;

    let upto: Vec<exec::Entry> = back
        .fired()
        .iter()
        .filter(|e| e.seq <= cut)
        .cloned()
        .collect();

    let again = exec::resume(&g, false, &upto, &BTreeMap::new(), cut).expect("resume");
    assert!(
        !again.entries.iter().any(|e| e.node == "r"),
        "the roll is read back, not rolled again"
    );
    assert!(
        again.entries.iter().any(|e| e.node == "p"),
        "the recorded roll still reaches the node that wanted it"
    );
    assert_eq!(
        again.values.get(&("r".to_string(), "out".to_string())),
        rolled.as_ref()
    );
}

#[test]
fn a_journal_cut_mid_ring_is_finished_by_the_resume() {
    let g = build(include_str!("../../../examples/ring.score"));
    let full = exec::run(&g, false).expect("run");
    let text = score_core::journal::write(g.fingerprint(), &full.entries);
    let back = score_core::journal::read(&text).expect("read");
    let final_acc = full
        .values
        .get(&("acc".to_string(), "out".to_string()))
        .cloned();

    // Stop the journal in the middle of the ring, as a crash would.
    let cut = 4;
    let upto: Vec<exec::Entry> = back
        .fired()
        .iter()
        .filter(|e| e.seq <= cut)
        .cloned()
        .collect();

    let again = exec::resume(&g, false, &upto, &BTreeMap::new(), cut).expect("resume");

    // `acc` has an arrival it never took — the journal stops between the
    // producer and it — so the resume keeps turning the ring where it stopped.
    assert!(again.entries.iter().any(|e| e.node == "acc"));
    assert_eq!(
        again.values.get(&("acc".to_string(), "out".to_string())),
        final_acc.as_ref()
    );
}

#[test]
fn a_complete_journal_does_not_turn_the_ring_again() {
    let g = build(include_str!("../../../examples/ring.score"));
    let full = exec::run(&g, false).expect("run");
    let text = score_core::journal::write(g.fingerprint(), &full.entries);
    let back = score_core::journal::read(&text).expect("read");

    // Nothing was left half-delivered, so the state is the state: no node runs.
    let again = exec::resume(
        &g,
        false,
        &back.fired(),
        &BTreeMap::new(),
        back.fired().len(),
    )
    .expect("resume");
    assert!(again.entries.is_empty(), "{:?}", again.entries);
}

#[test]
fn a_value_can_be_written_out() {
    // Data has to be writable in the program: a policy that can only get its
    // lists from `--in` is not a program, it is half of one.
    let g = build(include_str!("../../../examples/literal_value.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("s".to_string(), "out".to_string())),
        Some(&Value::Int(6))
    );
    assert_eq!(
        run.values.get(&("grown".to_string(), "out".to_string())),
        Some(&Value::List(vec![Value::Text("a".to_string())])),
        "an empty list grows by push"
    );

    // The type is the elements', not `Any`, so a port that wants texts refuses
    // a list of numbers while the program is read.
    let e = parser::parse(
        "def total(xs: List<Int>) -> (out: Int) {\n  out = sum(xs: xs)\n}\nn = lit(value: [\"a\"])\nr = total(xs: n)\n",
    )
    .expect_err("a list of text is not a list of int");
    assert_eq!(e, "line 5: `total.xs` wants List<Int>, got List<Text>");

    // Nesting is the only structure a literal can have: a name inside a list
    // would be a reference, and references are what edges are for.
    let e = parser::parse("n = lit(value: 1)\nxs = lit(value: [1, n])\n").expect_err("a name");
    assert!(
        e.contains("`n` is not a value here: a name is not a literal"),
        "{e}"
    );
    let e = parser::parse("xs = lit(value: [1, 2)\n").expect_err("unclosed");
    assert!(e.contains("expected `,` or `]` in a list"), "{e}");

    // And a const may hold one.
    let g = build("const K = [10, 20]\nxs = lit(value: K)\ns = sum(xs: xs)\nprint(value: s)\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("s".to_string(), "out".to_string())),
        Some(&Value::Int(30))
    );
}

#[test]
fn a_comparison_in_an_argument_says_where_conditions_go() {
    // `when: n > 1` is the shape everyone writes first. There are no
    // expressions in an argument, and a condition is not an argument anyway —
    // it goes on the edge, so the answer says that rather than "expected `,`".
    // `when` is gone: the argument name is refused before its value is read.
    let e = parser::parse("n = lit(value: 4)\nm = add(a: n, b: 2, when: n > 1)\n")
        .expect_err("`when` no longer exists");
    assert!(
        e.starts_with("line 2: `when` is gone: gate the edge that feeds the node instead"),
        "{e}"
    );

    let e = parser::parse("n = lit(value: 4)\nm = add(a: n > 1, b: 2)\n")
        .expect_err("a comparison in a port");
    assert_eq!(
        e,
        "line 2: an argument is a name or a literal, not a comparison: a condition is written on the edge (`x -[out > 1]-> y`)"
    );

    // The guard's own side is already a comparison, so it still parses.
    let g = build("n = lit(value: 4)\nn -[out > 1]-> print\nn -[*]-> print\n");
    assert!(exec::run(&g, false).is_ok());
}

#[test]
fn a_record_can_be_written_out() {
    // The same door as a list: a field's value is a literal, so records and
    // lists nest without a second grammar.
    let g = build(
        "order = lit(value: {sku: \"a\", qty: 3})\nsku = get(r: order, key: \"sku\")\nprint(value: sku)\nd = del(r: order, key: \"qty\")\nprint(value: d)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("sku".to_string(), "out".to_string())),
        Some(&Value::Text("a".to_string()))
    );
    assert_eq!(
        run.values.get(&("d".to_string(), "out".to_string())),
        Some(&Value::Record(BTreeMap::from([(
            "sku".to_string(),
            Value::Text("a".to_string()),
        )])))
    );

    // Nested, and empty.
    let g = build(
        "r = lit(value: {lines: [{qty: 1}], note: \"ok\"})\nprint(value: r)\ne = lit(value: {})\nprint(value: e)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("e".to_string(), "out".to_string())),
        Some(&Value::Record(BTreeMap::new()))
    );

    // A mistake in each direction, in the voice the rest of the reader uses.
    let e = parser::parse("r = lit(value: {a: 1, a: 2})\n").expect_err("one field twice");
    assert_eq!(e, "line 1: `a` is given twice in one record");
    let e = parser::parse("r = lit(value: {a 1})\n").expect_err("no colon");
    assert_eq!(e, "line 1: `a` needs `: <value>` in a record");
    let e = parser::parse("r = lit(value: {a: 1)\n").expect_err("unclosed");
    assert!(e.contains("expected `,` or `}` in a record"), "{e}");
    let e = parser::parse("r = lit(value: {a: n})\n").expect_err("a name");
    assert!(
        e.contains("`n` is not a value here: a name is not a literal"),
        "{e}"
    );

    // A record's type is `Record`, so a port that wants an Int refuses it.
    let e = parser::parse(
        "def twice(x: Int) -> (out: Int) {\n  out = mul(a: x, b: 2)\n}\nr = lit(value: {a: 1})\nt = twice(x: r)\n",
    )
    .expect_err("a record is not an int");
    assert_eq!(e, "line 5: `twice.x` wants Int, got Record");
}

#[test]
fn a_run_says_what_it_left_waiting() {
    // A run ends when nothing fires, so a program that printed nothing is not
    // an error — but what each node is still holding is the reason, and the
    // difference between "short of a batch" and "one side never came".
    let g = build(
        "a1 = lit(value: 1)\na2 = lit(value: 2)\nc = collect(n: 5)\na1 -> c<x|>\na2 -> c<x|>\nprint(value: c)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.waiting,
        vec![("c".to_string(), "`collect` has 2 of 5".to_string())]
    );
    assert!(
        run.order.len() == 2 && run.skipped.len() == 2,
        "nothing printed"
    );

    let g = build(include_str!("../../../examples/batch.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.waiting,
        vec![("batch".to_string(), "`collect` has 1 of 2".to_string())],
        "the fifth value waits for a partner"
    );

    let g = build(
        "one = lit(value: 1)\ntwo = lit(value: 2)\nz = zip()\none -[out > 0]-> z<a|>\none -[*]-> print\ntwo -[out > 100]-> z<b|>\ntwo -[*]-> print\nprint(value: z)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.waiting,
        vec![("z".to_string(), "waiting on `b`".to_string())]
    );

    // An arm a branch did not take holds nothing, so it is skipped, not waiting.
    let g = build(include_str!("../../../examples/branch.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(run.skipped.len(), 1);
    assert!(run.waiting.is_empty(), "{:?}", run.waiting);
}

#[test]
fn a_declaration_is_read_before_the_lines_that_use_it() {
    // Every def header in the file is read before a line is walked, and a body
    // that a line needs cloned is built once the file has been read. So a call,
    // a `map` body and a `match` arm may all name a def written below them —
    // ordering is about values, not about declarations.
    let g = build(
        "n = lit(value: 3)\nm = double(x: n)\nprint(value: m)\n\ndef double(x: Int) -> (result: Int) {\n  result = add(a: x, b: x)\n}\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("m".to_string(), "result".to_string())),
        Some(&Value::Int(6))
    );

    // A body calling a def written below it: a body's frame carries the defs
    // that were above it when it was read, so "is this an operator" has to be
    // asked of the program rather than of the frame.
    let g = build(
        "def outer(n: Int) -> (out: Int) {\n  m = inner(x: n)\n  out = add(a: m, b: 1)\n}\ndef inner(x: Int) -> (out: Int) {\n  out = mul(a: x, b: 2)\n}\nr = outer(n: 4)\nprint(value: r)\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::Int(9))
    );

    // A `map` body below the line that names it, with a parameter the call site
    // gives — the arity and the extras come from the header, which is why this
    // can be checked before the body exists.
    let g = build(
        "xs = range(n: 3)\nk = lit(value: 10)\nys = map(xs: xs, f: plus, k: k)\nprint(value: ys)\n\ndef plus(x: Int, k: Int) -> (out: Int) {\n  out = add(a: x, b: k)\n}\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("ys".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Int(10),
            Value::Int(11),
            Value::Int(12)
        ]))
    );

    // The same inside a body: the clone belongs to that body's graph.
    let g = build(
        "def outer(xs: List<Int>) -> (out: List<Int>) {\n  inner = map(xs: xs, f: dbl)\n  out = id(v: inner)\n}\nxs = range(n: 3)\nr = outer(xs: xs)\nprint(value: r)\n\ndef dbl(x: Int) -> (out: Int) {\n  out = mul(a: x, b: 2)\n}\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Int(0),
            Value::Int(2),
            Value::Int(4)
        ]))
    );

    // A struct and a sum may be written below the value built from one.
    let g = build("n = lit(value: 1)\na = A(v: n)\nprint(value: a)\n\nenum S { A { v: Int } }\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("a".to_string(), "A".to_string())),
        Some(&Value::Variant {
            tag: "A".to_string(),
            fields: BTreeMap::from([("v".to_string(), Value::Int(1))]),
        })
    );
    let g =
        build("n = lit(value: \"ada\")\np = P(n: n)\nprint(value: p)\n\nstruct P { n: Text }\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("p".to_string(), "out".to_string())),
        Some(&Value::Record(BTreeMap::from([(
            "n".to_string(),
            Value::Text("ada".to_string())
        )])))
    );

    // A value still has to exist before the step that reads it: that is the one
    // ordering rule left, and it says so — which line the value is on, rather
    // than that the name does not exist.
    let e = parser::parse("m = double(x: n)\nn = lit(value: 3)\n\ndef double(x: Int) -> (result: Int) {\n  result = add(a: x, b: x)\n}\n")
        .expect_err("the input is not built yet");
    assert_eq!(
        e,
        "line 1: `n` is a step on line 2, and a step's value is read after it fires: the line that reads it goes below it"
    );

    // The same for a `const`, which is a value like any other.
    let e = parser::parse("def f(x: Int) -> (out: Int) {\n  out = add(a: x, b: K)\n}\nn = lit(value: 3)\nr = f(x: n)\nconst K = 5\n")
        .expect_err("the const is below");
    assert_eq!(
        e,
        "line 2: `K` is a const on line 6, and a const has to be written above the line that reads it"
    );

    // A struct built inside a body takes its fields from parameters, whose
    // types are the def's declaration and not an entry in the operator table.
    let g = build(
        "struct P { n: Text, a: Int }\ndef make(name: Text) -> (out: P) {\n  num = lit(value: 7)\n  out = P(n: name, a: num)\n}\nr = make(name: \"ada\")\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("r".to_string(), "out".to_string())),
        Some(&Value::Record(BTreeMap::from([
            ("a".to_string(), Value::Int(7)),
            ("n".to_string(), Value::Text("ada".to_string())),
        ])))
    );

    // A def whose header does not read: the call site is a name like any other
    // now (score does not refuse names), so the failure is the header's own, at
    // the line that failed.
    let e = parser::parse(
        "n = lit(value: 1)\nm = foo(x: n)\n\ndef foo(x Int) {\n  out = id(v: x)\n}\n",
    )
    .expect_err("a header that does not read");
    assert_eq!(e, "line 4: `def foo`: `x` needs `: Type`");

    // A name nothing declares is a step like any other — read, not refused. What
    // answers it is the run's table, and the table is not here.
    let g = parser::parse("n = lit(value: 1)\nm = nosuch(x: n)\n").expect("a name is a name");
    let e = exec::run(&g, false).expect_err("std has no `nosuch`");
    assert!(e.contains("`m` (line 2)"), "{e}");
    assert!(e.contains("no method `nosuch`"), "{e}");
    let e = parser::parse("xs = range(n: 2)\nys = map(xs: xs, f: nosuch)\n").expect_err("a typo");
    assert_eq!(e, "line 2: `map` needs a def as `f`; `nosuch` is not one");

    // A def used where a value goes is a different mistake, and says how to
    // make a value out of it.
    let g = parser::parse("n = lit(value: 1)\nprint(value: dbl)\n\ndef dbl(x: Int) -> (out: Int) {\n  out = mul(a: x, b: 2)\n}\n")
        .expect("parse");
    let e = validate::validate(&g).expect_err("a def is not a value");
    assert_eq!(
        e,
        "line 2: `dbl` is a def, and a def is not a value — call it (`x = dbl(…)`) and pass `x`"
    );

    // And two declarations of one name are still refused by the second line.
    let e = parser::parse("def a() -> (out: Int) {\n  out = lit(value: 1)\n}\ndef a() -> (out: Int) {\n  out = lit(value: 2)\n}\n")
        .expect_err("declared twice");
    assert_eq!(e, "line 4: `def a` is declared twice");
}

#[test]
fn a_resume_keeps_the_arrivals_a_batch_had_not_taken_yet() {
    // The journal records firings, not the queue. Values are put back by
    // replaying the deliveries that carried them, so a batch that was still
    // owed its next two arrivals still gets them — a resume that only put
    // values on slots lost them and reported success.
    let g = build(include_str!("../../../examples/batch.score"));
    let full = exec::run(&g, false).expect("run");
    let text = score_core::journal::write(g.fingerprint(), &full.entries);
    let back = score_core::journal::read(&text).expect("read");
    let after_first = full
        .entries
        .iter()
        // The step that prints the first batch, found by what it is rather than
        // by the name it was given: unnamed steps are numbered, and a test that
        // hard-codes the number breaks when the numbering changes.
        .find(|e| e.op == "print")
        .expect("the first batch was printed")
        .seq;
    let upto: Vec<exec::Entry> = back
        .fired()
        .iter()
        .filter(|e| e.seq <= after_first)
        .cloned()
        .collect();

    let again = exec::resume(&g, false, &upto, &BTreeMap::new(), after_first).expect("resume");
    let batches: Vec<Value> = again
        .entries
        .iter()
        .filter(|e| e.node == "batch")
        .map(|e| e.value.clone())
        .collect();
    assert_eq!(
        batches,
        vec![Value::List(vec![Value::Int(3), Value::Int(4)])],
        "the batch that was still owed"
    );
}

#[test]
fn attributes_are_tags_on_declarations_and_nodes() {
    let g = build(include_str!("../../../examples/attrs.score"));
    assert_eq!(
        g.decl_attrs.get("double").and_then(|a| a.get("doc")),
        Some(&Some("把参数加倍".to_string()))
    );
    assert_eq!(
        g.node_attrs.get("n").and_then(|a| a.get("tag")),
        Some(&Some("seed".to_string()))
    );
    let run = exec::run(&g, false).expect("run");
    assert!(run.entries.iter().any(|e| e.node == "double_1"));
}

#[test]
fn an_unknown_attribute_is_rejected() {
    let e = parser::parse("@log(off)\nn = lit(value: 1)\n").expect_err("parse");
    assert!(e.contains("unknown attribute `@log`"), "{e}");
}

#[test]
fn enums_and_structs_build_tagged_values() {
    let g = build(include_str!("../../../examples/enum.score"));
    let run = exec::run(&g, false).expect("run");
    match run.values.get(&("c".to_string(), "Circle".to_string())) {
        Some(Value::Variant { tag, fields }) => {
            assert_eq!(tag, "Circle");
            assert_eq!(fields.get("r"), Some(&Value::Int(3)));
        }
        other => panic!("expected a Circle, got {other:?}"),
    }
    match run.values.get(&("p".to_string(), "out".to_string())) {
        Some(Value::Record(fields)) => {
            assert_eq!(fields.get("age"), Some(&Value::Int(36)));
        }
        other => panic!("expected a record, got {other:?}"),
    }
}

#[test]
fn a_variant_survives_the_journal() {
    let g = build(include_str!("../../../examples/enum.score"));
    let run = exec::run(&g, false).expect("run");
    let text = score_core::journal::write(g.fingerprint(), &run.entries);
    let back = score_core::journal::read(&text).expect("read");
    let c = back
        .fired()
        .iter()
        .find(|e| e.node == "c")
        .map(|e| e.value.clone());
    match c {
        Some(Value::Variant { tag, fields }) => {
            assert_eq!(tag, "Circle");
            assert_eq!(fields.get("r"), Some(&Value::Int(3)));
        }
        other => panic!("expected a Circle, got {other:?}"),
    }
}

#[test]
fn records_hold_named_fields() {
    let g = build(include_str!("../../../examples/record.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("who".to_string(), "out".to_string())),
        Some(&Value::Text("ada".to_string()))
    );
    assert_eq!(
        run.values.get(&("age".to_string(), "out".to_string())),
        Some(&Value::Int(36))
    );
}

#[test]
fn a_record_survives_the_journal() {
    let g = build(include_str!("../../../examples/record.score"));
    let run = exec::run(&g, false).expect("run");
    let text = score_core::journal::write(g.fingerprint(), &run.entries);
    let back = score_core::journal::read(&text).expect("read");
    let r = back
        .fired()
        .iter()
        .find(|e| e.node == "r")
        .map(|e| e.value.clone());
    match r {
        Some(Value::Record(fields)) => {
            assert_eq!(fields.get("age"), Some(&Value::Int(36)));
            assert_eq!(fields.get("name"), Some(&Value::Text("ada".to_string())));
        }
        other => panic!("expected a record, got {other:?}"),
    }
}

#[test]
fn a_chain_can_enter_a_def() {
    let g = build(include_str!("../../../examples/chain_def.score"));
    let run = exec::run(&g, false).expect("run");
    let got = run
        .entries
        .iter()
        .find(|e| e.node == "double_1")
        .map(|e| e.value.clone());
    assert_eq!(got, Some(Value::Int(42)));
}

#[test]
fn filter_and_predicates_run_a_def() {
    let g = build(include_str!("../../../examples/filter.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("ys".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Int(3),
            Value::Int(4),
            Value::Int(5)
        ]))
    );
    assert_eq!(
        run.values.get(&("some".to_string(), "out".to_string())),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        run.values.get(&("every".to_string(), "out".to_string())),
        Some(&Value::Bool(false))
    );
}

#[test]
fn select_picks_one_of_two_values() {
    let g = build(include_str!("../../../examples/select.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("msg".to_string(), "out".to_string())),
        Some(&Value::Text("heal".to_string()))
    );
}

#[test]
fn arithmetic_and_comparison_nodes() {
    let g = build(include_str!("../../../examples/math.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("quo".to_string(), "out".to_string())),
        Some(&Value::Int(17))
    );
    assert_eq!(
        run.values.get(&("small".to_string(), "out".to_string())),
        Some(&Value::Bool(true))
    );
}

#[test]
fn division_by_zero_is_an_error() {
    let g = build("a = lit(value: 1)\nb = lit(value: 0)\nq = div(a: a, b: b)\n");
    let e = exec::run(&g, false).expect_err("must fail");
    assert_eq!(e, "`q` (line 3): `div` by zero: 1 / 0");
}

#[test]
fn a_container_binds_the_bodys_extra_parameters() {
    let g = build(include_str!("../../../examples/capture.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("big".to_string(), "out".to_string())),
        Some(&Value::List(vec![Value::Int(3), Value::Int(4)]))
    );
    assert_eq!(
        run.values.get(&("moved".to_string(), "out".to_string())),
        Some(&Value::List((2..7).map(Value::Int).collect::<Vec<_>>()))
    );
}

/// A body is a template handed to a use site, not a mode. `is_big` leaves a
/// `Bool`, so `map` over it is a list of Bools while `filter` over the same body
/// still hands back the elements. If the mode were a property of the subgraph
/// this program could not be written, and the two output types could not differ.
#[test]
fn one_body_serves_two_container_modes() {
    let g = build(
        "def is_big(x: Int) -> (out: Bool) {\n  lim = lit(value: 2)\n  out = gt(a: x, b: lim)\n}\n\
         xs = range(n: 5)\nmask = map(f: is_big, xs: xs)\nkept = filter(f: is_big, xs: xs)\n",
    );
    let at = |name: &str| g.node_tys.get(name).map(|t| t.name());
    assert_eq!(at("mask"), Some("List<Bool>".to_string()));
    assert_eq!(at("kept"), Some("List<Int>".to_string()));

    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("mask".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(true),
            Value::Bool(true),
        ]))
    );
    assert_eq!(
        run.values.get(&("kept".to_string(), "out".to_string())),
        Some(&Value::List(vec![Value::Int(3), Value::Int(4)]))
    );
}

/// The facts about a container's body live in one table (score ADR-0011), so a
/// container cannot be one thing in the parser and another in the checker. The
/// variable a body leaves has to be one the signature mentions — otherwise the
/// type it stands for never binds and every call quietly answers `Dyn`.
#[test]
fn a_container_states_its_body_once() {
    fn vars(t: &Ty, seen: &mut Vec<String>) {
        match t {
            Ty::Var(v) => seen.push(v.clone()),
            Ty::List(i) => vars(i, seen),
            Ty::Union(ms) => ms.iter().for_each(|m| vars(m, seen)),
            _ => {}
        }
    }
    let names = score_core::ops::container_names();
    assert!(names.len() >= 7, "the containers went missing: {names:?}");
    for name in names {
        let sig = score_core::ops::signature(name).expect("a container has a row in the table");
        let leaves = score_core::ops::body_type(name).expect("a container states its body");
        let mut ports: Vec<String> = Vec::new();
        for (_, t) in sig.ins.iter().chain(sig.outs.iter()) {
            vars(t, &mut ports);
        }
        let mut wanted: Vec<String> = Vec::new();
        vars(&leaves, &mut wanted);
        for v in wanted {
            assert!(
                ports.contains(&v),
                "`{name}` leaves `{v}`, and no port of its signature mentions it"
            );
        }
    }
    // `fold`'s body is handed the accumulator as well as the element; the rest
    // are handed one value each.
    assert_eq!(score_core::ops::container("fold").map(|c| c.arity), Some(2));
    assert_eq!(score_core::ops::container("map").map(|c| c.arity), Some(1));
    // `zip` and `collect` change when a node is ready instead of running a body.
    assert!(score_core::ops::container("zip").is_none());
}

#[test]
fn sort_and_reverse_order_a_list() {
    let g = build(include_str!("../../../examples/order.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("back".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Int(4),
            Value::Int(3),
            Value::Int(2),
            Value::Int(1),
            Value::Int(0)
        ]))
    );
    assert_eq!(
        run.values.get(&("sorted".to_string(), "out".to_string())),
        Some(&Value::List((0..5).map(Value::Int).collect::<Vec<_>>()))
    );
}

#[test]
fn take_and_drop_cut_both_ends() {
    let g = build(include_str!("../../../examples/slice.score"));
    let run = exec::run(&g, false).expect("run");
    let head = run.values.get(&("head".to_string(), "out".to_string()));
    assert_eq!(head, Some(&Value::List(vec![Value::Int(0), Value::Int(1)])));
    let tail = run.values.get(&("tail".to_string(), "out".to_string()));
    assert_eq!(tail, Some(&Value::List(vec![Value::Int(4), Value::Int(5)])));

    // Past either end the list is simply shorter, not an error.
    let g = build("xs = range(n: 3)\na = take(xs: xs, n: 9)\nb = drop(xs: xs, n: 9)\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("a".to_string(), "out".to_string())),
        Some(&Value::List((0..3).map(Value::Int).collect::<Vec<_>>()))
    );
    assert_eq!(
        run.values.get(&("b".to_string(), "out".to_string())),
        Some(&Value::List(vec![]))
    );

    // A count below zero is a typo, and it used to be answered in silence:
    // `take(-1)` gave an empty list and `drop(-1)` gave the whole one.
    for op in ["take", "drop"] {
        let g = build(&format!("xs = range(n: 3)\na = {op}(xs: xs, n: -1)\n"));
        let e = match exec::run(&g, false) {
            Ok(_) => panic!("`{op}` with a negative count must fail"),
            Err(e) => e,
        };
        assert_eq!(
            e,
            format!("`a` (line 2): `{op}` wants a count that is not negative")
        );
    }
}

#[test]
fn rand_is_bounded_by_its_sides() {
    let g = build(include_str!("../../../examples/roll.score"));
    let run = exec::run(&g, false).expect("run");
    match run.values.get(&("s".to_string(), "out".to_string())) {
        Some(Value::Int(n)) => assert!((3..=60).contains(n), "{n}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_ring_turns_while_its_condition_holds() {
    let g = build(include_str!("../../../examples/ring.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("acc".to_string(), "out".to_string())),
        Some(&Value::Int(5))
    );
    assert_eq!(run.order.iter().filter(|n| *n == "acc").count(), 5);
}

#[test]
fn a_port_takes_several_producers_and_fires_once_per_arrival() {
    // Two producers, one input port: merge. Each arrival is its own turn.
    let g = build("a = lit(value: \"x\")\nb = lit(value: \"y\")\nc = upper()\na -> c\nb -> c\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(run.order.iter().filter(|n| *n == "c").count(), 2);
}

#[test]
fn mutually_exclusive_arms_into_one_port_fire_once() {
    let g = build(
        "n = lit(value: 5)\np = add(b: n)\nq = add(b: n)\nr = add(b: n)\nn -[out >= 5]-> p<a|>\nn -[*]-> q<a|>\np -> r<a|>\nq -> r<a|>\n",
    );
    let run = exec::run(&g, false).expect("run");
    assert_eq!(run.order.iter().filter(|n| *n == "r").count(), 1);
}

#[test]
fn the_budget_syntax_is_gone() {
    let src = "zero = lit(value: 0)\none = lit(value: 1)\nacc = add(b: one)\nzero -> acc<a|>\nacc -[budget: 5]-> acc<a|>\n";
    let e = parser::parse(src).expect_err("must fail");
    assert!(e.contains("is gone"), "{e}");
}

#[test]
fn a_ring_without_a_condition_is_rejected() {
    let src = "zero = lit(value: 0)\none = lit(value: 1)\nacc = add(b: one)\nzero -> acc<a|>\nacc -> acc<a|>\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(e.contains("closes a ring"), "{e}");
}

#[test]
fn map_runs_a_def_per_element() {
    let g = build(include_str!("../../../examples/containers.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("ys".to_string(), "out".to_string())),
        Some(&Value::List((1..=5).map(Value::Int).collect::<Vec<_>>()))
    );
    assert_eq!(
        run.values.get(&("total".to_string(), "out".to_string())),
        Some(&Value::Int(15))
    );
}

#[test]
fn map_needs_a_def_of_the_right_arity() {
    let src = "def inc(x: Int) -> (result) {\n  result = add(a: x, b: 1)\n}\nxs = range(n: 2)\nys = fold(f: inc, acc: 0, xs: xs)\n";
    let e = parser::parse(src).expect_err("must fail");
    assert!(e.contains("2 parameter"), "{e}");
}

#[test]
fn lists_flow_through_operators() {
    let g = build(include_str!("../../../examples/list.score"));
    let run = exec::run(&g, false).expect("run");
    let xs = run.values.get(&("xs".to_string(), "out".to_string()));
    assert_eq!(
        xs,
        Some(&Value::List(vec![
            Value::Int(0),
            Value::Int(1),
            Value::Int(2),
            Value::Int(3),
            Value::Int(4)
        ]))
    );
    assert_eq!(
        run.values.get(&("total".to_string(), "out".to_string())),
        Some(&Value::Int(10))
    );
    assert_eq!(
        run.values.get(&("text".to_string(), "out".to_string())),
        Some(&Value::Text("0-1-2-3-4".to_string()))
    );
}

#[test]
fn a_list_survives_the_journal() {
    let g = build(include_str!("../../../examples/list.score"));
    let run = exec::run(&g, false).expect("run");
    let text = score_core::journal::write(g.fingerprint(), &run.entries);
    let back = score_core::journal::read(&text).expect("read");
    let xs = back
        .fired()
        .iter()
        .find(|e| e.node == "xs")
        .map(|e| e.value.clone());
    assert_eq!(
        xs,
        Some(Value::List((0..5).map(Value::Int).collect::<Vec<_>>()))
    );
}

#[test]
fn journal_round_trips() {
    let g = build(include_str!("../../../examples/sum.score"));
    let run = exec::run(&g, false).expect("run");
    let text = score_core::journal::write(g.fingerprint(), &run.entries);
    let back = score_core::journal::read(&text).expect("read");
    assert_eq!(back.graph, Some(g.fingerprint()));
    assert_eq!(back.fired().len(), run.entries.len());
    assert_eq!(back.fired()[2].value, Value::Int(5));
    assert_eq!(back.fired()[2].node, "total");
}

#[test]
fn fingerprint_ignores_layout_but_not_content() {
    let a = parser::parse("s = lit(value: 1)\ns -> add<a|out>(b: 2)\n").expect("a");
    let b = parser::parse("s = lit(value: 1)\ns\n -> add<a|out>(b: 2)\n").expect("b");
    assert_eq!(a.fingerprint(), b.fingerprint());
    let c = parser::parse("s = lit(value: 2)\ns -> add<a|out>(b: 2)\n").expect("c");
    assert_ne!(a.fingerprint(), c.fingerprint());
}

#[test]
fn resume_finishes_where_the_journal_stopped() {
    let g = build(include_str!("../../../examples/sum.score"));
    let first = exec::run(&g, false).expect("run");
    let mut seed: std::collections::BTreeMap<(String, String), Value> =
        std::collections::BTreeMap::new();
    for e in &first.entries[..3] {
        seed.insert((e.node.clone(), e.port.clone()), e.value.clone());
    }
    let again = exec::run_from(&g, false, &seed, 3).expect("resume");
    assert_eq!(again.entries.len(), 1);
    assert_eq!(again.entries[0].node, "print_1");
    assert_eq!(again.entries[0].seq, 4);
    assert_eq!(
        again.values.get(&("total".to_string(), "out".to_string())),
        Some(&Value::Int(5))
    );
}

#[test]
fn resume_rejects_a_value_the_graph_no_longer_has() {
    let g = build(include_str!("../../../examples/sum.score"));
    let mut seed: std::collections::BTreeMap<(String, String), Value> =
        std::collections::BTreeMap::new();
    seed.insert(("ghost".to_string(), "out".to_string()), Value::Int(1));
    let e = exec::run_from(&g, false, &seed, 0).expect_err("must fail");
    assert!(e.contains("ghost"), "{e}");
}

#[test]
fn journal_has_one_entry_per_firing() {
    let g = build(include_str!("../../../examples/sum.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(run.entries.len(), 4);
    assert_eq!(run.entries[2].seq, 3);
    assert_eq!(run.entries[2].node, "total");
    assert_eq!(run.entries[2].value, Value::Int(5));
}

#[test]
fn two_calls_share_one_body() {
    let src = "def double(x: Int) -> (result) {\n  result = add(a: x, b: x)\n}\na = lit(value: 1)\nb = lit(value: 2)\nm = double(x: a)\nn = double(x: b)\n";
    let g = build(src);
    assert_eq!(g.defs.len(), 1, "a body is kept once, not cloned per site");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("m".to_string(), "result".to_string())),
        Some(&Value::Int(2))
    );
    assert_eq!(
        run.values.get(&("n".to_string(), "result".to_string())),
        Some(&Value::Int(4))
    );
}

#[test]
fn a_def_may_call_itself() {
    let src = "def down(n: Int) -> (out: Int) {\n  less = lit(value: 0)\n  out = down(n: less)\n}\nstart = lit(value: 1)\nr = down(n: start)\n";
    let g = build(src);
    let e = exec::run_limited(
        &g,
        false,
        exec::Limits {
            frames: Some(1000),
            ..exec::Limits::none()
        },
    )
    .expect_err("an endless self-call");
    assert!(e.contains("frames deep"), "{e}");
}

#[test]
fn a_def_call_runs_its_body() {
    let g = build(include_str!("../../../examples/def.score"));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("m".to_string(), "result".to_string())),
        Some(&Value::Int(42))
    );
    assert!(
        g.node("m").map(|n| n.op.as_str()) == Some("double"),
        "a call is one node named after its def"
    );
    assert!(g.defs.contains_key("double"), "the body is kept once");
}

#[test]
fn def_accepts_a_literal_argument() {
    let src = "def double(x: Int) -> (result) {\n  result = add(a: x, b: x)\n}\nm = double(x: 5)\n";
    let g = build(src);
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("m".to_string(), "result".to_string())),
        Some(&Value::Int(10))
    );
}

#[test]
fn def_with_a_missing_argument_is_rejected() {
    let src = "def double(x: Int) -> (result) {\n  result = add(a: x, b: x)\n}\nn = lit(value: 1)\nm = double()\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(e.contains("no source"), "{e}");
}

#[test]
fn both_argument_and_edge_is_rejected() {
    let src = "a = lit(value: 1)\nm = add(a: a, b: 2)\nm -> add<a|out>(a: 3)\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(e.contains("both an argument and an edge"), "{e}");
}

#[test]
fn a_guarded_port_may_have_no_fallback_and_then_the_value_goes_nowhere() {
    // `[*]` is no longer required: a condition that does not hold means the
    // value is not delivered, and that is how a node is skipped. Requiring a
    // fallback forced every gate to invent a sink for the value it was not
    // sending.
    let g = build("n = lit(value: 5)\np = print()\nn -[out > 5]-> p<value|>\n");
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("p".to_string(), "value".to_string())),
        None,
        "5 is not greater than 5, so nothing was delivered"
    );
}

#[test]
fn a_condition_name_is_a_port_or_a_node() {
    // The old rule was "only the ports of the node the arrow leaves". A guard
    // may now read another node — that is how recursion is gated — so what is
    // refused is a name that is neither, and the sentence says both halves.
    let src = "n = lit(value: 5)\np = print()\nn -[value > 5]-> p<value|>\nn -[*]-> p<value|>\n";
    let g = parser::parse(src).expect("parse");
    let e = validate::validate(&g).expect_err("must be invalid");
    assert!(e.contains("neither a port of `n` nor a node"), "{e}");
}

#[test]
fn skipped_counts_the_program_s_own_nodes() {
    // A step on the far side of an edge a guard refused did not fire, and is
    // counted. An arm of a `match` that was not selected did not run either, and
    // is not counted: an arm is a body, and a body's nodes are that body's own
    // graph — the same rule that keeps `validate`'s count out of the bodies. Both
    // halves are here because they are one rule, and the second is the half a
    // reader gets wrong: two arms, one taken, and the report says `0 skipped`.
    let gated = build(
        "n = lit(value: 1)\ng = add(b: 0)\nn -[out > 5]-> g<a|>\ng -[*]-> print<value|>\n\
         n -[*]-> print<value|>\n",
    );
    let run = exec::run_from(&gated, false, &BTreeMap::new(), 0).expect("the gated program runs");
    let mut skipped = run.skipped.clone();
    skipped.sort();
    assert_eq!(
        skipped,
        vec!["g".to_string(), "print_1".to_string()],
        "the guard refused `g`, and the print behind it never saw a value"
    );
    assert!(
        run.order.contains(&"print_2".to_string()),
        "{:?}",
        run.order
    );

    // A branch not taken is not a body of its own: its target is an ordinary
    // node of this graph, so it is counted when it never fires. That is the
    // half a reader gets wrong, and it is what the report says now.
    let matched = build(
        "enum S {\n  A { v: Int }\n  B { v: Int }\n}\n\
         def one(s: S) -> (out: Int) {\n  v = get(r: s, key: \"v\")\n  out = add(a: v, b: 1)\n}\n\
         def two(s: S) -> (out: Int) {\n  v = get(r: s, key: \"v\")\n  out = mul(a: v, b: 2)\n}\n\
         c = A(v: 1)\nmi = one()\nmt = two()\n\
         c -[A |= A]-> mi<s|>\nc -[A |= B]-> mt<s|>\n\
         m = id()\nmi -[*]-> m<v|>\nmt -[*]-> m<v|>\nprint(value: m)\n",
    );
    let run = exec::run_from(&matched, false, &BTreeMap::new(), 0).expect("the dispatch runs");
    assert_eq!(
        run.values.get(&("m".to_string(), "out".to_string())),
        Some(&Value::Int(2)),
        "the arm that was taken ran"
    );
    assert!(
        run.skipped.contains(&"mt".to_string()),
        "the branch not taken is a node of this graph, so it is counted: {:?}",
        run.skipped
    );
}

#[test]
fn division_truncates_towards_zero_the_way_the_readme_says() {
    // The three cases the README writes down, run as a program: `-7 / 3` is
    // `-2`, `-7 % 3` is `-1` and `7 % -3` is `1` — the remainder wears the
    // dividend's sign, which is what a policy that splits money depends on and
    // what a language that rounds down instead would get wrong on negatives.
    let g = build(
        "a = lit(value: -7)\nb = lit(value: 3)\nd = div(a: a, b: b)\n\
         m = mod(a: a, b: b)\nprint(value: d)\nprint(value: m)\n\
         c = lit(value: -3)\ne = lit(value: 7)\nm2 = mod(a: e, b: c)\nprint(value: m2)\n",
    );
    let run = exec::run_from(&g, false, &BTreeMap::new(), 0).expect("it runs");
    let of = |name: &str| {
        run.values
            .get(&(name.to_string(), "out".to_string()))
            .cloned()
    };
    assert_eq!(of("d"), Some(Value::Int(-2)), "-7 / 3");
    assert_eq!(of("m"), Some(Value::Int(-1)), "-7 % 3");
    assert_eq!(of("m2"), Some(Value::Int(1)), "7 % -3");
}

#[test]
fn an_index_outside_the_list_names_the_index_and_the_length() {
    // `at` is the one list operator that takes a position, and a position is the
    // thing a program computes, so it is the one that goes wrong at run time
    // rather than at the reading. Both ends are outside: a list has no last
    // element at `len`, and nothing behind the first one.
    for (index, what) in [(2, "one past the end"), (-1, "behind the start")] {
        let src =
            format!("xs = lit(value: [1, 2])\nx = at(xs: xs, index: {index})\nprint(value: x)\n");
        let g = build(&src);
        let e = exec::run_from(&g, false, &BTreeMap::new(), 0).expect_err(what);
        assert_eq!(
            e,
            format!("`x` (line 2): `at` index {index} is outside a list of 2")
        );
    }
}

#[test]
fn a_guard_the_reading_could_not_see_is_refused_in_the_same_words() {
    // When both sides are known, the reading refuses the guard. When a port is
    // dynamic — here an `Any` out of `get` — the reading cannot tell, and the run
    // answers instead. It used to answer in another language: `cannot apply Gt
    // to Text and Int`, the variant name, while the same mistake read from the
    // file said `` `>` compares Int with Int or Text with Text ``. One mistake
    // gets one sentence, and it speaks the operator the file writes.
    let static_src = "t = lit(value: \"x\")\nt -[out > 5]-> print\nt -[*]-> print<value|>\n";
    let read = parser::parse(static_src).expect("parse");
    let e = validate::validate(&read).expect_err("the reading refuses it");
    assert_eq!(
        e,
        "line 2: `>` compares Int with Int or Text with Text, got Text and Int"
    );

    let hidden = "r = lit(value: {a: \"x\"})\ng = get(r: r, key: \"a\")\n\
                  g -[out > 5]-> print\ng -[*]-> print<value|>\n";
    let g = build(hidden);
    validate::validate(&g).expect("the reading cannot see a `get`'s type, so it passes");
    let e = exec::run_from(&g, false, &BTreeMap::new(), 0).expect_err("the run refuses it");
    assert_eq!(
        e,
        "`g` (line 3): `>` compares Int with Int or Text with Text, got Text and Int"
    );
}

#[test]
fn a_plus_over_two_texts_is_refused_even_when_the_type_was_hidden() {
    // `+` is integer arithmetic; `cat(a, b)` is what joins two texts. A guard over
    // a known Text was always refused at the reading, while the same guard over a
    // value that turned out to be Text — the type was behind an `Any` — was
    // concatenated at run time and the guard evaluated. Same program, two answers,
    // decided by whether the reader could see a type.
    let hidden = "r = lit(value: {a: \"x\"})\ng = get(r: r, key: \"a\")\n\
                  g -[out + \"y\" == \"xy\"]-> print\ng -[*]-> print<value|>\n";
    let e = exec::run_from(&build(hidden), false, &BTreeMap::new(), 0).expect_err("refused");
    assert_eq!(
        e,
        "`g` (line 3): `+` works on Int, got Text and Text, and `cat(a, b)` is what joins two texts"
    );
}

#[test]
fn a_complaint_from_a_body_carries_its_own_line_and_the_call_site() {
    // A container body is checked as its own graph, so its sentences already name
    // the body's line — the line the reader has to open. The call site went on top
    // of that, and the report read `line 8: line 2: …`: two numbers with nothing
    // saying which was the answer.
    let src = "def k(v: Int) -> (out: Int) {\n  n = add(b: 0)\n  two = lit(value: 2)\n\
               two -> n<b|>\n  out = add(a: n, b: v)\n}\nxs = lit(value: [1])\n\
               m = map(f: k, xs: xs)\nprint(value: m)\n";
    let e = validate::validate(&parser::parse(src).expect("parse")).expect_err("the body is wrong");
    assert_eq!(
        e,
        "line 2: input `m/n.a` has no source (reached from line 8)"
    );
}

#[test]
fn a_run_time_failure_inside_a_container_names_the_element() {
    // A templated sub-run is the same body run once per element, so the line alone
    // cannot say which pass failed. The index is part of where.
    let src = "def k(v: Int) -> (out: Int) {\n  r = lit(value: {a: \"x\"})\n\
               g = get(r: r, key: \"a\")\n  n = add(b: 0)\n  g -[out > 5]-> n<a|>\n\
               g -[*]-> n<a|>\n  out = add(a: n, b: v)\n}\nxs = lit(value: [1, 2])\n\
               m = map(f: k, xs: xs)\nprint(value: m)\n";
    let e = exec::run_from(&build(src), false, &BTreeMap::new(), 0).expect_err("it fails");
    assert_eq!(
        e,
        "`m` (line 10): `map` on `xs[0]`: `m/g`: `>` compares Int with Int or Text with Text, got Text and Int"
    );
}

#[test]
fn a_guard_is_written_with_the_brackets_the_tree_needs() {
    // `source` promises text that reads back into the same graph, and a condition
    // is where the text and the tree can come apart: the grammar binds `!` tighter
    // than any binary operator, so a tree that says `!(out > 1)` written as
    // `!out > 1` reads back as `(!out) > 1` — which used to be refused outright
    // (`!` wants Bool, got Int) rather than shipped as a program with a different
    // meaning. Brackets go in where the grammar would group the other way, and
    // only there: a condition is meant to be read.
    let cases = [
        ("out > 1 && out < 5", "out > 1 && out < 5"),
        ("out > 1 || out < 5", "out > 1 || out < 5"),
        (
            "out > 1 && out < 5 || out == 9",
            "out > 1 && out < 5 || out == 9",
        ),
        ("out - 1 - 2 > 0", "out - 1 - 2 > 0"),
        ("out + 1 > 2 && out * 2 < 9", "out + 1 > 2 && out * 2 < 9"),
        ("(out + 1) * 2 > 9", "(out + 1) * 2 > 9"),
        ("!(out > 1)", "!(out > 1)"),
        ("!(out > 1 || out < 5)", "!(out > 1 || out < 5)"),
        ("out > 1 && !(out < 5)", "out > 1 && !(out < 5)"),
    ];
    for (written, printed) in cases {
        let src = format!("n = lit(value: 5)\nn -[{written}]-> print\nn -[*]-> print<value|>\n");
        let g = parser::parse(&src).unwrap_or_else(|e| panic!("{written}: {e}"));
        let text = score_lang::render::source(&g);
        let line = text
            .lines()
            .find(|l| l.contains("->") && !l.contains("[*]"))
            .unwrap_or_else(|| panic!("{written}: no edge line in {text:?}"));
        assert!(
            line.contains(&format!("-[{printed}]->")),
            "{written}: written as {line:?}"
        );
        let again = parser::parse(&text).unwrap_or_else(|e| panic!("{written}: reads back: {e}"));
        assert_eq!(
            g.content_fingerprint(),
            again.content_fingerprint(),
            "{written}: the text came back as another graph"
        );
    }
}

#[test]
fn a_record_at_the_boundary_is_json_and_says_so() {
    // A `--in` value is read by the same reader the journal uses, so it is JSON:
    // a key keeps its quotes. A program writes the same record without them
    // (`{a: 1}`), and that is the one mistake a reader is going to carry across,
    // so each way it can go wrong gets a sentence instead of a byte offset.
    let bare_key = journal::value_text("{a: 1}").expect_err("program spelling");
    assert_eq!(
        bare_key,
        "a record here is `{\"name\": value}`: a key keeps its quotes at the boundary, where program text writes `{name: value}`"
    );
    assert_eq!(
        journal::value_text("{\"a\": 1").expect_err("unclosed"),
        "a record is not closed: `}` is missing"
    );
    assert_eq!(
        journal::value_text("{\"a\" 1}").expect_err("no colon"),
        "`a` needs `: <value>` in a record"
    );
    assert_eq!(
        journal::value_text("{\"a\": 1 \"b\": 2}").expect_err("no comma"),
        "a field ends with `,` or `}`, and this one has `\"`"
    );
    let mut fields = BTreeMap::new();
    fields.insert("a".to_string(), Value::Int(1));
    assert_eq!(
        journal::value_text("{\"a\": 1}").expect("the JSON spelling"),
        Value::Record(fields)
    );
}

#[test]
fn a_value_that_stops_early_says_what_is_missing() {
    // The reader behind `--in` and the journal used to answer three of these with
    // `expected `,` or `]`` and one — a record that lost its value — with advice
    // to write the whole record as a text, quotes inside and all. Each says what
    // is missing now, and the not-a-value sentence no longer lectures a record it
    // had just failed to read.
    let cases: [(&str, &str); 9] = [
        ("[1, 2", "a list is not closed: `]` is missing"),
        ("[", "a list is not closed: `]` is missing"),
        (
            "[1 2]",
            "an item ends with `,` or `]`, and this one has `2`",
        ),
        ("[1,]", "a list does not end with `,`: remove it"),
        (
            "]",
            "`]` starts no value: a value is `5`, `true`, `false`, `null`, a text in quotes, a list or a record",
        ),
        (
            "{\"a\": }",
            "`}` starts no value: a value is `5`, `true`, `false`, `null`, a text in quotes, a list or a record",
        ),
        ("{\"a\": 1", "a record is not closed: `}` is missing"),
        ("{", "a record is not closed: `}` is missing"),
        ("{\"a\": 1,}", "a record does not end with `,`: remove it"),
    ];
    for (src, want) in cases {
        assert_eq!(
            journal::value_text(src).expect_err(src),
            want,
            "for {src:?}"
        );
    }
    // The one that was quoted as advice is quoted, and escapes what it echoes.
    assert_eq!(
        journal::value_text("tru\"x").expect_err("not a value"),
        "`tru\"x` is not a value: a text is written with quotes (`\"tru\\\"x\"`), a number as `5`, a list as `[1, 2]`, a record as `{\"a\": 1}`"
    );
}

#[test]
fn an_interface_with_no_parameters_takes_the_ports_the_node_names() {
    // A layer that answers everything (`*`) cannot enumerate what a call looks
    // like, so it declares no parameters — the shape the effector bridge gives.
    // That must read as "ports come from the node", not as "this step takes
    // none": the difference is the whole reason a host can answer a step whose
    // arguments nobody described.
    struct Loose;
    impl score_core::MethodTable for Loose {
        fn signatures(&self) -> Vec<score_core::Interface> {
            vec![score_core::Interface::new("*", Vec::new(), Ty::Dyn)]
        }
        fn invoke(&self, _op: &str, _ports: &BTreeMap<&str, Value>) -> Result<Answer, String> {
            Ok(Answer::Value(Value::Unit))
        }
    }
    let table = score_core::Methods::std().layer(Loose);
    let mut g = parser::parse(
        r#"hits = anything(query: "x", k: 2)
out = id(v: hits)
"#,
    )
    .expect("parse");
    validate::validate_with(&mut g, &table).expect("no declared shape claims nothing");

    // And the run reaches the layer: the step fires and the layer answers.
    let run = exec::run_with_methods(&mut g, false, &BTreeMap::new(), &table).expect("run");
    assert!(run.order.contains(&"hits".to_string()), "{:?}", run.order);
    assert_eq!(
        run.values.get(&("hits".to_string(), "out".to_string())),
        Some(&Value::Unit)
    );
}

#[test]
fn a_parameter_carries_its_sentence_and_its_default() {
    // A tool definition a model reads has to say what an argument is for and what
    // it is when left out. Both facts were held on `Param` and neither reached the
    // schema: `params_schema` dropped the sentence (`let _ = &p.doc;`) and there
    // was no default to drop. `"you may omit this"` and `"omit it and get
    // celsius"` are not the same instruction.
    let it = score_core::Interface::new(
        "get_weather",
        vec![
            score_core::Param::new("location", Ty::Text).doc("城市名，如：北京"),
            score_core::Param::new("unit", Ty::Text)
                .default(Value::Text("celsius".to_string()))
                .doc("温度单位"),
            score_core::Param::new("verbose", Ty::Bool).optional(),
        ],
        Ty::Text,
    );
    let json = it.to_json_schema();
    assert!(
        json.contains(r#""location":{"type":"string","description":"城市名，如：北京"}"#),
        "{json}"
    );
    assert!(
        json.contains(r#""unit":{"type":"string","description":"温度单位","default":"celsius"}"#),
        "{json}"
    );
    // A default means the argument may be left out; `verbose` has no default and
    // is still not required, because `optional` says so on its own.
    assert!(json.contains(r#""required":["location"]"#), "{json}");
    // `Any` is `{}`, and a sentence on it must not come out as `{,"description":…}`.
    let any = score_core::Interface::new(
        "recall",
        vec![score_core::Param::new("query", Ty::Dyn).doc("what to look for")],
        Ty::Dyn,
    );
    let json = any.to_json_schema();
    assert!(
        json.contains(r#""query":{"description":"what to look for"}"#),
        "{json}"
    );
    assert!(!json.contains("{,\"") && !json.contains("{,"), "{json}");
}

#[test]
fn a_host_that_answers_the_steps_itself_writes_the_same_journal() {
    // The point of `claim`/`submit_values`: the values may come from anywhere —
    // here from the same thread, in a worker pool from many — and the journal is
    // still the serial one.
    let src = include_str!("../../../examples/containers.score");
    let g = build(src);
    let serial = exec::run(&g, false).expect("serial run");

    let mut host = exec::Instance::new(
        std::sync::Arc::new(g),
        &BTreeMap::new(),
        std::sync::Arc::new(score_core::Methods::std()),
        0,
    )
    .expect("instance");
    let mut mine = Vec::new();
    while let Some(phase) = host
        .claim(&mut |r: &journal::Record| {
            if let journal::Record::Fired(e) = r {
                mine.push(e.clone());
            }
        })
        .expect("claim")
    {
        let values: Vec<Option<Answer>> = phase
            .steps()
            .iter()
            .map(|s| s.value().map(|p| Some(p.answer)))
            .collect::<Result<_, _>>()
            .expect("an answer");
        host.submit_values(phase, values, false, &mut |r: &journal::Record| {
            if let journal::Record::Fired(e) = r {
                mine.push(e.clone());
            }
        })
        .expect("submit");
    }
    assert_eq!(serial.entries, mine);
}

#[test]
fn a_journal_is_the_whole_run_when_a_call_comes_back_last() {
    // A run's last act can be a call coming back: its output lands on the call
    // node and nothing downstream fires. That entry was buffered until the next
    // phase drained it, and a run with no next phase left it out of the file —
    // the file said the run was over while the call had never been marked, so a
    // resume re-ran it.
    let mut g = build(concat!(
        "def two(x: Int) -> (out: Int) {\n",
        "  out = lit(value: 2)\n",
        "}\n",
        "s = lit(value: 1)\n",
        "c = two()\n",
        "s -[*]-> c<x|>\n",
    ));
    let methods = score_core::methods::Methods::std();
    let mut wrote: Vec<exec::Entry> = Vec::new();
    let mut keep = |r: &journal::Record| {
        if let journal::Record::Fired(e) = r {
            wrote.push(e.clone());
        }
    };
    let run = exec::run_from_methods_live(
        &mut g,
        false,
        &BTreeMap::new(),
        0,
        &methods,
        &mut keep,
    )
    .expect("run");
    drop(keep);
    assert_eq!(
        wrote.len(),
        run.entries.len(),
        "the sink saw every firing the run did"
    );
    let text = score_core::journal::write(g.fingerprint(), &wrote);
    let back = score_core::journal::read(&text).expect("read");
    let again = exec::resume(&g, false, &back.fired(), &BTreeMap::new(), 0).expect("resume");
    assert!(
        again.entries.is_empty(),
        "a finished journal resumes to nothing, and this one fired {:?}",
        again.order
    );
}

/// A host in ADR-0015's sense: it takes phase tables out of the instance and
/// hands the answers back. `parallel` is the only difference — how many tables
/// it holds at once, and whether the steps are answered somewhere else.
fn host(g: &Graph, parallel: bool) -> Vec<exec::Entry> {
    let methods = std::sync::Arc::new(score_core::Methods::std());
    let mut inst = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        methods,
        0,
    )
    .expect("instance");
    let mut wrote: Vec<exec::Entry> = Vec::new();
    loop {
        // Serial: one table, committed before the next claim. Parallel: as many
        // tables as the instance will hand out, which is one per runnable frame.
        let mut out: Vec<exec::Phase> = Vec::new();
        while let Some(phase) = inst
            .claim(&mut |r: &journal::Record| {
                if let journal::Record::Fired(e) = r {
                    wrote.push(e.clone());
                }
            })
            .expect("claim")
        {
            out.push(phase);
            if !parallel || out.len() >= 2 {
                break;
            }
        }
        if out.is_empty() {
            break;
        }
        let answered: Vec<(exec::Phase, Vec<Option<Answer>>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = out
                .into_iter()
                .map(|phase| {
                    scope.spawn(move || {
                        let values = phase
                            .steps()
                            .iter()
                            .map(|step| Some(step.value().expect("a step's value").answer))
                            .collect();
                        (phase, values)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().expect("a worker")).collect()
        });
        // Committed in the reverse of the order they were answered: which worker
        // finished first is not something the journal promises.
        for (phase, values) in answered.into_iter().rev() {
            inst.submit_values(phase, values, false, &mut |r: &journal::Record| {
                if let journal::Record::Fired(e) = r {
                    wrote.push(e.clone());
                }
            })
            .expect("submit");
        }
    }
    wrote
}

#[test]
fn two_hosts_write_the_same_journal_and_both_resume() {
    // ADR-0015's acceptance: two hosts run the same graph — one holds a single
    // phase table at a time, the other holds several and answers their steps on
    // other threads — and what they write down is the same set of firings, out
    // of which either file resumes to nothing left to fire.
    let g = build(include_str!("../../../examples/visitor.score"));
    let serial = host(&g, false);
    let parallel = host(&g, true);
    assert_eq!(serial.len(), 8, "eight firings on either host");

    let key = |e: &exec::Entry| {
        (
            e.frame,
            e.node.clone(),
            e.op.clone(),
            e.port.clone(),
            e.value.to_string(),
        )
    };
    let mut a: Vec<_> = serial.iter().map(key).collect();
    let mut b: Vec<_> = parallel.iter().map(key).collect();
    a.sort();
    b.sort();
    assert_eq!(a, b, "the same entries, whatever order they were written in");

    for written in [&serial, &parallel] {
        let text = journal::write(g.fingerprint(), written);
        let back = journal::read(&text).expect("read");
        let again =
            exec::resume(&g, false, &back.fired(), &BTreeMap::new(), 0).expect("resume");
        assert!(
            again.entries.is_empty(),
            "a finished journal resumes to nothing, and this one fired {:?}",
            again.order
        );
    }
}

/// The journal has a readable form: same header, one object a firing, read back
/// by the same entry point. It costs about 3.5x the bytes — nothing is interned
/// and every field keeps its name — so the binary is what a run writes and this
/// is what a person reads.
#[test]
fn a_journal_as_json_lines_reads_back_as_the_same_run() {
    let g = build(include_str!("../../../examples/default_arm.score"));
    let run = exec::run(&g, false).expect("a run");
    let binary = journal::write(g.fingerprint(), &run.entries);
    let text = journal::jsonl(
        g.fingerprint(),
        &BTreeMap::new(),
        &run.entries.iter().cloned().map(journal::Record::Fired).collect::<Vec<_>>(),
    );

    let from_text = journal::read(text.as_bytes()).expect("the readable form reads");
    let from_bytes = journal::read(&binary).expect("the written form reads");
    assert_eq!(from_text.graph, Some(g.fingerprint()), "the header carries the program");
    assert_eq!(
        from_text.fired(), from_bytes.fired(),
        "two forms of one run, the same firings value for value"
    );
    assert_eq!(
        text.lines().count(),
        run.entries.len() + 1,
        "a header and one line per firing"
    );
    assert!(text.len() > binary.len(), "and it is the bigger of the two");

    let again = exec::resume(&g, false, &from_text.fired(), &BTreeMap::new(), 0).expect("resume");
    assert!(again.entries.is_empty(), "a finished journal resumes to nothing");
}

#[test]
fn a_json_line_cut_in_the_middle_is_refused_by_name() {
    let g = build(include_str!("../../../examples/default_arm.score"));
    let run = exec::run(&g, false).expect("a run");
    let text = journal::jsonl(
        g.fingerprint(),
        &BTreeMap::new(),
        &run.entries.iter().cloned().map(journal::Record::Fired).collect::<Vec<_>>(),
    );
    let cut = &text.as_bytes()[..text.len() - 5];
    match journal::read(cut) {
        Err(e) => assert!(
            e.contains("stops in the middle of a line"),
            "a cut line is a cut journal, not a shorter run: {e}"
        ),
        Ok(_) => panic!("half a line is not a journal"),
    }
}

#[test]
fn a_json_line_without_a_field_names_the_firing_and_the_field() {
    let g = build(include_str!("../../../examples/default_arm.score"));
    let run = exec::run(&g, false).expect("a run");
    let text = journal::jsonl(
        g.fingerprint(),
        &BTreeMap::new(),
        &run.entries.iter().cloned().map(journal::Record::Fired).collect::<Vec<_>>(),
    );
    let bent = text.replacen("\"frame\":0,", "", 1);
    match journal::read(bent.as_bytes()) {
        Err(e) => assert!(
            e == "record 1: no `frame`",
            "the complaint says which record and which field: {e}"
        ),
        Ok(_) => panic!("a record missing a field is not a record"),
    }
}

/// A layer that never answers on the spot.
struct NeverReady;

impl score_core::methods::MethodTable for NeverReady {
    fn signatures(&self) -> Vec<score_core::Interface> {
        vec![score_core::Interface::new(
            "fetch",
            vec![score_core::Param::new("q", Ty::Int)],
            Ty::Int,
        )]
    }
    fn invoke(
        &self,
        _op: &str,
        _ports: &BTreeMap<&str, Value>,
    ) -> Result<Answer, String> {
        Ok(Answer::Pending {
            key: "req-1".to_string(),
        })
    }
}

/// A container is one step (ADR-0014) and its body is another run whose records
/// are thrown away, so a wait inside one has nowhere to be kept: it is refused
/// where the fire happens, not parked and lost.
#[test]
fn a_step_inside_a_container_body_cannot_wait() {
    let g = build(concat!(
        "def one(x: Int) -> (out: Int) {\n",
        "  out = fetch(q: x)\n",
        "}\n",
        "xs = range(n: 2)\n",
        "ys = map(xs: xs, f: one)\n",
    ));
    let table = score_core::Methods::std().layer(NeverReady);
    let e = exec::run_from_methods(&g, false, &BTreeMap::new(), 0, &table)
        .expect_err("a body is not a frame");
    assert!(
        e.contains("cannot wait inside a container body"),
        "the refusal says why: {e}"
    );
}

/// `yield` is a tee with a second door: the value goes on down the graph, and a
/// copy leaves the run (ADR-0012 §1).
#[test]
fn a_yield_leaves_the_run_and_the_value_still_flows() {
    let g = build(concat!(
        "a = lit(value: 3)\n",
        "y = yield(v: a)\n",
        "n = add(a: y, b: 1)\n",
        "print(value: n)\n",
    ));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("n".to_string(), "out".to_string())),
        Some(&Value::Int(4)),
        "the value flowed on as if `yield` were `id`"
    );
    assert_eq!(run.yields.len(), 1, "one value left the run");
    assert_eq!(run.yields[0].value, Value::Int(3));
    assert_eq!(
        run.yields[0].scope,
        journal::Scope::Root,
        "nothing called it: the root is where it came from"
    );
}

/// A frame made by a call names that call: the path is the chain of call nodes,
/// and a plain call is index 0 of its own step.
#[test]
fn a_yield_inside_a_def_names_the_call_it_came_from() {
    let g = build(concat!(
        "def scan(x: Int) -> (out: Int) {\n",
        "  y = yield(v: x)\n",
        "  out = add(a: y, b: 1)\n",
        "}\n",
        "r = scan(x: 5)\n",
        "print(value: r)\n",
    ));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(run.yields.len(), 1, "one element, one yield");
    assert_eq!(
        run.yields[0].scope,
        journal::Scope::In(vec![("r".to_string(), 0)]),
        "the call node is where it came from"
    );
    assert_eq!(run.yields[0].value, Value::Int(5));
}

/// A yielded value is a record like any other: it writes, it reads back, and a
/// replay puts it back on the run without firing the step again.
#[test]
fn a_yielded_value_is_a_record_and_a_replay_puts_it_back() {
    let mut g = build(concat!(
        "a = lit(value: 3)\n",
        "y = yield(v: a)\n",
        "print(value: y)\n",
    ));
    let methods = score_core::Methods::std();
    let mut wrote: Vec<journal::Record> = Vec::new();
    exec::run_from_methods_live(
        &mut g,
        false,
        &BTreeMap::new(),
        0,
        &methods,
        &mut |r| wrote.push(r.clone()),
    )
    .expect("run");
    assert!(
        wrote.iter().any(|r| matches!(r, journal::Record::Yield(_))),
        "the yield is in the journal: {wrote:?}"
    );

    let bytes = journal::write_with(g.fingerprint(), &BTreeMap::new(), &wrote);
    let back = journal::read(&bytes).expect("read");
    assert_eq!(back.records, wrote, "a yield writes and reads back whole");
    let seq_base = wrote.last().map_or(0, journal::Record::seq);
    let again = exec::resume_with(&g, false, &back.records, &BTreeMap::new(), seq_base, &methods)
        .expect("resume");
    assert_eq!(
        again.yields.len(),
        1,
        "the replay put the value back, once: {:?}",
        again.yields
    );
    assert_eq!(again.yields[0].value, Value::Int(3));
}

/// A body is not a frame, so what it yields cannot leave one element at a time:
/// the container is one step, and the yields come out as one batch with that
/// one firing (ADR-0014).
#[test]
fn a_container_hands_its_bodys_yields_out_as_one_batch() {
    let g = build(concat!(
        "def scan(x: Int) -> (out: Int) {\n",
        "  y = yield(v: x)\n",
        "  out = add(a: y, b: 1)\n",
        "}\n",
        "xs = range(n: 3)\n",
        "ys = map(xs: xs, f: scan)\n",
    ));
    let run = exec::run(&g, false).expect("run");
    assert_eq!(
        run.values.get(&("ys".to_string(), "out".to_string())),
        Some(&Value::List(vec![
            Value::Int(1),
            Value::Int(2),
            Value::Int(3)
        ])),
        "the container's own value is unchanged"
    );
    assert_eq!(
        run.yields.len(),
        1,
        "one firing, one batch: {:?}",
        run.yields
    );
    assert_eq!(
        run.yields[0].value,
        Value::List(vec![Value::Int(0), Value::Int(1), Value::Int(2)]),
        "every element's yield, in element order"
    );
    assert_eq!(
        run.yields[0].scope,
        journal::Scope::Root,
        "the batch leaves with the container's step, which is in the root frame"
    );
}

/// Nothing yielded, nothing to hand out: a batch is not an empty list.
#[test]
fn a_container_that_yields_nothing_hands_nothing_out() {
    let g = build(concat!(
        "def twice(x: Int) -> (out: Int) {\n",
        "  out = add(a: x, b: x)\n",
        "}\n",
        "xs = range(n: 2)\n",
        "ys = map(xs: xs, f: twice)\n",
    ));
    let run = exec::run(&g, false).expect("run");
    assert!(run.yields.is_empty(), "nothing was yielded: {:?}", run.yields);
}

/// A driver decides how far a run goes: the same instance, stopped where the
/// caller asked and carried on afterwards, does what one long drive would have
/// done. The engine has no limit of its own (ADR-0012 §5).
#[test]
fn a_run_stops_where_the_driver_says_and_carries_on_from_there() {
    let g = build(concat!(
        "zero = lit(value: 0)\n",
        "one = lit(value: 1)\n",
        "acc = add(b: one)\n",
        "zero -> acc<a|>\n",
        "acc -[out < 5]-> acc<a|>\n",
    ));
    let methods = score_core::Methods::std();
    let mut inst = exec::Instance::new(
        std::sync::Arc::new(g.clone()),
        &BTreeMap::new(),
        std::sync::Arc::new(methods.clone()),
        0,
    )
    .expect("an instance");
    let mut wrote: Vec<journal::Record> = Vec::new();
    let at_two = inst
        .run_at_most(Some(2), false, &mut |r| wrote.push(r.clone()))
        .expect("a stopped drive");
    assert_eq!(at_two.fires, 2, "the caller's number is the ceiling");
    assert!(!at_two.finished, "two firings are not the end of this ring");

    // Carry on to the end from where it stopped: no restart, no replay.
    let rest = inst
        .run_at_most(None, false, &mut |r| wrote.push(r.clone()))
        .expect("the rest");
    assert!(rest.finished, "driven with no budget, the ring ends");

    // The same program in one go is the same run: stopping did not change it.
    let once = exec::run(&g, false).expect("one drive");
    let mine: Vec<(String, Value)> = wrote
        .iter()
        .filter_map(|r| match r {
            journal::Record::Fired(e) => Some((e.node.clone(), e.value.clone())),
            _ => None,
        })
        .collect();
    let theirs: Vec<(String, Value)> = once
        .entries
        .iter()
        .map(|e| (e.node.clone(), e.value.clone()))
        .collect();
    assert_eq!(mine, theirs, "two drives, one journal");
}

/// A budget is an upper bound on firings, not a way to cut a phase in half: the driver
/// stops between phases, so whatever it stopped in is a prefix of the run it would have
/// had. This is what lets a host hand the journal on — a half-phase would be a log of
/// something that never happened.
#[test]
fn a_budget_stops_between_phases_never_inside_one() {
    let src = [
        "zero = lit(value: 0)\n",
        "one = lit(value: 1)\n",
        "acc = add(b: one)\n",
        "zero -> acc<a|>\n",
        "acc -[out < 5]-> acc<a|>\n",
        "print(value: acc)\n",
    ]
    .join("");
    let g = std::sync::Arc::new(build(&src));
    let methods = score_core::Methods::std();

    // The whole run, for comparison.
    let mut all = Vec::new();
    let whole = exec::Instance::new(g.clone(), &BTreeMap::new(), std::sync::Arc::new(methods.clone()), 0)
        .expect("an instance");
    whole.run(false, Some(&mut |r: &journal::Record| all.push(r.clone()))).expect("the run");

    // The same run, one firing of budget at a time.
    let mut got: Vec<journal::Record> = Vec::new();
    let mut inst = exec::Instance::new(g.clone(), &BTreeMap::new(), std::sync::Arc::new(methods.clone()), 0)
        .expect("an instance");
    let mut first = 0;
    for _ in 0..64 {
        let before = got.len();
        let p = inst
            .run_at_most(Some(got.len() + 1), false, &mut |r| got.push(r.clone()))
            .expect("a step");
        if first == 0 {
            first = p.fires;
        }
        assert!(
            all.starts_with(&got),
            "after {} records the log is still a prefix of the run",
            got.len()
        );
        if p.finished {
            break;
        }
        assert!(got.len() > before, "each call makes progress: {p:?}");
    }
    assert_eq!(got.len(), all.len(), "driving by budget reaches the same end");
    assert!(first > 1, "the first phase fired {first} steps on a budget of 1");
}

/// A host op takes its ports from the program: the language does not ask whether
/// the name exists, so an edge into such a node must be able to name its port —
/// `a -> b<n|>` — and the run must wait for it like any other input.
#[test]
fn a_host_op_takes_the_port_an_edge_names() {
    let g = parser::parse("a = lit(value: 1)\nb = call(code: 7)\na -> b<n|>\n").expect("a host op takes a port");
    assert_eq!(g.edges.len(), 1, "the edge survives the reader");
    assert_eq!(g.edges[0].to, ("b".to_string(), "n".to_string()));

    // An edge with NO port still says nothing about where it lands, and that is
    // still a mistake (the reader named neither a port nor a def to fall back on).
    let why = parser::parse("a = lit(value: 1)\nb = call(code: 7)\na -> b\n")
        .expect_err("no port to deliver on");
    assert!(why.contains("not an operator"), "{why}");
}
