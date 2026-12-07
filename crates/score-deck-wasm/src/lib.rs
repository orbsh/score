//! The page's half of the deck: four primitives out of wasm, and nothing else.
//!
//! What a host does is draw and translate keys. What a *page* has to be told is
//! "what to draw" in a form it can read without a binding generator, so the picture
//! crosses as one flat buffer built by `score_deck::host_canvas::picture`. Nothing
//! here parses text or names a DOM type: the graph and the journal are already binary
//! (`Graph::decode`, `journal::read`), so the page fetches two files, copies them into
//! wasm memory, and hands key codes over.
//!
//! This crate is the one place in the workspace allowed to say `#[no_mangle]`: the
//! workspace forbids `unsafe`, and an export is unsafe by definition. So this file
//! holds no decisions — every rule it applies lives in `score-deck`, and a rule that
//! shows up here belongs there ([ADR-0002](../../../docs/adr/0002-deck-one-crate-two-hosts.md) §1).

use std::cell::RefCell;

use score_deck::Command;
use score_deck::Deck;

thread_local! {
    /// The two files, one after the other: the page copies them in here.
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static DECK: RefCell<Option<Deck>> = const { RefCell::new(None) };
    static PICTURE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static WHY: RefCell<String> = const { RefCell::new(String::new()) };
    static VIEW: RefCell<(usize, bool)> = const { RefCell::new((0, false)) };
}

/// The two layouts, cycled by `l`; the table is a switch of its own, `t` — the same
/// two keys and the same split as the window (ADR-0002 §3.1, §8).
const VIEWS: [&str; 2] = ["railroad", "force"];

/// Room for the page to copy the files into. The buffer is reused, so the page
/// writes `graph_len + journal_len` bytes and then calls `deck_open`.
#[unsafe(no_mangle)]
pub extern "C" fn deck_in(len: usize) -> *mut u8 {
    INPUT.with(|i| {
        let mut i = i.borrow_mut();
        i.clear();
        i.resize(len, 0);
        i.as_mut_ptr()
    })
}

/// `0` means the deck is open. Anything else is a sentence, in `deck_why`.
#[unsafe(no_mangle)]
pub extern "C" fn deck_open(graph_len: usize, journal_len: usize) -> i32 {
    let opened = INPUT.with(|i| {
        let i = i.borrow();
        let graph = match score_core::Graph::decode(&i[..graph_len]) {
            Ok(g) => g,
            Err(e) => return Err(format!("the graph: {e}")),
        };
        let entries = if journal_len == 0 {
            Vec::new()
        } else {
            let raw = &i[graph_len..graph_len + journal_len];
            match score_core::journal::read(raw) {
                Ok(j) => match j.check(graph.fingerprint()) {
                    Ok(()) => j.fired(),
                    Err(e) => return Err(format!("the journal: {e}")),
                },
                Err(e) => return Err(format!("the journal: {e}")),
            }
        };
        Ok(Deck::new(graph, entries))
    });
    match opened {
        Ok(deck) => {
            DECK.with(|d| *d.borrow_mut() = Some(deck));
            0
        }
        Err(why) => {
            WHY.with(|w| *w.borrow_mut() = why);
            1
        }
    }
}

