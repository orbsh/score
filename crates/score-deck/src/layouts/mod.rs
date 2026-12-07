//! Layouts are a trait, so the picture can be changed without touching anything that
//! decides what the picture means.
//!
//! A layout owns three things and nothing else: the extent, where each node sits (a
//! rectangle, for a click or a test), and how to paint itself — including which token
//! is lit, which was skipped, where the playhead stands. Swapping it changes the
//! drawing and nothing else: the commands, the checker, the log and the table view
//! stay put.
//!
//! Two are here: [`railroad`] (the spine you read left to right) and [`force`] (a
//! field, for seeing shape rather than order).

use crate::deck::Deck;
use crate::layout::Tracks;
use crate::painter::{Painter, Point, Rect};

pub mod force;
pub mod railroad;

/// A node as it landed on the page: what a click finds under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub node: String,
    pub rect: Rect,
    /// The road was not taken: a layout is free to draw it as it likes, but it has to
    /// say so.
    pub skipped: bool,
}

/// What a layout is.
pub trait DeckLayout {
    fn name(&self) -> &'static str;

    /// The extent a host has to give it.
    fn size(&self) -> (f32, f32);

    fn places(&self) -> &[Place];

    /// Draw. Highlighting is part of drawing: a layout decides what "reached",
    /// "skipped" and "selected" look like in its own geometry.
    fn paint(&self, p: &mut dyn Painter, deck: &Deck);
}

/// The names, in the order a key cycles them.
pub const NAMES: [&str; 2] = ["railroad", "force"];

/// A layout with no window: the page decides its own size, which is what a test, an SVG
/// and every headless host want.
pub fn build(name: &str, t: &Tracks) -> Box<dyn DeckLayout> {
    build_in(name, t, None)
}

/// A layout that knows how much room it has. Only the railroad uses it today: a spine
/// wider than the window wraps into rows instead of being squeezed (1:1 is the smallest
/// type this tool draws, so shrinking a tall wide page is not a way out).
pub fn build_in(name: &str, t: &Tracks, viewport: Option<(f32, f32)>) -> Box<dyn DeckLayout> {
    match name {
        "force" => Box::new(force::Force::new(t, viewport)),
        _ => Box::new(railroad::Railroad::new(t, viewport)),
    }
}

/// The next layout's name.
pub fn next(name: &str) -> &'static str {
    let at = NAMES.iter().position(|n| *n == name).unwrap_or(0);
    NAMES[(at + 1) % NAMES.len()]
}

/// What is under a point, for a host that got a click.
pub fn hit(places: &[Place], at: Point) -> Option<&Place> {
    places.iter().find(|p| p.rect.contains(at))
}

/// What is under a point on SCREEN. The places are in page coordinates, so the click
/// goes through the camera first — the same camera `draw` painted through, which is
/// what keeps "what I point at" and "what gets selected" the same token.
pub fn hit_in(places: &[Place], view: crate::view::View, at: Point) -> Option<&Place> {
    hit(places, view.to_page(at))
}
