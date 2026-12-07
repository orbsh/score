// The bin is a host: it reads the two inputs (a graph, and a log or a run),
// opens a window, and hands both to the lib. It decides nothing itself.
//
//     deck examples/ring.scg
//     deck examples/ring.scg --journal run.jrn
//     deck examples/ring.scg --follow            (watch it run: entries arrive as they fire)
//     deck examples/ring.scg --svg ring.svg     (headless: writes the same picture)
//     deck examples/ring.scg --svg ring.svg --layout force    (the same log, a field)

use score_core::{Graph, exec, journal};
use score_deck::{Deck, host_egui::DeckApp};

fn main() -> eframe::Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: deck <graph.scg> [--journal FILE [--follow] | --follow] [--svg FILE] [--layout NAME]");
        std::process::exit(2);
    };

    let mut jpath = None;
    let mut svg = None;
    let mut layout = "railroad".to_string();
    let mut follow_it = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--journal" => jpath = args.next(),
            "--svg" => svg = args.next(),
            "--layout" => layout = args.next().unwrap_or(layout),
            "--follow" => follow_it = true,
            other => {
                eprintln!("unexpected argument `{other}`");
                std::process::exit(2);
            }
        }
    }

    let bytes = std::fs::read(&path).expect("read the graph");
    let graph = Graph::decode(&bytes).expect("decode the graph");

    let mut following = None;
    let entries = match jpath {
        // A journal another process is writing: the same window, filled as it arrives.
        Some(p) if follow_it => {
            following = Some(score_deck::follow::watch_journal(
                &p,
                std::time::Duration::from_millis(100),
            ));
            Vec::new()
        }
        Some(p) => {
            let raw = std::fs::read(&p).expect("read the journal");
            let j = journal::read(&raw).expect("decode the journal");
            j.check(graph.fingerprint())
                .expect("the journal belongs to this graph");
            j.fired()
        }
        // Nothing on disk: run it. Either the whole run first, or — with
        // `--follow` — in a thread of its own, so the window opens on an empty
        // log and fills as firings arrive. A replay, a run taken whole and a run
        // watched are the same list of entries (ADR-0002 §2).
        None if follow_it => {
            following = Some(score_deck::follow::follow(graph.clone()));
            Vec::new()
        }
        None => exec::run(&graph, true).expect("run").entries,
    };

    let deck = Deck::new(graph, entries);

    // A followed run is a window: a picture of it would be a picture of whatever
    // half had been written by the time the file was closed.
    if following.is_some() && svg.is_some() {
        eprintln!("--follow is a window; --svg draws a log that is already whole");
        std::process::exit(2);
    }

    // A picture without a display: the same draw code, to a file.
    if let Some(path) = svg {
        std::fs::write(path, score_deck::svg::to_svg_with(&deck, &layout)).expect("write the svg");
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_inner_size([1100.0, 700.0]),
        ..Default::default()
    };
    let app = DeckApp::new(deck);
    let app = match following {
        Some(rx) => app.following(rx),
        None => app,
    };
    eframe::run_native("deck", options, Box::new(|_cc| Ok(Box::new(app))))
}
