//! score-deck: the viewer.
//!
//! Two inputs and nothing else: a graph and a log (`Entry` per firing). Everything
//! that can be decided from those two is decided here, in plain Rust — the lane a
//! node sits in, the column a firing lands in, what the search filter selects, what
//! a key does. A host only draws four primitives (rect, line, arc, text) and turns
//! its own events into `Command`s.
//!
//! Why the split is worth it: the browser and the native window disagree about
//! fonts, DPI and event loops, and agree about everything that matters. So the
//! tests run on the layout and on the command sequence, never on pixels
//! ([ADR-0002](../../docs/adr/0002-deck-one-crate-two-hosts.md) §后果).
//!
//! Nothing here knows about the executor: whoever produced the log is irrelevant.
//! `follow` is the one exception, and it is named after its job: it starts a run
//! and hands the firings over, so that a window can watch instead of replay.

pub mod deck;
pub mod draw;
pub mod follow;
pub mod host_canvas;
#[cfg(feature = "egui")]
pub mod host_egui;
pub mod layout;
pub mod layouts;
pub mod painter;
pub mod rr;
pub mod svg;
pub mod table;
pub mod view;

pub use deck::{Command, Deck, End, Port, Selection};
pub use layout::{Arm, Step, Tracks, tracks};
pub use layouts::{DeckLayout, Place};
pub use painter::{Align, Color, Painter, Point, Record, Rect, Shape};
pub use table::{Row, Table, table};
