// The bin is a host: it reads the two inputs (a graph, and a log or a run),
// opens a window, and hands both to the lib. It decides nothing itself.
//
//     deck examples/ring.scg
//     deck examples/ring.scg --journal run.jrn
//     deck examples/ring.scg --svg ring.svg     (headless: writes the same picture)

use score_core::{Graph, exec, journal};
use score_deck::{Deck, host_egui::DeckApp};

fn main() -> eframe::Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: deck <graph.scg> [--journal FILE]");
        std::process::exit(2);
    };

    let mut jpath = None;
    let mut svg = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--journal" => jpath = args.next(),
            "--svg" => svg = args.next(),
            other => {
                eprintln!("unexpected argument `{other}`");
                std::process::exit(2);
            }
        }
    }

    let bytes = std::fs::read(&path).expect("read the graph");
    let graph = Graph::decode(&bytes).expect("decode the graph");

    let entries = match jpath {
        Some(p) => {
            let raw = std::fs::read(&p).expect("read the journal");
            let j = journal::read(&raw).expect("decode the journal");
            j.check(graph.fingerprint())
                .expect("the journal belongs to this graph");
            j.entries
        }
        // No log: run it once. The deck does not care which — a replay and a
        // fresh run are the same list of entries (ADR-0002 §2).
        None => exec::run(&graph, true).expect("run").entries,
    };

    let deck = Deck::new(graph, entries);

    // A picture without a display: the same draw code, to a file.
    if let Some(path) = svg {
        std::fs::write(path, score_deck::svg::to_svg(&deck)).expect("write the svg");
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_inner_size([1100.0, 700.0]),
        ..Default::default()
    };
    eframe::run_native(
        "deck",
        options,
        Box::new(|_cc| Ok(Box::new(DeckApp::new(deck)))),
    )
}
