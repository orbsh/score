// The command line is the surface a person actually touches, and its failure
// mode is quiet: a flag that is parsed as an argument, or dropped, leaves a run
// that looks like it did what was asked. These are the cases that were quiet.

use score_core::Value;
use std::path::PathBuf;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_score")
}

fn example(name: &str) -> String {
    format!("{}/../../examples/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn tmp(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    p.push(name);
    p
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin()).args(args).output().expect("run score");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

/// The same, with stdout kept as bytes: `compile` writes a graph, and a graph is
/// not text.
fn run_bytes(args: &[&str]) -> (i32, Vec<u8>, String) {
    let out = Command::new(bin()).args(args).output().expect("run score");
    (
        out.status.code().unwrap_or(-1),
        out.stdout,
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn the_bytes_are_the_program_the_engine_reads() {
    // `compile` and the file's first four bytes are two halves of one promise:
    // what `compile` writes, `run` reads, and the two agree about the program.
    // Without this, "the engine's input is the graph" is a sentence with no
    // command behind it.
    let src = example("containers.score");
    let (code, bytes, err) = run_bytes(&["compile", &src]);
    assert_eq!(code, 0, "{err}");
    assert!(
        bytes.starts_with(b"SCRG"),
        "the bytes do not begin with the magic"
    );
    let path = tmp("containers.scg");
    std::fs::write(&path, &bytes).expect("write");
    let graph = path.to_str().expect("a path");

    // The same program, whichever face it is read from.
    let (code, from_bytes, err) = run(&["run", graph]);
    assert_eq!(code, 0, "{err}");
    let (code, from_text, err) = run(&["run", &src]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(from_bytes, from_text, "the two faces ran differently");
    assert!(!from_text.is_empty(), "this example is supposed to print");

    // And the reader is told the same thing either way: the listing names the
    // lines, the guards and the derived types, so an equal listing is the
    // stronger claim.
    let (_, listed_text, _) = run(&["graph", &src]);
    let (_, listed_graph, _) = run(&["graph", graph]);
    assert_eq!(listed_graph, listed_text);

    // Compiling a graph gives the same bytes: the form is canonical.
    let (code, again, err) = run_bytes(&["compile", graph]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(again, bytes, "compiling a graph changed the bytes");

    // A file that begins like a graph and is not one is refused as a graph —
    // not read as text, and not half-read.
    let broken = tmp("broken.scg");
    std::fs::write(&broken, b"SCRG\x01\x00garbage").expect("write");
    let (code, out, err) = run(&["validate", broken.to_str().expect("a path")]);
    assert_eq!(code, 1);
    assert!(out.is_empty(), "{out}");
    assert!(err.starts_with("bad graph "), "{err}");
}

#[test]
fn a_resume_may_write_the_journal_it_read() {
    // `--resume j --journal j` is one file doing both jobs. The entries have to be
    // read before the file is rewritten, and the path has to be checked without
    // truncating it: writing first would lose the run it was asked to continue,
    // and no other test would notice, because every other test uses two paths.
    let sum = example("sum.score");
    let path = tmp("same-path.jsonl");
    let flag = format!("--journal={}", path.display());
    let (code, _, err) = run(&["run", &sum, &flag]);
    assert_eq!(code, 0, "{err}");
    let before = std::fs::read(&path).expect("read");

    let again = format!("--resume={}", path.display());
    let (code, out, err) = run(&["run", &sum, &again, &flag]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("resume: 4 records already done"), "{out}");
    assert!(out.contains("ok (0 steps"), "{out}");
    assert_eq!(
        std::fs::read(&path).expect("read"),
        before,
        "a finished journal written back to itself is the same journal"
    );
}

/// `journal` prints what a run wrote, in the readable form: the header, then one
/// object a firing, and the same entries a resume sees.
#[test]
fn a_journal_can_be_read_as_json_lines() {
    let path = std::env::temp_dir().join(format!("score-cli-jsonl-{}.scrj", std::process::id()));
    let out = format!("--journal={}", path.display());
    let program = format!("{}/../../examples/default_arm.score", env!("CARGO_MANIFEST_DIR"));
    let (code, _, err) = run(&["run", &program, &out]);
    assert_eq!(code, 0, "{err}");

    let kept = path.to_str().expect("a utf-8 path");
    let (code, text, err) = run(&["journal", kept]);
    assert_eq!(code, 0, "{err}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 7, "a header and six firings:\n{text}");
    assert!(
        lines[0].starts_with("{\"version\":5,\"graph\":\""),
        "the header names the format and the program: {}",
        lines[0]
    );
    assert!(
        lines[1].contains("\"node\":\"a\"") && lines[1].contains("\"frame\":0"),
        "a firing carries its frame and its node: {}",
        lines[1]
    );

    // The readable form is a journal too: a resume off it does nothing.
    let as_jsonl = path.with_extension("jsonl");
    std::fs::write(&as_jsonl, &text).expect("write the readable form");
    let resume = format!("--resume={}", as_jsonl.display());
    let (code, out, err) = run(&["run", &program, &resume]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("resume: 6 records already done"), "{out}");
    assert!(out.contains("ok (0 steps, 2 skipped)"), "{out}");
    std::fs::remove_file(&path).ok();
    std::fs::remove_file(&as_jsonl).ok();
}

#[test]
fn a_mistake_about_the_command_line_is_answered_before_the_file() {
    // The command used to be dispatched after the file was read and parsed, so a
    // typo in the command came back as an error about the program — and with a
    // file that could not be read at all, the typo was never mentioned. A usage
    // mistake is a usage mistake whatever is on disk.
    let (code, out, err) = run(&["grahp", "/nonexistent/x.score"]);
    assert_eq!(code, 2, "{err}");
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("unknown command `grahp`"), "{err}");
    assert!(
        !err.contains("cannot read"),
        "the file was read anyway: {err}"
    );

    // Even when the file would have failed on its own.
    let broken = tmp("typo_command.score");
    std::fs::write(&broken, "x = broken(\n").expect("write");
    let (code, out, err) = run(&["grahp", broken.to_str().expect("path")]);
    assert_eq!(code, 2, "{err}");
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("unknown command `grahp`"), "{err}");
    assert!(
        !err.contains("parse error"),
        "the file was parsed anyway: {err}"
    );

    // A known flag is not an unknown one, even when it is given a value it does
    // not take: `--trace=x` already said so, and `--help=x` said "unknown flag".
    let (code, out, err) = run(&["--help=x"]);
    assert_eq!(code, 2, "{err}");
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("`--help` takes no value"), "{err}");
    assert!(!err.contains("unknown flag"), "{err}");
}

#[test]
fn a_journal_that_cannot_be_written_is_refused_before_the_run() {
    // The path was checked after the run, so the program printed everything it
    // had to say and was then told its journal went nowhere.
    let sum = example("sum.score");
    let (code, out, err) = run(&["run", &sum, "--journal", "/nonexistent/dir/x.jsonl"]);
    assert_eq!(code, 1, "{err}");
    assert!(out.is_empty(), "the run happened anyway:\n{out}");
    assert!(err.starts_with("cannot write "), "{err}");

    // A journal is this run's record, so an older file on that path is replaced
    // rather than appended to — and a run that dies keeps what it did up to then,
    // because each entry is on disk before the next step happens. What is left
    // is a journal a later `--resume` can carry on from.
    let path = tmp("kept.jsonl");
    std::fs::write(&path, "keep me\n").expect("write");
    let broken = tmp("broken.score");
    std::fs::write(&broken, "a = lit(value: 1)\nboom = div(a: a, b: 0)\n").expect("write");
    let flag = format!("--journal={}", path.display());
    let (code, _, err) = run(&["run", broken.to_str().expect("path"), &flag]);
    assert_eq!(code, 1, "{err}");
    let written = std::fs::read(&path).expect("read");
    assert_eq!(&written[..4], b"SCRJ", "the header goes in first");
    let j = score_core::journal::read(&written).expect("a journal");
    assert_eq!(
        j.fired()
            .iter()
            .map(|e| e.node.as_str())
            .collect::<Vec<_>>(),
        vec!["a"],
        "the firing that happened is on disk, the one that failed is not"
    );

    // Replaying that prefix reaches the same failure, which is what makes the
    // journal worth writing: the entries it holds are the ones that happened.
    let resume = format!("--resume={}", path.display());
    let (code, _, err) = run(&["run", broken.to_str().expect("path"), &resume]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("`div` by zero"), "{err}");
}

#[test]
fn asking_for_help_is_not_a_mistake() {
    // Asking is not a misuse: it goes to stdout and exits 0, unlike every other
    // way the command line can be wrong.
    let (code, out, err) = run(&["--help"]);
    assert_eq!(code, 0, "{err}");
    assert!(err.is_empty(), "the help went to stderr: {err}");
    for word in [
        "validate",
        "graph",
        "source",
        "run",
        "--in",
        "--journal",
        "--resume",
        "--trace",
        "exit 0",
    ] {
        assert!(
            out.contains(word),
            "the help does not mention {word}:\n{out}"
        );
    }
    let (code, short, _) = run(&["-h"]);
    assert_eq!(code, 0);
    assert_eq!(short, out, "`-h` and `--help` say different things");
}

#[test]
fn a_flag_written_with_an_equals_is_the_same_flag() {
    let path = tmp("equals.j");
    let _ = std::fs::remove_file(&path);
    let sum = example("sum.score");
    let flag = format!("--journal={}", path.display());
    let (code, out, err) = run(&["run", &sum, &flag]);
    assert_eq!(code, 0, "{out}{err}");
    let written = std::fs::read(&path).expect("the journal was written");
    assert_eq!(&written[..4], b"SCRJ", "the magic says what the file is");

    // And resuming from it finishes with nothing left to do.
    let flag = format!("--resume={}", path.display());
    let (code, out, err) = run(&["run", &sum, &flag]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("0 steps"), "{out}");
    assert!(out.contains("4 records already done"), "{out}");
}

#[test]
fn a_flag_the_tool_does_not_know_is_refused() {
    let sum = example("sum.score");
    let (code, _, err) = run(&["run", &sum, "--bogus"]);
    assert_eq!(code, 2);
    assert!(err.contains("unknown flag `--bogus`"), "{err}");
    // Refused, not swallowed as the file to run.
    assert!(err.contains("usage:"), "{err}");
}

#[test]
fn an_extra_argument_is_refused() {
    let sum = example("sum.score");
    let (code, _, err) = run(&["run", &sum, "extra"]);
    assert_eq!(code, 2);
    assert!(err.contains("unexpected argument `extra`"), "{err}");
}

#[test]
fn a_flag_without_its_value_says_so() {
    let sum = example("sum.score");
    let (code, _, err) = run(&["run", &sum, "--in"]);
    assert_eq!(code, 2);
    assert!(err.contains("`--in` needs a value"), "{err}");
    let (code, _, err) = run(&["run", &sum, "--trace=1"]);
    assert_eq!(code, 2);
    assert!(err.contains("`--trace` takes no value"), "{err}");
}

#[test]
fn an_input_name_the_program_does_not_declare_is_answered_with_the_ones_it_does() {
    // A name typed wrong is the common case, so the answer is the list of names
    // there are — not a complaint about the value the program did not get.
    let program = tmp("one_input.score");
    std::fs::write(&program, "input budget: Int\nprint(value: budget)\n").expect("write");
    let (code, _, err) = run(&["run", &program.display().to_string(), "--in", "nope=1"]);
    assert_eq!(code, 1);
    assert!(
        err.contains("this program has no input `nope`; it takes `budget`"),
        "{err}"
    );

    // And a program that takes nothing says that instead of naming an empty list.
    let sum = example("sum.score");
    let (code, _, err) = run(&["run", &sum, "--in", "x=1"]);
    assert_eq!(code, 1);
    assert!(
        err.contains("`x` is not this program's input; it declares none"),
        "{err}"
    );
}

#[test]
fn the_source_is_the_canonical_form() {
    // Every node bound once with the arguments it was given, then one line per
    // edge carrying its guard: a chained program comes back flattened, and a fan
    // out is two edge lines rather than the `-->` it was written with.
    let (code, out, err) = run(&["source", &example("sum.score")]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "a = lit(value: 2)\nb = lit(value: 3)\ntotal = add(a: a, b: b)\nprint_1 = print(value: total)\n"
    );

    let (code, out, err) = run(&["source", &example("fork.score")]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "v = lit(value: 1)\nenrich = id()\naa = id()\np = print()\nq = print()\nv -> enrich<v|>\nv -> aa<v|>\nenrich -[*]-> p<value|>\naa -[*]-> q<value|>\n"
    );
}

#[test]
fn a_command_that_does_not_run_takes_no_run_flags() {
    // `graph --trace` used to be accepted and the flag quietly dropped, so the
    // command looked like it had honoured it. A flag is refused where it does
    // nothing, and the message says why: this command does not run the program.
    let sum = example("sum.score");
    for (cmd, flag) in [
        ("graph", "--trace"),
        ("source", "--journal=x.jsonl"),
        ("validate", "--in=n=1"),
        ("graph", "--resume=x.jsonl"),
        ("compile", "--trace"),
        ("needs", "--in=n=1"),
    ] {
        let (code, out, err) = run(&[cmd, &sum, flag]);
        assert_eq!(code, 2, "{cmd} {flag}: {err}");
        assert!(out.is_empty(), "{cmd} {flag} printed anyway:\n{out}");
        let named = flag.split('=').next().expect("flag");
        assert_eq!(
            err.trim_end(),
            format!("`{cmd}` takes no `{named}`: it does not run the program")
        );
    }
    // The same flags stay where they mean something.
    let (code, out, _) = run(&["run", &sum, "--trace"]);
    assert_eq!(code, 0);
    assert!(out.contains("total (add) -> 5"), "{out}");
}

#[test]
fn a_resume_takes_the_entry_from_the_journal() {
    // The header carries the value the run was given at its entry, which is what
    // makes a resume able to carry on without being told again — the entry node
    // never appears in the entries, so without the header there would be nothing
    // to give it.
    let path = tmp("entry_head.jsonl");
    let flag = format!("--journal={}", path.display());
    let entry = example("entry.score");
    let (code, out, err) = run(&["run", &entry, "--in", "budget=5", &flag]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.lines().count(), 4, "{out}");

    // Keep the header, drop the firings: everything has to run again, and the
    // only place the budget can come from is the header.
    let journal =
        score_core::journal::read(&std::fs::read(&path).expect("read")).expect("a journal");
    assert_eq!(
        journal.inputs.get("budget"),
        Some(&Value::Int(5)),
        "the header carries the entry"
    );
    let header_only = score_core::journal::cut(&std::fs::read(&path).expect("read"), 0);
    std::fs::write(&path, header_only).expect("write");

    let flag = format!("--resume={}", path.display());
    let (code, out, err) = run(&["run", &entry, &flag]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "resume: 0 records already done\nprint: 3\nprint: false\nok (5 steps, 0 skipped)\n"
    );
}

#[test]
fn a_run_is_the_same_run_twice() {
    // Same program, same entry, same run: not only the answer but the order of
    // the firings, which is what `--trace` exposes. `rand` is the one operator
    // that cannot promise this, and the set of examples that use it is asserted
    // so a second one cannot appear unnoticed.
    let dir = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .expect("examples directory")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".score"))
        .collect();
    names.sort();
    let mut unruly: Vec<String> = Vec::new();
    let mut compared = 0;
    for name in &names {
        let path = format!("{dir}/{name}");
        let src = std::fs::read_to_string(&path).expect("read the example");
        let mut args: Vec<String> = vec!["run".to_string(), path.clone(), "--trace".to_string()];
        for line in src.lines() {
            if let Some(start) = line.find("`# in ") {
                let inside = &line[start + 1..];
                let inside = inside.strip_suffix('`').expect("a backtick");
                let (who, value) = inside
                    .strip_prefix("# in ")
                    .and_then(|r| r.split_once(" = "))
                    .expect("`# in <name> = <value>`");
                args.push("--in".to_string());
                args.push(format!("{who}={value}"));
            }
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, once, err) = run(&refs);
        if name == "bound.score" {
            // The CLI's table is `std` plus the `rand` collection, and no
            // `recall`, so a step the language does not have fails at the
            // firing, in the table's words, naming the node. Running it twice is
            // not the question here.
            assert_ne!(code, 0, "{name}: a bound step ran anyway: {once}");
            assert!(err.contains("no method `recall`"), "{name}: {err}");
            assert!(err.contains("`hits`"), "{name}: {err}");
            continue;
        }
        assert_eq!(code, 0, "{name}: {err}");
        if src.contains("rand(") {
            unruly.push(name.clone());
            continue;
        }
        let (code, twice, err) = run(&refs);
        assert_eq!(code, 0, "{name}: {err}");
        assert_eq!(once, twice, "{name}: two runs of one program differ");
        compared += 1;
    }
    assert_eq!(compared, 45, "the corpus changed size: {compared} compared");
    assert_eq!(
        unruly,
        vec!["roll.score".to_string()],
        "who rolls dice moved"
    );
}

#[test]
fn the_command_line_brings_the_rand_collection() {
    // A collection is a layer the host stacks, and the CLI's stack carries it:
    // a file naming `rand.int` runs from the command line although the language
    // itself does not have it. The range is the promise, so the number is
    // checked against it rather than for a value a seeded generator happened to
    // give.
    let path = tmp("rand_cli.score");
    std::fs::write(&path, "n = rand.int(lo: 1, hi: 7)\nprint(value: n)\n").expect("write");
    let (code, out, err) = run(&["run", path.to_str().expect("path")]);
    assert_eq!(code, 0, "{err}");
    let printed = out
        .lines()
        .find(|l| l.starts_with("print: "))
        .unwrap_or_else(|| panic!("the program said nothing: {out}"));
    let n: i64 = printed
        .trim_start_matches("print: ")
        .parse()
        .unwrap_or_else(|_| panic!("not an Int: {printed}"));
    assert!((1..7).contains(&n), "outside `1..7`: {n}");
    assert!(out.contains("ok (2 steps"), "{out}");
}

#[test]
fn an_answer_written_as_json_is_read_back_by_the_command_line() {
    // `to_json` is called the way out: the README says a program's answer can be
    // read back by `--in`, and a variant comes out as
    // `{"variant":"Circle","fields":{"r":2}}`. That is a claim about two programs
    // and the command line between them, and nothing ran the pair.
    let make = tmp("json_out.score");
    std::fs::write(
        &make,
        "enum Shape {\n  Circle { r: Int }\n  Rect { w: Int, h: Int }\n}\n\n\
         c = Circle(r: 2)\nt = to_json(v: c)\nprint(value: t)\n",
    )
    .expect("write");
    let (code, out, err) = run(&["run", make.to_str().expect("path")]);
    assert_eq!(code, 0, "{err}");
    let json = out
        .lines()
        .find_map(|l| l.strip_prefix("print: "))
        .expect("a printed answer");
    assert_eq!(json, "{\"variant\":\"Circle\",\"fields\":{\"r\":2}}");

    // The answer goes back in, and comes back out unchanged: one encoding, both
    // directions.
    let read = tmp("json_in.score");
    std::fs::write(
        &read,
        "enum Shape {\n  Circle { r: Int }\n  Rect { w: Int, h: Int }\n}\n\n\
         input s: Shape\nt = to_json(v: s)\nprint(value: t)\n",
    )
    .expect("write");
    let (code, out, err) = run(&[
        "run",
        read.to_str().expect("path"),
        "--in",
        &format!("s={json}"),
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, format!("print: {json}\nok (2 steps, 0 skipped)\n"));

    // The fields are checked on the way in, so a variant with a hole is named.
    let (code, _, err) = run(&[
        "run",
        read.to_str().expect("path"),
        "--in",
        "s={\"variant\":\"Circle\",\"fields\":{}}",
    ]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        err.trim_end(),
        "run failed: `s` (line 6): `s.r` is missing: `Shape.Circle` declares it as Int"
    );
}

#[test]
fn a_value_on_the_command_line_is_read_the_way_a_value_is_written() {
    // `--in` takes a value in the language's own notation, and the tool explains
    // that notation when it cannot read one. The shapes a person actually types —
    // a negative number, a space at the end, something that is not a value at all,
    // a value with rubbish after it — were not in a test.
    let entry = example("entry.score");
    for good in ["budget=5", "budget=-3", "budget=5 "] {
        let (code, out, err) = run(&["run", &entry, "--in", good]);
        assert_eq!(code, 0, "{good}: {err}");
        assert!(out.ends_with("ok (5 steps, 0 skipped)\n"), "{good}: {out}");
    }

    // Nothing after the `=`: the value is missing, and that is what it says —
    // it used to answer by quoting the empty text, `` `` is not a value: a text is
    // written with quotes (`""`) ``, advice about a value that was never written.
    let (code, _, err) = run(&["run", &entry, "--in", "budget="]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(
        err.trim_end(),
        "--in budget: a value is missing: the text ends here"
    );
    // A list that stops early is a list that is not closed, not a word to quote.
    let (code, _, err) = run(&["run", &entry, "--in", "budget=[1,"]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.starts_with("--in budget: a list is not closed: `]` is missing"),
        "an open list is not a value: {err}"
    );

    // A value and then something else: the something else is named.
    let (code, _, err) = run(&["run", &entry, "--in", "budget=5x"]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(
        err.trim_end(),
        "--in budget: trailing text after the value: x"
    );

    // A value of the wrong type is the program's failure, not the command line's.
    let (code, _, err) = run(&["run", &entry, "--in", "budget=null"]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        err.trim_end(),
        "run failed: `budget` (line 4): `budget` is Int here, and this run gives it Unit"
    );
}

#[test]
fn the_journal_is_the_records_the_readme_describes() {
    // A journal is a file that outlives the run: it is read back by `--resume`,
    // carried to another machine, and read by whoever is looking. The README says
    // one record per firing, its fields fixed (`seq`, `node`, `port`, `op`,
    // `value`) behind a header carrying the format version and the graph
    // fingerprint — and no test had ever looked at the file.
    let path = tmp("journal_shape.scj");
    let (code, out, err) = run(&[
        "run",
        &example("sum.score"),
        "--journal",
        path.to_str().expect("path"),
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        format!(
            "print: 5\nok (4 steps, 0 skipped)\njournal: 4 records -> {}\n",
            path.display()
        )
    );
    let bytes = std::fs::read(&path).expect("journal");
    assert_eq!(&bytes[..4], b"SCRJ", "the file says what it is");
    assert_eq!(bytes[4], score_core::journal::VERSION);
    let j = score_core::journal::read(&bytes).expect("the journal reads back");
    assert_eq!(j.fired().len(), 4, "one record per firing");
    assert_eq!(
        j.fired()
            .iter()
            .map(|e| (e.seq, e.node.as_str(), e.op.as_str(), e.value.clone()))
            .collect::<Vec<_>>(),
        vec![
            (1, "a", "lit", Value::Int(2)),
            (2, "b", "lit", Value::Int(3)),
            (3, "total", "add", Value::Int(5)),
            (4, "print_1", "print", Value::Unit),
        ],
        "the fields a record has, in the order it has them"
    );

    // A program with an entry writes the value it was given into the header, which
    // is what a resume compares against to refuse a different entry.
    let path = tmp("journal_entry.scj");
    let (code, _, err) = run(&[
        "run",
        &example("entry.score"),
        "--in",
        "budget=5",
        "--journal",
        path.to_str().expect("path"),
    ]);
    assert_eq!(code, 0, "{err}");
    let j = score_core::journal::read(&std::fs::read(&path).expect("journal")).expect("a journal");
    assert_eq!(j.inputs.get("budget"), Some(&Value::Int(5)));
    assert_eq!(j.fired().len(), 5, "five firings");
}

#[test]
fn a_call_body_follows_its_call_one_frame_deeper() {
    // The trace of a recursion is the run as it nests: the call has no line of its
    // own, its body's firings follow indented two spaces a frame, and the same
    // nodes appear again at each depth. Nothing held the indentation to anything.
    let (code, out, err) = run(&["run", &example("recursion.score"), "--trace"]);
    assert_eq!(code, 0, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines.first().copied(),
        Some("five (lit) -> 5"),
        "the root frame comes first: {out}"
    );
    let indent = |l: &str| l.len() - l.trim_start().len();
    assert!(
        lines.iter().all(|l| indent(l) % 2 == 0),
        "a trace is indented two spaces a frame:\n{out}"
    );
    // Six calls deep — 5, 4, 3, 2, 1, 0 — and the deepest line is the body's own
    // node again, so the trace says how far the recursion went.
    let deepest = lines.iter().map(|l| indent(l)).max().expect("lines");
    assert_eq!(deepest, 12, "six calls, two spaces each:\n{out}");
    assert!(
        lines
            .iter()
            .any(|l| indent(l) == 12 && l.trim_start().starts_with("zero (lit)")),
        "the deepest frame is the body's first node:\n{out}"
    );
    // `ok (N steps)` counts the root frame only; the firings inside are in the
    // trace and not in this number.
    assert!(out.ends_with("ok (3 steps, 0 skipped)\n"), "{out}");
}

#[test]
fn the_needs_command_says_what_the_program_asks_for() {
    // The list a caller composes its layers against, written as a document rather
    // than a paragraph: this is the half of the tool a host actually reads. No
    // types — those are the caller's to declare, and `validate_with` reads them
    // back from the same interfaces.
    let one = "[{\"op\":\"recall\",\"ports\":[\"query\"],\"out\":\"out\"}]\n";
    let (code, out, err) = run(&["needs", &example("bound.score")]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, one);

    // A program that names nothing the language lacks asks for nothing — an empty
    // list, not a missing line.
    let (code, out, err) = run(&["needs", &example("sum.score")]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "[]\n");

    // The answer is about the graph, so a file of bytes gives the same one.
    let (code, bytes, err) = run_bytes(&["compile", &example("bound.score")]);
    assert_eq!(code, 0, "{err}");
    let path = tmp("bound.scg");
    std::fs::write(&path, &bytes).expect("write");
    let (code, out, err) = run(&["needs", path.to_str().expect("a path")]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, one);

    // More than one port on one name: the ports are one sorted list, not one per
    // mention.
    let many = tmp("two_ports.score");
    std::fs::write(&many, "hits = recall(query: \"q\", k: 2)\nhits -> print\n").expect("write");
    let (code, out, err) = run(&["needs", many.to_str().expect("a path")]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "[{\"op\":\"recall\",\"ports\":[\"k\",\"query\"],\"out\":\"out\"}]\n"
    );
}

#[test]
fn the_help_is_the_help() {
    // The flag list is the one place the tool explains itself, and it is read in a
    // hurry: what each command is, what each flag takes, which commands the flags
    // belong to, and what each exit code means. Word checks let a line go missing
    // without a word going missing, so the whole text is here.
    let (code, out, err) = run(&["--help"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "usage: score <validate|graph|needs|source|run|compile|journal> <file> [--in name=value] [--trace] [--journal <path>] [--resume <journal>] [--answer <token>=<value>] [--budget <n>] [--seed <n>] [--rotate <bytes>]\n       score compact <file> <journal> [--out <path>]\n\
         \n\
         \x20 validate  read the file and check it, then say how many nodes and edges it has\n\
         \x20 graph     the listing: nodes, edges, guards, def bodies, values as the reader writes them\n\
         \x20 needs     what the program asks the host for — name, ports, out port — as JSON\n\
         \x20 source    the graph again as text, not the file you gave (a program round-trips to the same graph)\n\
         \x20 run       run it; nothing is printed unless the program prints\n\
         \x20 compile   write the graph as bytes, which is what the engine reads\n\
         \x20 journal   a journal as JSON Lines, one object a firing, for reading or for `jq`\n\
         \x20 compact   a journal as one record: its state, and nothing that led to it\n\
         \n\
         \x20 --in name=value    the value the entry takes, written the way a value is written:\n\
         \x20                    \"text\", 5, [1, 2], {\"a\": 1}\n\
         \x20 --journal <path>   write every firing to a file (`none` writes no file)\n\
         \x20 --resume <path>    replay a journal and carry on from where it stopped\n\
         \x20 --answer <t>=<v>   answer the wait `t` (a run that stopped says which token)\n\
         \x20 --budget <n>       stop after `n` firings and keep the journal; no number, no stop\n\
         \x20 --seed <n>         seed the `rand` collection, so a run can be repeated\n\
         \x20 --rotate <bytes>   keep the journal in segments of about `bytes`, each resumable alone\n\
         \x20 --trace            print each firing as it happens\n\
         \n\
         those eight belong to `run`: a command that does not run the program refuses them.\n\
         \n\
         a file that begins with `SCRG` is already a graph; anything else is text to be read.\n\
         \n\
         exit 0: it worked. exit 1: the file or the program. exit 2: the command line.\n\
         \n\
         the surface a program is written in is README.md, \"Running the slice\".\n"
    );

    // What a bare command line gets is the help's first paragraph — the usage
    // block, now two lines because `compact` names two files — so the two
    // descriptions cannot drift apart.
    let usage = out.split("\n\n").next().expect("a usage block");
    let (code, printed, err) = run(&[]);
    assert_eq!(code, 2);
    assert!(printed.is_empty(), "{printed}");
    assert_eq!(err, format!("{usage}\n"));
}

#[test]
fn a_path_given_twice_is_a_mistake() {
    // `--in` refuses the same name twice because the second value would win and
    // the run would not be the one either flag asked for. A path is the same
    // question: two journal paths are two different files, and taking the last
    // one leaves the writer of the first believing it holds the run.
    let sum = example("sum.score");
    let one = tmp("twice_one.jsonl");
    let two = tmp("twice_two.jsonl");
    let a = format!("--journal={}", one.display());
    let b = format!("--journal={}", two.display());
    let (code, out, err) = run(&["run", &sum, &a, &b]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(err.trim_end(), "--journal is given twice");
    assert!(out.is_empty(), "the run happened anyway:\n{out}");
    assert!(!one.exists() && !two.exists(), "a journal was written");

    let a = format!("--resume={}", one.display());
    let b = format!("--resume={}", two.display());
    let (code, out, err) = run(&["run", &sum, &a, &b]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(err.trim_end(), "--resume is given twice");
    assert!(out.is_empty(), "the run happened anyway:\n{out}");
}

#[test]
fn every_example_runs() {
    // The examples are the language's worked answers, so each one has to run. A
    // program that declares an entry carries the value to run it with, in a
    // comment: `# in raw = "a:2:3"`. The directory is iterated rather than listed
    // here, so a new example cannot arrive unrunnable or unnoticed.
    let dir = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .expect("examples directory")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".score"))
        .collect();
    names.sort();
    assert_eq!(
        names.len(),
        47,
        "the corpus changed size, which is fine — change this number: {names:?}"
    );

    for name in &names {
        let path = format!("{dir}/{name}");
        let src = std::fs::read_to_string(&path).expect("read the example");
        let mut args: Vec<String> = vec!["run".to_string(), path.clone()];
        for line in src.lines() {
            let Some(start) = line.find("`# in ") else {
                continue;
            };
            let rest = &line[start + 1..];
            let inside = rest.strip_suffix('`').unwrap_or_else(|| {
                panic!("{name}: `# in` line does not end at a backtick: {line}")
            });
            let (who, value) = inside
                .strip_prefix("# in ")
                .and_then(|r| r.split_once(" = "))
                .unwrap_or_else(|| panic!("{name}: `# in <name> = <value>` expected: {line}"));
            args.push("--in".to_string());
            args.push(format!("{who}={value}"));
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, out, err) = run(&refs);
        if name == "bound.score" {
            // Same claim as above, from the other side: the CLI's table has no
            // `recall`, and says so at the firing rather than at the text.
            assert_ne!(code, 0, "{name} ran a bound step: {out}");
            assert!(
                format!("{err}{out}").contains("no method `recall`"),
                "{name}: {err}{out}"
            );
            continue;
        }
        assert_eq!(code, 0, "{name} did not run: {err}{out}");
        assert!(
            out.contains("ok (") || out.contains("waiting: "),
            "{name} ran but said nothing about how it ended: {out}"
        );

        // And what the journal is for: a finished run replayed is no firings at
        // all. Anything else means the journal dropped something and the second
        // run silently did the work again.
        let stamp = name.trim_end_matches(".score");
        let first = tmp(&format!("resume_{stamp}.jsonl"));
        let journal = format!("--journal={}", first.display());
        let (code, _, err) = run(&[refs.clone(), vec![&journal]].concat());
        assert_eq!(code, 0, "{name} did not write its journal: {err}");
        let flag = format!("--resume={}", first.display());
        let (code, out, err) = run(&[refs, vec![&flag]].concat());
        assert_eq!(code, 0, "{name} did not resume: {err}{out}");
        let replayed = out
            .lines()
            .find(|l| l.starts_with("ok ("))
            .unwrap_or_else(|| panic!("{name}: a resumed run said nothing about steps: {out}"));
        // Skipped may differ: a replay walks the arrivals again, and an edge
        // whose guard says no is counted as skipped a second time without
        // firing anything. What must not happen is a firing — and a `print` is
        // the visible half of one, so a finished journal must not print again.
        assert!(
            replayed.starts_with("ok (0 steps,"),
            "{name}: a finished journal replayed fired something:\n{out}"
        );
        assert!(
            !out.lines().any(|l| l.starts_with("print: ")),
            "{name}: a finished journal printed a second time:\n{out}"
        );
    }
}

#[test]
fn a_container_is_one_step() {
    // A def call shows its body indented, and so does a container now: an element
    // is a frame of its own, so its firings are steps of the run (ADR-0012 §4) and
    // the trace shows them. The container still appears once, as the node that
    // produced the list. `fold` is a chain — one element at a time, each one's
    // output the next one's accumulator — so its elements show the same way.
    let (code, out, err) = run(&["run", &example("containers.score"), "--trace"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "xs (range) -> [0, 1, 2, 3, 4]\nys (map) -> [1, 2, 3, 4, 5]\ntotal (fold) -> 15\nprint: [1, 2, 3, 4, 5]\nprint_1 (print) -> unit\nprint: 15\nprint_2 (print) -> unit\nok (5 steps, 0 skipped)\n"
    );
}

#[test]
fn the_count_is_the_program_s_own_graph_not_its_bodies() {
    // `validate` answers with two numbers, and a program that is mostly defs reads
    // as a lie unless the reader knows what is counted: `recursion.score` is three
    // nodes at the top and thirteen inside its two bodies (ten in `fact`, three in
    // `same`), and its only two edges live in a body. The listing shows where they
    // went, which is the useful answer.
    let src = example("recursion.score");
    let (code, out, err) = run(&["validate", &src]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "ok (3 nodes, 0 edges)\n");

    let (code, listing, err) = run(&["graph", &src]);
    assert_eq!(code, 0, "{err}");
    assert!(
        listing.contains("body of fact\n"),
        "the body is listed, so its nodes are not lost:\n{listing}"
    );
    for edge in ["base.out -> merged.x [*]", "rest.out -> merged.x [*]"] {
        assert!(
            listing.contains(edge),
            "the body's edges are in the listing: {edge}\n{listing}"
        );
    }
}

#[test]
fn the_graph_listing_is_the_graph() {
    // A listing a person reads: the fingerprint, the nodes with their ports and
    // arguments (`@name` is another node's output, not a literal), the edges.
    let sum = example("sum.score");
    let (code, out, err) = run(&["graph", &sum]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "graph fd2afd355b41f0df\nnodes\n  a  lit  .out: Int  (value=2)\n  b  lit  .out: Int  (value=3)\n  total  add  .out  (a=@a, b=@b)\n  print_1  print  .out  (value=@total)\nedges\n"
    );
}

#[test]
fn the_trace_says_which_node_fired_and_what_it_produced() {
    // The line is `node (op) -> value`, one per firing, in the order they fired.
    // A node that says something of its own has said it first: the text comes out
    // during the firing, and the line reports what the firing produced.
    let sum = example("sum.score");
    let (code, out, err) = run(&["run", &sum, "--trace"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "a (lit) -> 2\nb (lit) -> 3\ntotal (add) -> 5\nprint: 5\nprint_1 (print) -> unit\nok (4 steps, 0 skipped)\n"
    );
}

#[test]
fn an_input_value_is_asked_for_once_and_in_its_own_type() {
    // The entry is the one thing a run cannot invent, so it is the one flag a
    // person gets wrong quietly.
    let needs = tmp("needs.score");
    std::fs::write(&needs, "input n: Int\np = print()\nn -> p<value|>\n").expect("write");
    let path = needs.to_str().expect("path");

    let (code, out, err) = run(&["run", path]);
    assert_eq!(code, 1, "{err}");
    assert!(out.is_empty(), "the run started without its entry:\n{out}");
    assert_eq!(
        err.trim_end(),
        "run failed: `n` (line 1): is this program's input; this run gives it no value"
    );

    // Twice is a mistake about the command line, not about the program, so it
    // keeps the command line's exit code.
    let (code, _, err) = run(&["run", path, "--in", "n=1", "--in", "n=2"]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(err.trim_end(), "--in `n` is given twice");

    let (code, out, err) = run(&["run", path, "--in", "n=\"x\""]);
    assert_eq!(code, 1, "{err}");
    assert!(out.is_empty(), "{out}");
    assert_eq!(
        err.trim_end(),
        "run failed: `n` (line 1): `n` is Int here, and this run gives it Text"
    );

    let (code, out, err) = run(&["run", path, "--in", "n=2"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "print: 2\nok (1 steps, 0 skipped)\n");
}

#[test]
fn a_journal_from_another_program_is_refused() {
    let path = tmp("other.j");
    let _ = std::fs::remove_file(&path);
    let sum = example("sum.score");
    let flag = format!("--journal={}", path.display());
    let (code, _, err) = run(&["run", &sum, &flag]);
    assert_eq!(code, 0, "{err}");

    // A different program with the same shapes still is not the same graph.
    let other = tmp("other.score");
    std::fs::write(
        &other,
        "a = lit(value: 1)\nb = add(a: a, b: 1)\nprint(value: b)\n",
    )
    .expect("write");
    let flag = format!("--resume={}", path.display());
    let (code, _, err) = run(&["run", &other.display().to_string(), &flag]);
    // Refused as a run, not as a command line: the arguments were fine.
    assert_eq!(code, 1);
    assert!(err.contains("was written for graph"), "{err}");
    assert!(err.contains("this program is"), "{err}");
}

/// How far a run goes is the caller's number, not the engine's (ADR-0012 §5):
/// a program that never settles is something you can ask for, run for a while,
/// and stop — with the journal holding what happened.
#[test]
fn a_budget_stops_a_run_that_would_not_stop_by_itself() {
    let program = tmp("never.sc");
    std::fs::write(
        &program,
        "zero = lit(value: 0)\none = lit(value: 1)\nacc = add(b: one)\n\
         zero -> acc<a|>\nacc -[out >= 0]-> acc<a|>\n",
    )
    .expect("write");
    let program = program.to_str().expect("a path");
    let journal = tmp("never.scj");
    let journal = journal.to_str().expect("a path");

    let (code, out, err) = run(&[
        "run",
        program,
        "--budget",
        "5",
        "--journal",
        journal,
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("paused (5 firings"),
        "the run says it paused, not that it finished: {out}"
    );
    // Five firings and the header: the file is the run, so far.
    use score_core::journal::Recorder;
    let kept = score_core::journal::File::read(journal)
        .load()
        .expect("read")
        .expect("a journal")
        .records;
    assert_eq!(kept.len(), 5, "five firings were written");

    // A budget past the end is just a run: it finishes and says so the usual way.
    let (code, out, err) = run(&["run", &example("sum.score"), "--budget", "100"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("ok (4 steps"), "{out}");
}

/// `--journal none` is a policy, not a file called `none`: nothing is written and
/// nothing is claimed about a journal afterwards.
#[test]
fn a_run_may_keep_no_journal_at_all() {
    let (code, out, err) = run(&["run", &example("sum.score"), "--journal", "none"]);
    assert_eq!(code, 0, "{err}");
    assert!(!out.contains("journal:"), "nothing was kept: {out}");
    assert!(!std::path::Path::new("none").exists(), "a file called `none`");
}

/// A journal kept in segments: each one begins with the run's state, so the last
/// segment is a run in its own right — resume it and it carries on from there
/// rather than from the beginning (ADR-0012 §5).
#[test]
fn a_segment_journal_is_resumable_from_its_last_segment() {
    let program = tmp("segs.sc");
    std::fs::write(
        &program,
        "zero = lit(value: 0)\none = lit(value: 1)\nacc = add(b: one)\n\
         zero -> acc<a|>\nacc -[out < 40]-> acc<a|>\n",
    )
    .expect("write");
    let program = program.to_str().expect("a path");
    let prefix = tmp("segs");
    let prefix = prefix.to_str().expect("a path");
    for i in 1..200 {
        let _ = std::fs::remove_file(format!("{prefix}.{i}"));
    }

    let (code, out, err) = run(&["run", program, "--journal", prefix, "--rotate", "60"]);
    assert_eq!(code, 0, "{err}");
    let n: usize = out
        .split("journal: ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("the run says how many segments it wrote: {out}"));
    assert!(n > 1, "one segment is not a rotation: {out}");

    // The last one carries its own state, and says so on the first line.
    let last = format!("{prefix}.{n}");
    let (code, text, err) = run(&["journal", &last]);
    assert_eq!(code, 0, "{err}");
    assert!(
        text.lines().nth(1).unwrap_or("").contains("\"kind\":\"from\""),
        "a segment begins with the state: {text}"
    );

    // Resuming it finishes the ring: no replay of what came before, no error.
    let tail = format!("{prefix}.tail");
    let (code, out, err) = run(&["run", program, "--resume", &last, "--journal", &tail]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("ok ("), "the segment ran to its end: {out}");
}

/// A rotation and a budget together: the run stops where the caller said, and what
/// it wrote is still a set of segments — the last one resumes and goes on from
/// there, with the firing count starting where the caller's did not.
#[test]
fn a_rotated_journal_stops_at_the_budget_and_carries_on() {
    let program = tmp("segsbudget.sc");
    std::fs::write(
        &program,
        "zero = lit(value: 0)\none = lit(value: 1)\nacc = add(b: one)\n\
         zero -> acc<a|>\nacc -[out < 40]-> acc<a|>\n",
    )
    .expect("write");
    let program = program.to_str().expect("a path");
    let prefix = tmp("segsbudget");
    let prefix = prefix.to_str().expect("a path");
    for i in 1..200 {
        let _ = std::fs::remove_file(format!("{prefix}.{i}"));
    }

    let (code, out, err) = run(&[
        "run", program, "--journal", prefix, "--rotate", "40", "--budget", "7",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("paused (7 firings; "), "{out}");
    assert!(out.contains("segments of "), "it says what it wrote: {out}");

    let mut n = 0;
    for i in 1..200 {
        if !std::path::Path::new(&format!("{prefix}.{i}")).exists() {
            break;
        }
        n = i;
    }
    assert!(n > 1, "one segment is not a rotation: {n}");

    // The tail carries on: three more firings, into a journal of its own.
    let last = format!("{prefix}.{n}");
    let tail = format!("{prefix}.tail");
    let (code, out, err) = run(&[
        "run", program, "--resume", &last, "--budget", "3", "--journal", &tail,
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("paused (3 firings; "), "{out}");
    assert_eq!(
        score_core::journal::read(&std::fs::read(&tail).expect("read the tail"))
            .expect("the tail")
            .records
            .len(),
        4,
        "a header and three firings, not a replay of seven"
    );
}

/// A journal is history; a compacted journal is the state and nothing that led to
/// it. Resuming one is the same run the long one would have carried on as, and the
/// file is a header plus one record no matter how many firings came before.
#[test]
fn a_journal_can_be_compacted_to_its_state_alone() {
    let program = tmp("pack.sc");
    std::fs::write(
        &program,
        "zero = lit(value: 0)\none = lit(value: 1)\nacc = add(b: one)\n\
         zero -> acc<a|>\nacc -[out < 40]-> acc<a|>\n",
    )
    .expect("write");
    let program = program.to_str().expect("a path");
    let long = tmp("pack-long");
    let long = long.to_str().expect("a path");
    let packed = tmp("pack-packed");
    let packed = packed.to_str().expect("a path");
    let _ = std::fs::remove_file(long);
    let _ = std::fs::remove_file(packed);

    let (code, out, err) = run(&["run", program, "--journal", long, "--budget", "5"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("paused (5 firings"), "{out}");

    let (code, out, err) = run(&["compact", program, long, "--out", packed]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("compacted 5 records"), "{out}");

    let raw = std::fs::read(packed).expect("the compacted journal");
    let loaded = score_core::journal::read(&raw).expect("it is a journal");
    assert_eq!(loaded.records.len(), 1, "the state, and nothing else");
    assert!(
        matches!(loaded.records[0], score_core::journal::Record::From(_)),
        "one record: the segment's start"
    );

    // It carries on where the long journal stopped: three more firings.
    let tail = tmp("pack-tail");
    let tail = tail.to_str().expect("a path");
    let (code, out, err) = run(&[
        "run",
        program,
        "--resume",
        packed,
        "--budget",
        "3",
        "--journal",
        tail,
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("paused (3 firings"), "{out}");
    let tailed = score_core::journal::read(&std::fs::read(tail).expect("the tail"))
        .expect("a journal");
    assert_eq!(tailed.records.len(), 4, "a header and three firings");
}

/// The command line can now produce a run that stops to wait, because its stack has
/// a method that never answers on the spot (`ask`). That is the差 between "the engine
/// can wait" and "somebody uses it": the park, the token in the printout, the answer
/// that finishes the run, one round trip through the journal.
#[test]
fn a_run_can_stop_to_wait_and_the_answer_finishes_it() {
    let program = tmp("askwait.sc");
    std::fs::write(&program, "a = ask(q: \"who?\")\nprint(value: a)\n").expect("write");
    let program = program.to_str().expect("a path");
    let journal = tmp("askwait.jrn");
    let journal = journal.to_str().expect("a path");
    let _ = std::fs::remove_file(journal);

    let (code, out, err) = run(&["run", program, "--journal", journal]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("stopped ("), "not `ok`: it did not finish\n{out}");
    assert!(out.contains("suspended: 1"), "{out}");
    assert!(out.contains("key `who?`"), "the wait says what it waits for: {out}");
    assert!(out.contains("journal: 1 records"), "the park is in the file: {out}");

    let token = out
        .split("token ")
        .nth(1)
        .and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|t| t.parse::<usize>().ok())
        .expect("a token in the printout");

    let (code, out, err) = run(&[
        "run",
        program,
        "--resume",
        journal,
        "--answer",
        &format!("{token}=42"),
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("print: 42"), "{out}");
    assert!(out.contains("ok ("), "answered: {out}");
}

/// An answer the step cannot use is refused **before** anything is written down, so the
/// wait is still there to be answered again. That is the property a host in another process
/// depends on: a bad answer is a mistake, not a lost run.
#[test]
fn an_answer_of_the_wrong_type_is_refused_and_leaves_the_wait_answerable() {
    let program = tmp("asknum.sc");
    std::fs::write(
        &program,
        "a = ask(q: \"n?\")\ns = add(a: a, b: 1)\nprint(value: s)\n",
    )
    .expect("write");
    let program = program.to_str().expect("a path");
    let journal = tmp("asknum.jrn");
    let journal = journal.to_str().expect("a path");
    let _ = std::fs::remove_file(journal);

    let (code, out, err) = run(&["run", program, "--journal", journal]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("suspended: 1"), "{out}");
    let token = out
        .split("token ")
        .nth(1)
        .and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|t| t.parse::<usize>().ok())
        .expect("a token in the printout");

    let before = std::fs::read(journal).expect("the journal").len();
    let (code, out, err) = run(&[
        "run",
        program,
        "--resume",
        journal,
        "--answer",
        &format!("{token}=\"hello\""),
    ]);
    assert_ne!(code, 0, "a text where a number is used is a refusal: {out}");
    assert!(err.contains("add.a"), "it names the port: {err}");
    assert!(err.contains("Int") && err.contains("Text"), "{err}");
    assert_eq!(
        std::fs::read(journal).expect("the journal").len(),
        before,
        "a refused answer is not written down"
    );

    // And the same wait takes the right answer afterwards.
    let (code, out, err) = run(&[
        "run",
        program,
        "--resume",
        journal,
        "--answer",
        &format!("{token}=41"),
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("print: 42"), "{out}");
    assert!(out.contains("ok ("), "finished:\n{out}");
}

/// Two waits, one answer: the step that was answered finishes, the other is still waiting
/// and is still named — a host resumes one turn at a time, not all of them at once.
#[test]
fn answering_one_of_two_waits_finishes_only_that_one() {
    let program = tmp("asktwo.sc");
    std::fs::write(
        &program,
        "a = ask(q: \"first?\")\nb = ask(q: \"second?\")\nprint(value: a)\nprint(value: b)\n",
    )
    .expect("write");
    let program = program.to_str().expect("a path");
    let journal = tmp("asktwo.jrn");
    let journal = journal.to_str().expect("a path");
    let _ = std::fs::remove_file(journal);

    let (code, out, err) = run(&["run", program, "--journal", journal]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("suspended: 2"), "both are waiting:\n{out}");

    let tokens: Vec<u64> = out
        .match_indices("token ")
        .filter_map(|(i, _)| {
            out[i + 6..]
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|t| t.parse().ok())
        })
        .collect();
    assert_eq!(tokens.len(), 2, "two tokens: {out}");

    let (code, out, err) = run(&[
        "run",
        program,
        "--resume",
        journal,
        "--answer",
        &format!("{}={}", tokens[1], 7),
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("print: 7"), "the answered one ran:\n{out}");
    assert!(
        !out.contains("print: 1"),
        "the unanswered one did not:\n{out}"
    );
    assert!(out.contains("suspended: 1"), "one is still waiting:\n{out}");
    assert!(out.contains("first?"), "and it is the first:\n{out}");
}

/// An answer for a wait that is not there says so, and says which token — the number came
/// from somewhere else, and a run that quietly ignored it would hide the mistake.
#[test]
fn an_answer_to_a_wait_that_is_not_there_says_which_token() {
    let program = tmp("askone.sc");
    std::fs::write(&program, "a = ask(q: \"who?\")\nprint(value: a)\n").expect("write");
    let program = program.to_str().expect("a path");
    let journal = tmp("askone.jrn");
    let journal = journal.to_str().expect("a path");
    let _ = std::fs::remove_file(journal);

    let (code, _, err) = run(&["run", program, "--journal", journal]);
    assert_eq!(code, 0, "{err}");
    let before = std::fs::read(journal).expect("the journal").len();

    let (code, out, err) = run(&["run", program, "--resume", journal, "--answer", "9=5"]);
    assert_ne!(code, 0, "there is no such wait: {out}");
    assert!(err.contains("no step is waiting for token 9"), "{err}");
    assert_eq!(
        std::fs::read(journal).expect("the journal").len(),
        before,
        "and nothing was written"
    );
}

/// A run that uses `rand` can be repeated when the driver says where the sequence starts.
/// Without a seed two runs differ — that is the collection's business, not a defect — so
/// the promise worth pinning is the one `--seed` makes: same seed, same numbers.
#[test]
fn a_seeded_run_gives_the_same_numbers_twice() {
    let path = tmp("seeded_cli.score");
    std::fs::write(
        &path,
        "a = rand.int(lo: 1, hi: 1000)\nb = rand.int(lo: 1, hi: 1000)\nprint(value: a)\nprint(value: b)\n",
    )
    .expect("write");
    let twice: Vec<String> = (0..2)
        .map(|_| {
            let (code, out, err) = run(&["run", path.to_str().expect("path"), "--seed", "7"]);
            assert_eq!(code, 0, "{err}");
            out
        })
        .collect();
    assert_eq!(twice[0], twice[1], "the same seed, the same run");
    assert!(twice[0].contains("ok (4 steps"), "{}", twice[0]);

    // And a different seed is allowed to differ; what must not happen is `--seed`
    // being ignored, which would make the two calls above equal by accident.
    let (code, other, err) = run(&["run", path.to_str().expect("path"), "--seed", "8"]);
    assert_eq!(code, 0, "{err}");
    let numbers = |out: &str| -> Vec<String> {
        out.lines()
            .filter(|l| l.starts_with("print: "))
            .map(|l| l.to_string())
            .collect()
    };
    assert_ne!(
        numbers(&twice[0]),
        numbers(&other),
        "a different seed gives a different sequence (this is the only check that the \
         flag reaches the collection at all)"
    );
}
