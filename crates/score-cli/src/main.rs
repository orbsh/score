use std::collections::BTreeMap;
use std::io::Write;
use std::process::ExitCode;

use score_core::{
    Graph, Value, codec, collections, exec, interface, journal, validate,
};
use score_core::journal::Recorder;
use score_lang::{parser, render};

mod wait;

const USAGE: &str = "usage: score <validate|graph|needs|source|run|compile|journal> <file> [--in name=value] [--trace] [--journal <path>] [--resume <journal>] [--answer <token>=<value>] [--budget <n>] [--seed <n>] [--rotate <bytes>]\n       score compact <file> <journal> [--out <path>]";

// `--help` is the one place the tool explains itself. It goes to stdout and
// exits 0, because asking is not a mistake; every other use of the command
// line that cannot be honoured goes to stderr and exits 2.
const HELP: &str = "\
usage: score <validate|graph|needs|source|run|compile|journal> <file> [--in name=value] [--trace] [--journal <path>] [--resume <journal>] [--answer <token>=<value>] [--budget <n>] [--seed <n>] [--rotate <bytes>]
       score compact <file> <journal> [--out <path>]

  validate  read the file and check it, then say how many nodes and edges it has
  graph     the listing: nodes, edges, guards, def bodies, values as the reader writes them
  needs     what the program asks the host for — name, ports, out port — as JSON
  source    the graph again as text, not the file you gave (a program round-trips to the same graph)
  run       run it; nothing is printed unless the program prints
  compile   write the graph as bytes, which is what the engine reads
  journal   a journal as JSON Lines, one object a firing, for reading or for `jq`
  compact   a journal as one record: its state, and nothing that led to it

  --in name=value    the value the entry takes, written the way a value is written:
                     \"text\", 5, [1, 2], {\"a\": 1}
  --journal <path>   write every firing to a file (`none` writes no file)
  --resume <path>    replay a journal and carry on from where it stopped
  --answer <t>=<v>   answer the wait `t` (a run that stopped says which token)
  --budget <n>       stop after `n` firings and keep the journal; no number, no stop
  --seed <n>         seed the `rand` collection, so a run can be repeated
  --rotate <bytes>   keep the journal in segments of about `bytes`, each resumable alone
  --trace            print each firing as it happens

those eight belong to `run`: a command that does not run the program refuses them.

a file that begins with `SCRG` is already a graph; anything else is text to be read.

exit 0: it worked. exit 1: the file or the program. exit 2: the command line.