/// The picture in the view on screen; `deck_len` says how many bytes it is.
#[unsafe(no_mangle)]
pub extern "C" fn deck_render() -> *const u8 {
    let view = VIEW.with(|v| {
        let (i, table) = *v.borrow();
        if table { "table" } else { VIEWS[i % VIEWS.len()] }
    });
    let bytes = DECK.with(|d| {
        d.borrow()
            .as_ref()
            .map(|deck| score_deck::host_canvas::picture(deck, view))
            .unwrap_or_default()
    });
    PICTURE.with(|p| {
        let mut p = p.borrow_mut();
        *p = bytes;
        p.as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn deck_len() -> usize {
    PICTURE.with(|p| p.borrow().len())
}

/// Which layout the page is showing, as the name `score_deck::layouts::build` takes.
fn view_name() -> &'static str {
    VIEW.with(|v| {
        let (i, table) = *v.borrow();
        if table {
            "table"
        } else {
            VIEWS[i % VIEWS.len()]
        }
    })
}

/// The window told the page how big it is. Fit the drawing into it, never enlarging it:
/// 1:1 is the ceiling, and a small page is centred in whatever room there is.
#[unsafe(no_mangle)]
pub extern "C" fn deck_fit(width: f32, height: f32) -> i32 {
    let name = view_name();
    DECK.with(|d| {
        let mut d = d.borrow_mut();
        let Some(deck) = d.as_mut() else {
            return 0;
        };
        deck.viewport = Some((width, height));
        i32::from(deck.fit_page(name))
    })
}

/// Zoom about a point of the screen: whatever was under the pointer stays under it,
/// which is what makes a wheel feel like the picture grows rather than slides. The
/// camera clamps the result itself, so a host cannot zoom past 1:1 by asking.
#[unsafe(no_mangle)]
pub extern "C" fn deck_zoom_at(factor: f32, x: f32, y: f32) -> i32 {
    use score_deck::painter::Point;
    DECK.with(|d| {
        let mut d = d.borrow_mut();
        let Some(deck) = d.as_mut() else {
            return 0;
        };
        deck.view.zoom_about(Point::new(x, y), factor);
        1
    })
}

/// The canvas the page should be: the window it was told about, or the page itself when
/// nobody said. Read after `deck_fit`; the same two numbers the picture buffer starts with.
#[unsafe(no_mangle)]
/// The layout switch itself, on a deck the caller already holds: two statements, not one,
/// because `*v.borrow_mut() = (*v.borrow() + 1)` holds the mutable borrow while it reads.
/// The other diagram is a different size, so the camera it had was framed for a page that
/// is no longer there — re-frame, or half the new one sits off screen.
fn cycle_layout_in(deck: &mut Deck) -> i32 {
    let (now, table) = VIEW.with(|v| *v.borrow());
    VIEW.with(|v| *v.borrow_mut() = ((now + 1) % VIEWS.len(), table));
    deck.fit_page(view_name());
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn deck_cycle_layout() -> i32 {
    DECK.with(|d| match d.borrow_mut().as_mut() {
        Some(deck) => cycle_layout_in(deck),
        None => 0,
    })
}

/// `t`: the table is the other question about the same log, so it is a switch, not a
/// third layout — turning it off comes back to the layout you were on.
#[unsafe(no_mangle)]
pub extern "C" fn deck_table() -> i32 {
    let (now, table) = VIEW.with(|v| *v.borrow());
    VIEW.with(|v| *v.borrow_mut() = (now, !table));
    1
}

/// The log grew: the page re-read the journal and copies it in again. Only the
/// entries matter — the graph is the one the deck was opened with — and the rule for
/// where they land (and whether the playhead follows) is `Deck::extend`, the same
/// one the window uses when a run hands it firings.
#[unsafe(no_mangle)]
pub extern "C" fn deck_reload(len: usize) -> i32 {
    let fresh = INPUT.with(|i| {
        let i = i.borrow();
        let raw = &i[..len];
        match score_core::journal::read(raw) {
            Ok(j) => Some(j.fired()),
            Err(e) => {
                WHY.with(|w| *w.borrow_mut() = format!("the journal: {e}"));
                None
            }
        }
    });
    let Some(fresh) = fresh else {
        return 0;
    };
    DECK.with(|d| {
        let mut d = d.borrow_mut();
        let Some(deck) = d.as_mut() else {
            return 0;
        };
        i32::from(deck.reload(fresh))
    })
}

/// One key, as a page can send it: a character's code point, or one of the controls
/// a canvas knows about (8 backspace, 9 tab, 13 enter, 26 ctrl+z, 27 escape, 37/39
/// the arrows).
/// `1` means the picture changed.
#[unsafe(no_mangle)]
pub extern "C" fn deck_press(code: u32) -> i32 {
    let cmd = match code {
        8 => Some(Command::Backspace),
        9 => Some(Command::Next),
        13 => Some(Command::Commit),
        26 => Some(Command::Undo),
        27 => Some(Command::Cancel),
        37 => Some(Command::PlayheadPrev),
        39 => Some(Command::PlayheadNext),
        _ => None,
    };
    DECK.with(|d| {
        let mut d = d.borrow_mut();
        let Some(deck) = d.as_mut() else {
            return 0;
        };
        if let Some(cmd) = cmd {
            // Committing a search is also a request to SEE what it found: the camera
            // moves to the box the matches occupy, which is what makes a filter useful
            // on a page too big to read at once.
            let searching = deck.query.is_some();
            // The hits go away with the box that held them, so they are taken first.
            let found: Vec<String> = deck
                .hits
                .iter()
                .filter_map(|h| match h {
                    score_deck::deck::Selection::Node(n) => Some(n.clone()),
                    _ => None,
                })
                .collect();
            let changed = deck.handle(cmd);
            let fitted = searching
                && deck.query.is_none()
                && deck.fit_to_nodes(view_name(), &found);
            return i32::from(changed || fitted);
        }
        let Ok(c) = char::try_from(code) else {
            return 0;
        };
        // The keys that only mean something when nothing is being typed; the rest is
        // text, into whichever buffer is open.
        if !deck.typing() {
            let cmd = match c {
                '/' => Some(Command::OpenSearch),
                'r' => Some(Command::BeginRename),
                'n' => Some(Command::BeginNewNode),
                'e' => Some(Command::BeginNewEdge),
                _ => None,
            };
            if let Some(cmd) = cmd {
                return i32::from(deck.handle(cmd));
            }
            // `t` is the table: a fact about the log, not a key the deck owns
            // (ADR-0002 §8), so the page's half answers it — but here, because a
            // page has no way to say "and then redraw" on its own.
            // The two switches a host owns: `l` the layout, `t` the table
            // (ADR-0002 §3.1, §8). Both are the wasm host's state, not the deck's.
            if c == 'l' {
                return cycle_layout_in(deck);
            }
            if c == 't' {
                return deck_table();
            }
        }
        i32::from(deck.handle(Command::Char(c)))
    })
}

/// Why the last `deck_open` failed, if it did.
/// The camera's scale, for a probe: the page has no other way to see whether a wheel or
/// a search moved the view.
/// What is picked right now, as a node name (empty when nothing is), so a probe can see
/// whether a click landed.
#[unsafe(no_mangle)]
pub extern "C" fn deck_selected() -> *const u8 {
    let name = DECK.with(|d| {
        d.borrow().as_ref().and_then(|deck| match &deck.selection {
            Some(score_deck::deck::Selection::Node(n)) => Some(n.clone()),
            _ => None,
        })
    });
    let mut out = name.unwrap_or_default().into_bytes();
    out.push(0);
    let ptr = out.as_ptr();
    std::mem::forget(out);
    ptr
}

/// A click at a page point selects the token drawn there — the same camera the painter
/// used, so what a reader points at is what gets picked.
#[unsafe(no_mangle)]
pub extern "C" fn deck_click(x: f32, y: f32) -> i32 {
    use score_deck::painter::Point;
    let name = view_name();
    DECK.with(|d| {
        let mut d = d.borrow_mut();
        let Some(deck) = d.as_mut() else {
            return 0;
        };
        i32::from(deck.click_at(name, Point::new(x, y)))
    })
}

/// Which layout the page is showing — `railroad` or `force`, or `table` — for a probe that
/// has to name what it just switched to.
#[unsafe(no_mangle)]
pub extern "C" fn deck_layout() -> *const u8 {
    let name = view_name();
    let mut out = name.as_bytes().to_vec();
    out.push(0);
    let ptr = out.as_ptr();
    std::mem::forget(out);
    ptr
}

#[unsafe(no_mangle)]
pub extern "C" fn deck_scale() -> f32 {
    DECK.with(|d| d.borrow().as_ref().map(|d| d.view.scale).unwrap_or(-1.0))
}

/// The camera's origin, x then y, for the same reason.
#[unsafe(no_mangle)]
pub extern "C" fn deck_origin(which: i32) -> f32 {
    DECK.with(|d| {
        d.borrow()
            .as_ref()
            .map(|d| if which == 0 { d.view.origin.x } else { d.view.origin.y })
            .unwrap_or(f32::NAN)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn deck_why() -> *const u8 {
    WHY.with(|w| w.borrow().as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn deck_why_len() -> usize {
    WHY.with(|w| w.borrow().len())
}
