//! Following a run as it happens.
//!
//! The deck can be handed a finished log, or it can watch one being written. Both
//! are the same list of entries (ADR-0002 §2), so following is only a matter of
//! who runs the graph: here it is a thread of its own, and what it fires arrives
//! on a channel the window drains once a frame.
//!
//! The engine side of this is not new: `run_from_methods_live` hands every firing
//! to a sink as it is written down, which is the same call the CLI uses to keep a
//! journal up to date. A run that fails says so on the same channel rather than
//! vanishing, because the refusal is what the window has to show.

use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver};

use score_core::{exec, Graph};

/// What arrives from the run: firings in order, then one end.
#[derive(Debug)]
pub enum Event {
    Fired(exec::Entry),
    /// The run is over. `Err` is the refusal as the engine words it, to be shown
    /// as-is — the deck does not reword what the checker or the run said.
    Done(Result<(), String>),
}

/// Start `graph` on its own thread; entries arrive on the returned channel as they
/// are fired, and the channel closes after the end.
pub fn follow(graph: Graph) -> Receiver<Event> {
    let (tx, rx) = mpsc::channel();
    let sink = tx.clone();
    std::thread::spawn(move || {
        // The stack is the one the CLI runs with: the operators plus `rand`. It is
        // built here rather than passed in because a method table is not the kind
        // of thing to move between threads when building it is a handful of arcs.
        let methods = score_core::Methods::std().layer(score_core::collections::Rand::new());
        let mut graph = graph;
        let end = exec::run_from_methods_live(
            &mut graph,
            false,
            &BTreeMap::new(),
            0,
            &methods,
            &mut |r: &score_core::journal::Record| {
                // Only firings are something to draw; a park would mean a step
                // waiting, and this host answers nothing.
                if let score_core::journal::Record::Fired(e) = r {
                    let _ = sink.send(Event::Fired(e.clone()));
                }
            },
        );
        let _ = tx.send(Event::Done(end.map(|_| ())));
    });
    rx
}

/// Watch a journal another process is writing, and hand its firings over on the same
/// channel a run in a thread uses — the window cannot tell the difference, which is the
/// point of ADR-0002 §2.
///
/// A file that is not there yet is waited for: the writer creates it with the header
/// before its first firing, and a window opened first should fill rather than refuse. A
/// record that is still being written is a wait too, never a half-parsed firing.
///
/// A tailed file announces no end — nothing in it says the run is over — so this channel
/// only closes when the window does.
pub fn watch_journal(path: &str, every: std::time::Duration) -> Receiver<Event> {
    let (tx, rx) = mpsc::channel();
    let path = path.to_string();
    std::thread::spawn(move || {
        let mut tail = score_core::journal::Tail::new();
        loop {
            std::thread::sleep(every);
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let arrived = match tail.feed(&bytes) {
                Ok(score_core::journal::Step::Nothing) => continue,
                Ok(score_core::journal::Step::More(new))
                | Ok(score_core::journal::Step::Replaced(new)) => new,
                Err(e) => {
                    let _ = tx.send(Event::Done(Err(e)));
                    return;
                }
            };
            for record in arrived {
                if let score_core::journal::Record::Fired(e) = record
                    && tx.send(Event::Fired(e)).is_err()
                {
                    return;
                }
            }
        }
    });
    rx
}