the surface a program is written in is README.md, \"Running the slice\".
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut trace = false;
    let mut journal_out: Option<String> = None;
    let mut resume: Option<String> = None;
    let mut answer: Option<String> = None;
    let mut budget: Option<usize> = None;
    let mut seed: Option<u64> = None;
    let mut rotate: Option<usize> = None;
    let mut inputs: BTreeMap<String, Value> = BTreeMap::new();
    let mut positional: Vec<String> = Vec::new();
    // The flags that only mean something to a run. Collected as they are read so
    // that a command which does not run the program can say so afterwards: a
    // flag accepted where it does nothing is a run that looks like it did what
    // was asked.
    let mut run_flags: Vec<&'static str> = Vec::new();
    // Where a compacted journal goes. Its own list, because it belongs to
    // `compact`, not to a run.
    let mut pack_out: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        // `--flag=value` and `--flag value` both work. Anything else that looks
        // like a flag is refused rather than dropped as an argument: a flag the
        // tool silently ignores is worse than one it rejects, because the run
        // looks like it did what was asked.
        let (flag, inline) = match args[i].split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (args[i].clone(), None),
        };
        match flag.as_str() {
            "--help" | "-h" if inline.is_none() => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            // `--trace=x` says it takes no value; `--help=x` used to be reported
            // as an unknown flag, which is the one thing it is not.
            "--help" | "-h" => {
                eprintln!("`{flag}` takes no value");
                return ExitCode::from(2);
            }
            "--trace" if inline.is_none() => {
                trace = true;
                if !run_flags.contains(&"--trace") {
                    run_flags.push("--trace");
                }
            }
            "--trace" => {
                eprintln!("`--trace` takes no value");
                return ExitCode::from(2);
            }
            // Two paths for one run: the second would win and the run would not
            // be the one either flag asked for, which is the same reason `--in`
            // refuses a name twice.
            "--journal" => match take_path(&args, &mut i, "--journal", inline) {
                Some(_) if journal_out.is_some() => {
                    eprintln!("--journal is given twice");
                    return ExitCode::from(2);
                }
                Some(p) => {
                    journal_out = Some(p);
                    run_flags.push("--journal");
                }
                None => return ExitCode::from(2),
            },
            // How far a run goes is the host's decision, not the engine's
            // (ADR-0012 §5): a number stops the run where the caller asked, and
            // the journal keeps what happened, so a program that never settles
            // is something you can ask for and then stop.
            // A run that uses `rand` is only repeatable if the driver says where the
            // sequence starts: the seed is the caller's, like every other limit here.
            "--seed" => match take_path(&args, &mut i, "--seed", inline) {
                Some(_) if seed.is_some() => {
                    eprintln!("--seed is given twice");
                    return ExitCode::from(2);
                }
                Some(p) => match p.parse::<u64>() {
                    Ok(n) => seed = Some(n),
                    Err(_) => {
                        eprintln!("--seed wants a number, not `{p}`");
                        return ExitCode::from(2);
                    }
                },
                None => return ExitCode::from(2),
            },
            "--budget" => match take_path(&args, &mut i, "--budget", inline) {
                Some(_) if budget.is_some() => {
                    eprintln!("--budget is given twice");
                    return ExitCode::from(2);
                }
                Some(p) => match p.parse::<usize>() {
                    Ok(n) => {
                        budget = Some(n);
                        run_flags.push("--budget");
                    }
                    Err(_) => {
                        eprintln!("--budget wants a number of firings, not `{p}`");
                        return ExitCode::from(2);
                    }
                },
                None => return ExitCode::from(2),
            },
            // A segment size: the journal is kept in parts, and each new part
            // starts from the run's state, so any of them can be resumed on its
            // own (ADR-0012 §5).
            "--rotate" => match take_path(&args, &mut i, "--rotate", inline) {
                Some(_) if rotate.is_some() => {
                    eprintln!("--rotate is given twice");
                    return ExitCode::from(2);
                }
                Some(p) => match p.parse::<usize>() {
                    Ok(n) if n > 0 => {
                        rotate = Some(n);
                        run_flags.push("--rotate");
                    }
                    _ => {
                        eprintln!("--rotate wants a size in bytes, not `{p}`");
                        return ExitCode::from(2);
                    }
                },
                None => return ExitCode::from(2),
            },
            "--resume" => match take_path(&args, &mut i, "--resume", inline) {
                Some(_) if resume.is_some() => {
                    eprintln!("--resume is given twice");
                    return ExitCode::from(2);
                }
                Some(p) => {
                    resume = Some(p);
                    run_flags.push("--resume");
                }
                None => return ExitCode::from(2),
            },
            // The answer to a wait: `--answer 7=42`, where 7 is the token the
            // stopped run printed. Only a resume has anything to answer.
            "--answer" => {
                match take_path(&args, &mut i, "--answer", inline) {
                    Some(kv) => {
                        answer = Some(kv);
                        run_flags.push("--answer");
                    }
                    None => return ExitCode::from(2),
                }
            }
            // `compact`: where the one-record journal goes. Defaults to the file
            // being compacted plus `.packed`.
            "--out" => match take_path(&args, &mut i, "--out", inline) {
                Some(_) if pack_out.is_some() => {
                    eprintln!("--out is given twice");
                    return ExitCode::from(2);
                }
                Some(p) => pack_out = Some(p),
                None => return ExitCode::from(2),
            },
            // The program's entry, one value: `--in total=42`.
            "--in" => match take_path(&args, &mut i, "--in", inline) {
                Some(kv) => {
                    let Some((name, text)) = kv.split_once('=') else {
                        eprintln!("--in wants `name=value`, got `{kv}`");
                        return ExitCode::from(2);
                    };
                    match journal::value_text(text) {
                        Ok(v) => {
                            // Given twice, the second wins silently and the run
                            // is not the one either flag asked for.
                            if inputs.contains_key(name) {
                                eprintln!("--in `{name}` is given twice");
                                return ExitCode::from(2);
                            }
                            inputs.insert(name.to_string(), v);
                            run_flags.push("--in");
                        }
                        Err(e) => {
                            eprintln!("--in {name}: {e}");
                            return ExitCode::from(2);
                        }
                    }
                }
                None => return ExitCode::from(2),
            },
            other if other.starts_with("--") => {
                eprintln!("unknown flag `{other}`\n{USAGE}");
                return ExitCode::from(2);
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }
    if positional.len() < 2 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let cmd = &positional[0];
    // `compact` names two files — the program and the journal it compacts.
    let room = if cmd == "compact" { 3 } else { 2 };
    if positional.len() > room {
        eprintln!("unexpected argument `{}`", positional[room]);
        return ExitCode::from(2);
    }
    let path = &positional[1];
    // The command line is judged before the file is opened: a mistyped command
    // used to be reported after parsing — or, with a file that could not be
    // read, not at all, so a typo in the command came back as an error about a
    // program the reader never asked to run.
    if !matches!(
        cmd.as_str(),
        "validate" | "graph" | "needs" | "source" | "run" | "compile" | "journal" | "compact"
    ) {
        eprintln!("unknown command `{cmd}`");
        return ExitCode::from(2);
    }
    if cmd != "run"
        && let Some(flag) = run_flags.first()
    {
        eprintln!("`{cmd}` takes no `{flag}`: it does not run the program");
        return ExitCode::from(2);
    }
    if cmd != "compact" && pack_out.is_some() {
        eprintln!("`{cmd}` takes no `--out`");
        return ExitCode::from(2);
    }

    // `journal` is the one command whose file is not a program: it reads what a
    // run wrote and prints it in the readable form, so nothing is parsed and
    // nothing runs.
    if cmd == "journal" {
        let mut from = journal::File::read(path);
        let loaded = match from.load() {
            Ok(Some(v)) => v,
            Ok(None) => {
                eprintln!("bad journal {path}: it is empty");
                return ExitCode::FAILURE;
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        print!(
            "{}",
            journal::jsonl(loaded.graph.unwrap_or(0), &loaded.inputs, &loaded.records)
        );
        return ExitCode::SUCCESS;
    }

    // The stack the command line runs with: the language's operators plus the
    // `rand` collection and `ask` — the method that parks. A host composes its own
    // the same way, which is why nothing here is special — the flags and the
    // commands are the same whatever the stack holds.
    let methods = score_core::Methods::std()
        .layer(match seed {
            Some(n) => collections::Rand::seeded(n),
            None => collections::Rand::new(),
        })
        .layer(wait::Ask);

    // One reader for both faces: the engine's input is the graph, so a file that
    // begins with the magic is decoded and anything else is read as text. The
    // command line does not have to say which — the file does.
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut graph = if bytes.starts_with(codec::MAGIC) {
        match Graph::decode(&bytes) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("bad graph {path}: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        let src = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(_) => {
                eprintln!("{path}: not a graph, and not text either");
                return ExitCode::FAILURE;
            }
        };
        match parser::parse(&src) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("parse error: {e}");
                return ExitCode::FAILURE;
            }
        }
    };
    if let Err(e) = validate::validate_with(&mut graph, &methods) {
        eprintln!("invalid: {e}");
        return ExitCode::FAILURE;
    }

    match cmd.as_str() {
        // A long history is a long file, and nothing in this repository needs it
        // afterwards: what a later run needs is the state. So the journal is
        // replayed into an instance, the instance is asked for its state, and the
        // state is written as a one-record journal (ADR-0006 §4) — a segment of
        // length one, resumable and nothing else.
        "compact" => {
            let Some(journal_path) = positional.get(2) else {
                eprintln!("compact wants a journal: `score compact <program> <journal> [--out <path>]`");
                return ExitCode::from(2);
            };
            let raw = match std::fs::read(journal_path) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("cannot read {journal_path}: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let loaded = match journal::read(&raw) {
                Ok(j) => j,
                Err(e) => {
                    eprintln!("bad journal {journal_path}: {e}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(e) = loaded.check(graph.fingerprint()) {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
            // The same two things a `--resume` run needs: the values the journal
            // was started with, and the last number it used.
            let mut seed: BTreeMap<(String, String), Value> = BTreeMap::new();
            match exec::input_seed(&graph, &loaded.inputs) {
                Ok(given) => seed.extend(given),
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            }
            let seq_base = loaded
                .records
                .iter()
                .filter_map(|r| match r {
                    journal::Record::Fired(f) => Some(f.seq),
                    journal::Record::From(s) => Some(s.seq),
                    _ => None,
                })
                .max()
                .unwrap_or(0);
            let inst =
                match exec::resume_instance(&graph, &loaded.records, &seed, seq_base, &methods) {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("cannot replay {journal_path}: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let snap = match inst.snapshot() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("cannot compact {journal_path}: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let out = pack_out.unwrap_or_else(|| format!("{journal_path}.packed"));
            let written = (|| -> Result<usize, String> {
                let mut file = journal::File::create(&out)?;
                file.begin(graph.fingerprint(), &loaded.inputs)?;
                file.save(&[journal::Record::From(snap)])?;
                Ok(std::fs::metadata(&out)
                    .map(|m| m.len() as usize)
                    .unwrap_or(0))
            })();
            match written {
                Ok(bytes) => println!(
                    "compacted {} records into {out} ({bytes} bytes)",
                    loaded.records.len()
                ),
                Err(e) => {
                    eprintln!("cannot write {out}: {e}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        "validate" => {
            println!(
                "ok ({} nodes, {} edges)",
                graph.nodes.len(),
                graph.edges.len()
            );
            ExitCode::SUCCESS
        }
        "graph" => {
            print!("{}", render::graph_text(&graph));
            ExitCode::SUCCESS
        }
        "needs" => {
            // The list the caller composes its layers against. It is a description
            // of the program, not a claim about the world: nothing here says
            // whether anybody answers a name.
            println!("{}", interface::needs_json(&interface::needs(&graph)));
            ExitCode::SUCCESS
        }
        "source" => {
            print!("{}", render::source(&graph));
            ExitCode::SUCCESS
        }
        "compile" => {
            // The other half of "a file that begins with `SCRG` is a graph":
            // this is where such a file comes from.
            match std::io::stdout().write_all(&graph.encode()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("cannot write the graph: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "run" => {
            let mut seed: BTreeMap<(String, String), Value> = BTreeMap::new();
            // The entries the journal already holds: a resume replays their
            // deliveries, so they are kept in order rather than flattened into
            // values on slots.
            let mut back: Option<Vec<journal::Record>> = None;
            let mut done: Vec<journal::Record> = Vec::new();
            let mut seq_base = 0usize;
            if let Some(path) = &resume {
                // Read through the recorder, not around it: a journal is whatever
                // a backend hands back, and the file is today's only backend. From the
                // newest snapshot on — a snapshot supersedes what is before it, so
                // replaying a rotated run does not mean reading every segment.
                let mut from = journal::File::read(path);
                let loaded = match from.load_from(usize::MAX) {
                    Ok(Some(v)) => v,
                    Ok(None) => {
                        eprintln!("bad journal {path}: it is empty");
                        return ExitCode::FAILURE;
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::FAILURE;
                    }
                };
                if let Err(e) = loaded.check(graph.fingerprint()) {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
                let back_inputs = loaded.inputs;
                let records = loaded.records;
                for e in records.iter().filter_map(|r| match r {
                    journal::Record::Fired(e) => Some(e),
                    _ => None,
                }) {
                    match graph.node(&e.node) {
                        Some(n) if n.op == e.op => {}
                        Some(n) => {
                            eprintln!(
                                "the journal has `{}` as `{}`, but this graph has `{}`",
                                e.node, e.op, n.op
                            );
                            return ExitCode::FAILURE;
                        }
                        None => {
                            eprintln!(
                                "the journal has `{}`, which is not a node of this graph",
                                e.node
                            );
                            return ExitCode::FAILURE;
                        }
                    }
                    seq_base = seq_base.max(e.seq);
                }
                match exec::merge_inputs(&back_inputs, &inputs) {
                    Ok(both) => inputs = both,
                    Err(e) => {
                        eprintln!("run failed: {e}");
                        return ExitCode::FAILURE;
                    }
                }
                println!("resume: {} records already done", records.len());
                done = records.clone();
                back = Some(records);
            }

            // The journal is kept up to date as the run goes, not written once
            // at the end: a run that is killed halfway then leaves the entries it
            // did, and `--resume` carries on from there. Who keeps it is the
            // host's decision — a file here, nothing at all when no path was
            // given. The header goes in first, because an entry without one is
            // refused on the way back in; a path that cannot be written is found
            // here, before anything runs.
            // `none` is a journal policy, not a file called none: a run that
            // starts again from its own graph has nothing to keep.
            let keeping = matches!(journal_out.as_deref(), Some(path) if path != "none");
            let mut recorder: Box<dyn journal::Recorder> = match &journal_out {
                Some(_) if !keeping => Box::new(journal::Silent),
                Some(path) => match journal::File::create(path) {
                    Ok(f) => Box::new(f),
                    Err(e) => {
                        eprintln!("cannot write {path}: {e}");
                        return ExitCode::FAILURE;
                    }
                },
                None => Box::new(journal::Silent),
            };
            let wrote = match journal_out.as_deref() {
                Some("none") | None => "journal",
                Some(path) => path,
            };
            if let Err(e) = recorder
                .begin(graph.fingerprint(), &inputs)
                .and_then(|()| recorder.save(&done))
            {
                eprintln!("cannot write {wrote}: {e}");
                return ExitCode::FAILURE;
            }
            let mut feed = journal::Feed::new(recorder.as_mut());

            match exec::input_seed(&graph, &inputs) {
                Ok(given) => seed.extend(given),
                Err(e) => {
                    eprintln!("run failed: {e}");
                    return ExitCode::FAILURE;
                }
            }

            // Each entry reaches the file before the next step happens: that is
            // the whole point of journaling a run, and it is what makes a crash
            // recoverable rather than merely documented.
            // A yielded value is the run talking to whoever started it, and the
            // command line is that party: it is printed here, and it is a record
            // too, so a journal keeps it.
            // What the file holds is every record, not just the firings: a run
            // that parks before anything fires has a journal too, and saying
            // `0 records` about a file with a `park` in it is a lie.
            let written = std::cell::Cell::new(0usize);
            let mut keep = |r: &journal::Record| {
                if let journal::Record::Yield(y) = r {
                    println!("yield: {}", y.value);
                }
                written.set(written.get() + 1);
                feed.record(r);
            };
            // A segmented journal is driven one phase at a time, because a
            // segment boundary is where the state can be written down: when the
            // file in hand passes the size the caller gave, the next one starts
            // with `Instance::snapshot()` instead of with nothing (ADR-0012 §5).
            let run = if let Some(limit) = rotate {
                let prefix = match journal_out.as_deref() {
                    Some(p) if p != "none" => p.to_string(),
                    _ => {
                        eprintln!("--rotate needs --journal <prefix>: the segments are its `.1`, `.2`, …");
                        return ExitCode::from(2);
                    }
                };
                if back.is_some() {
                    eprintln!("--rotate starts a new journal: it has nothing to resume from");
                    return ExitCode::from(2);
                }
                let built = match answer.as_deref() {
                    Some(_) => {
                        eprintln!("--answer needs --resume: there is no other place the wait could be");
                        return ExitCode::from(2);
                    }
                    None => exec::Instance::new(
                        std::sync::Arc::new(graph.clone()),
                        &seed,
                        std::sync::Arc::new(methods.clone()),
                        seq_base,
                    ),
                };
                let mut inst = match built {
                    Ok(i) => i,
                    Err(e) => {
                        eprintln!("run failed: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                let mut segs = match journal::Segments::create(
                    &prefix,
                    limit,
                    graph.fingerprint(),
                    &inputs,
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("cannot write {prefix}: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                // The sink is the only thing the engine hands records to, so the
                // batch it fills is behind a `RefCell`: the closure stays alive
                // for the whole drive, the file is written between phases.
                let batch: std::cell::RefCell<Vec<journal::Record>> =
                    std::cell::RefCell::new(Vec::new());
                let mut sink = |r: &journal::Record| {
                    if let journal::Record::Yield(y) = r {
                        println!("yield: {}", y.value);
                    }
                    batch.borrow_mut().push(r.clone());
                };
                let mut stopped = None;
                loop {
                    if let Some(n) = budget
                        && inst.fires() >= n
                    {
                        stopped = Some(inst.fires());
                        break;
                    }
                    let phase = match inst.claim(&mut sink) {
                        Ok(Some(p)) => p,
                        Ok(None) => break,
                        Err(e) => {
                            eprintln!("run failed: {e}");
                            return ExitCode::FAILURE;
                        }
                    };
                    if let Err(e) = inst.submit(phase, trace, &mut sink) {
                        eprintln!("run failed: {e}");
                        return ExitCode::FAILURE;
                    }
                    // One phase is one batch: the file gets the whole turn at
                    // once, and the size is measured where it was written.
                    let mut turn = batch.borrow_mut();
                    if let Err(e) = segs.save(&turn) {
                        eprintln!("cannot write {prefix}: {e}");
                        return ExitCode::FAILURE;
                    }
                    turn.clear();
                    if segs.full()
                        && let Ok(snap) = inst.snapshot()
                        && let Err(e) = segs.next(graph.fingerprint(), &inputs, snap)
                    {
                        eprintln!("cannot write {prefix}: {e}");
                        return ExitCode::FAILURE;
                    }
                }
                let paths = segs.paths();
                match stopped {
                    Some(n) => {
                        println!(
                            "paused ({n} firings; {} segments of {prefix}, the last one resumable alone)",
                            paths.len()
                        );
                        return ExitCode::SUCCESS;
                    }
                    None if paths.len() == 1 => println!("journal: 1 segment -> {prefix}.1"),
                    None => println!("journal: {} segments -> {prefix}.1 …", paths.len()),
                }
                inst.run(trace, None)
            } else if let Some(n) = budget {
                let built = match (&answer, &back) {
                    (Some(spec), Some(records)) => match answer_to(spec) {
                        Ok((token, value)) => match exec::resume_instance(
                            &graph, records, &seed, seq_base, &methods,
                        ) {
                            Ok(mut inst) => match inst.answer(token, value, trace, &mut keep) {
                                Ok(()) => Ok(inst),
                                Err(e) => Err(e),
                            },
                            Err(e) => Err(e),
                        },
                        Err(e) => Err(e),
                    },
                    (Some(_), None) => {
                        eprintln!(
                            "--answer needs --resume: there is no other place the wait could be"
                        );
                        return ExitCode::FAILURE;
                    }
                    (None, Some(records)) => {
                        exec::resume_instance(&graph, records, &seed, seq_base, &methods)
                    }
                    (None, None) => exec::Instance::new(
                        std::sync::Arc::new(graph.clone()),
                        &seed,
                        std::sync::Arc::new(methods.clone()),
                        seq_base,
                    ),
                };
                match built {
                    Ok(mut inst) => match inst.run_at_most(Some(n), trace, &mut keep) {
                        // It finished before the budget: the ordinary ending,
                        // with the values in hand.
                        Ok(progress) if progress.finished => inst.run(trace, Some(&mut keep)),
                        Ok(progress) => {
                            drop(keep);
                            if let (Some(path), Some(e)) = (&journal_out, &feed.error) {
                                eprintln!("cannot write {path}: {e}");
                                return ExitCode::FAILURE;
                            }
                            if keeping {
                                println!(
                                    "paused ({} firings; the journal holds them — resume to go on)",
                                    progress.fires
                                );
                            } else {
                                println!(
                                    "paused ({} firings; no journal was kept, so nothing carries on)",
                                    progress.fires
                                );
                            }
                            return ExitCode::SUCCESS;
                        }
                        Err(e) => Err(e),
                    },
                    Err(e) => Err(e),
                }
            } else {
                match (&answer, &back) {
                // An answer needs a journal to answer into: the wait it names is
                // in the records, and the value joins them there.
                (Some(spec), Some(records)) => match answer_to(spec) {
                    Ok((token, value)) => match exec::resume_instance(
                        &graph, records, &seed, seq_base, &methods,
                    ) {
                        Ok(mut run) => {
                            match run.answer(token, value, trace, &mut keep) {
                                Ok(()) => run.run(trace, Some(&mut keep)),
                                Err(e) => Err(e),
                            }
                        }
                        Err(e) => Err(e),
                    },
                    Err(e) => Err(e),
                },
                (Some(_), None) => {
                    eprintln!("--answer needs --resume: there is no other place the wait could be");
                    return ExitCode::FAILURE;
                }
                (None, Some(records)) => exec::resume_with_live(
                    &graph, trace, records, &seed, seq_base, &methods, &mut keep,
                ),
                (None, None) => {
                    exec::run_from_methods_live(&mut graph, trace, &seed, seq_base, &methods, &mut keep)
                }
                }
            };
            drop(keep);
            if let (Some(path), Some(e)) = (&journal_out, &feed.error) {
                eprintln!("cannot write {path}: {e}");
                return ExitCode::FAILURE;
            }
            let run = match run {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("run failed: {e}");
                    return ExitCode::FAILURE;
                }
            };

            let mut all = done;
            all.extend(run.entries.iter().cloned().map(journal::Record::Fired));

            // `ok` is the word for a run that got to the end. One that stopped to
            // wait did not — the `suspended:` line below says where it stopped.
            println!(
                "{} ({} steps, {} skipped)",
                if run.suspended.is_empty() { "ok" } else { "stopped" },
                run.order.len(),
                run.skipped.len()
            );
            // A run ends when nothing fires; what is still holding an arrival is
            // the reason a program with no output had none.
            if !run.waiting.is_empty() {
                println!(
                    "waiting: {}",
                    run.waiting
                        .iter()
                        .map(|(n, why)| format!("`{n}` ({why})"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            // A run that stopped to wait is not a run that finished: saying so
            // is the difference between "nothing left to fire" and "nothing
            // left to fire yet".
            if !run.suspended.is_empty() {
                println!(
                    "suspended: {} — {}",
                    run.suspended.len(),
                    run.suspended
                        .iter()
                        .map(|w| format!("`{}` (token {}, key `{}`)", w.node, w.token, w.key))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            // Nothing was kept, nothing is claimed: `none` is a policy, not a
            // file that happens to be called none.
            match journal_out.as_deref() {
                Some("none") | None => {}
                // A segmented journal already said how many segments it wrote;
                // the name it was given is a prefix, not a file.
                Some(_) if rotate.is_some() => {}
                Some(path) => println!("journal: {} records -> {path}", written.get()),
            }
            ExitCode::SUCCESS
        }
        // The command was checked before the file was read.
        _ => unreachable!("the command line is checked before the file is opened"),
    }
}

fn take_path(args: &[String], i: &mut usize, flag: &str, inline: Option<String>) -> Option<String> {
    if let Some(v) = inline {
        return Some(v);
    }
    match args.get(*i + 1) {
        Some(p) if !p.starts_with("--") => {
            *i += 1;
            Some(p.clone())
        }
        _ => {
            eprintln!("`{flag}` needs a value");
            None
        }
    }
}

/// `--answer 7={"ok": 1}`: the token a stopped run printed, and the value.
fn answer_to(spec: &str) -> Result<(u64, Value), String> {
    let Some((token, text)) = spec.split_once('=') else {
        return Err(format!("--answer wants `token=value`, got `{spec}`"));
    };
    let token: u64 = token
        .trim()
        .parse()
        .map_err(|_| format!("`{token}` is not a token; a stopped run prints its own"))?;
    Ok((token, journal::value_text(text)?))
}
