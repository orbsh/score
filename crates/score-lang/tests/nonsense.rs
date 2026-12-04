// A front end that panics on a typo is broken: the whole promise is that a
// mistake comes back as a message with a line number. This walks the examples
// through every mutation it can think of and insists that parse and validate
// answer rather than unwind.

use std::panic::{AssertUnwindSafe, catch_unwind};

use score_core::validate;
use score_lang::parser;

fn examples() -> Vec<(String, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).expect("examples") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("score") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(&path).expect("read");
        out.push((name, text));
    }
    out.sort();
    out
}

/// xorshift: deterministic, so a failure is a program someone can paste back.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn interesting() -> Vec<&'static str> {
    vec![
        "",
        "\n",
        " ",
        "x",
        "x =",
        "x = ",
        "=",
        "->",
        "<|",
        "|>",
        "<",
        ">",
        "{[",
        "]}",
        "def",
        "def f() -> (a) {",
        "def f",
        "input",
        "input x:",
        "input x: Int",
        "const",
        "struct",
        "struct A { a: A }",
        "enum E { }",
        "enum E { A }",
        "match",
        "map(f: )",
        "lit(value: ",
        "lit(value: 99999999999999999999)",
        "lit(value: -9223372036854775808)",
        "lit(value: -9223372036854775809)",
        "@",
        "@doc",
        "@doc(",
        "x -> ",
        "x -[",
        "x -[]->",
        "x -[*]",
        "x -[out]->",
        "\"",
        "\"\\",
        "\\u{1}",
        "日本",
        "🦀",
        "x\ty",
        "x  =  1",
        "a = lit(value: 1)\na -> a<a|>",
        "a = lit(value: 1)\na --> a<a|>",
        "a = lit(value: 1)\na -[a.out > 0]-> a<a|>",
        "//comment",
        "#c",
        "f = g(\\",
        "x = f(a: b(c: 1))",
        "x = f(a: )",
        "x = f(: 1)",
        "x = f(a 1)",
        "x = f<a|>",
        "x = f<a|b|>",
        "x = f<|>",
        "x = f<(>",
    ]
}

fn mutate(rng: &mut Rng, src: &str) -> String {
    let mut bytes = src.as_bytes().to_vec();
    let rounds = 1 + rng.below(3);
    for _ in 0..rounds {
        if bytes.is_empty() {
            break;
        }
        let at = rng.below(bytes.len());
        match rng.below(4) {
            0 => {
                bytes.remove(at);
            }
            1 => {
                let pool = b"<>|->(){}[],:@\"\n 0123456789abcxyz_.*";
                bytes.insert(at, pool[rng.below(pool.len())]);
            }
            2 => {
                bytes.truncate(at.max(1));
            }
            _ => {
                // Swap two bytes: keeps the length, changes the order.
                let other = rng.below(bytes.len());
                bytes.swap(at, other);
            }
        }
        // A mutation can cut a UTF-8 sequence in half; keep it a String.
        if std::str::from_utf8(&bytes).is_err() {
            break;
        }
    }
    String::from_utf8(bytes).unwrap_or_default()
}

/// A ring is the one shape whose turns are bounded by its own guard rather than
/// by the data, so a mutation that makes a guard always hold would run until
/// someone stopped it. Everything else is bounded: containers by their contents,
/// calls by the ceilings this check asks for. The engine has none of its own
/// (ADR-0012 §5), so a fuzzer that runs what it mutates has to ask.
fn has_a_ring(g: &score_core::Graph) -> bool {
    let at = |name: &str| g.nodes.iter().position(|n| n.name == name);
    g.edges.iter().any(|e| match (at(&e.from.0), at(&e.to.0)) {
        (Some(from), Some(to)) => to <= from,
        _ => false,
    })
}

fn check(src: &str, what: &str) {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if let Ok(g) = parser::parse(src)
            && validate::validate(&g).is_ok()
            && !has_a_ring(&g)
        {
            // A program that passes both passes and cannot loop is one this
            // machine is willing to run, and running it is where a mistake would
            // come back as a panic rather than a message.
            // The ceilings are this check's, not the engine's: a mutation that
            // recurses forever is caught by the frame limit, and one that fires
            // forever by the step budget.
            let _ = score_core::exec::run_limited(
                &g,
                false,
                score_core::exec::Limits {
                    frames: Some(1000),
                    steps: Some(1_000_000),
                    ..score_core::exec::Limits::none()
                },
            );
        }
    }));
    assert!(result.is_ok(), "panicked on {what}:\n---\n{src}\n---");
}

#[test]
fn hand_written_nonsense_never_unwinds() {
    for src in interesting() {
        check(src, "a hand-written case");
    }
}

/// The journal and `--in` are the other two readers of text a person can edit,
/// with a hand-written JSON scanner behind them: bytes, indexes, escapes.
#[test]
fn mutated_json_never_unwinds() {
    let seeds = [
        "{\"version\":3,\"graph\":\"abc\",\"in\":{\"budget\":2},\"entries\":[]}",
        "{\"version\":3,\"graph\":\"abc\",\"in\":{},\"entries\":[{\"seq\":1,\"node\":\"a\",\"port\":\"out\",\"value\":1}]}",
        "{\"version\":2,\"graph\":\"abc\",\"entries\":[{\"seq\":1,\"node\":\"a\",\"port\":\"out\",\"value\":[1,2,{\"b\":\"x\"}]}]}",
        "{\"a\":[1,2.5,-3e10,true,false,null],\"b\":{\"c\":\"\\u00e9\\n\"}}",
        "[\"\\ud83e\\udd80\", {\"k\": [ ] }]",
        "\"text\"",
        "-0.5e-3",
    ];
    let mut rng = Rng(0xc0ff_ee12_3456_7890);
    for seed in seeds {
        let _ = score_core::journal::value_text(seed);
        for _ in 0..400 {
            let mutant = mutate(&mut rng, seed);
            let src = mutant.clone();
            let ok = catch_unwind(AssertUnwindSafe(|| {
                let _ = score_core::journal::value_text(&src);
                let _ = score_core::journal::read(src.as_bytes());
            }))
            .is_ok();
            assert!(ok, "panicked on JSON:\n---\n{mutant}\n---");
        }
    }
}

#[test]
fn mutated_examples_never_unwind() {
    let mut rng = Rng(0x5eed_1234_9abc_def1);
    let examples = examples();
    assert!(examples.len() > 20, "the examples are the corpus");
    for (name, src) in &examples {
        // The unmutated program first: if that panics, the corpus is the bug.
        check(src, name);
        for _ in 0..400 {
            let mutant = mutate(&mut rng, src);
            check(&mutant, &format!("a mutation of {name}"));
        }
    }
}
