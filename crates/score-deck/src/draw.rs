//! Drawing, shared by the hosts: same shapes in the same order, so a window, a
//! canvas and an SVG look like one tool.
//!
//! The picture is a railroad diagram, because that is what a program looks like when
//! it is read rather than computed: a spine you follow left to right, the roads not
//! taken hanging below the step that chose, and a loop drawn as a rail that returns
//! under the step it repeats. Everything here is `Painter` calls — four primitives —
//! which is why the tests can count shapes instead of diffing pixels.

use crate::deck::Deck;
use crate::painter::{Align, Color, Painter, Point, Rect};
use crate::table::Table;

pub const BG: Color = Color::rgb(0xf4, 0xf1, 0xec);
pub const LANE: Color = Color::rgb(0xee, 0xea, 0xe2);
pub const BLOCK: Color = Color::rgb(0xf0, 0xf3, 0xc8);
pub const STROKE: Color = Color::rgb(0x1a, 0x18, 0x14);
pub const TEXT: Color = Color::rgb(0x1a, 0x18, 0x14);
pub const FIRED: Color = Color::rgb(0x14, 0x12, 0x10);
pub const SELECT: Color = Color::rgb(0x1b, 0x6f, 0xb3);
pub const WIRE: Color = Color::rgb(0x11, 0x0f, 0x0d);
pub const BACK: Color = Color::rgb(0x6b, 0x5b, 0x95);
pub const PLAYHEAD: Color = Color::rgb(0xd9, 0x48, 0x0f);
pub const REFUSE: Color = Color::rgb(0xb3, 0x26, 0x1e);
/// The 15px grid their stylesheet paints behind the diagram.
pub const GRID: Color = Color::rgb(0x1e, 0x1e, 0x1e);

const FONT: f32 = 13.0;

/// Draw whatever layout was built. The geometry and the highlighting are the
/// layout's business ([`crate::layouts::DeckLayout`]); this only adds the one line
/// every layout shows the same way: the checker's refusal.
pub fn draw(p: &mut dyn Painter, deck: &Deck, l: &dyn crate::layouts::DeckLayout) {
    // The camera is applied here, once: a layout thinks in page coordinates and every
    // host then receives screen ones, so a window, an SVG and the canvas cannot
    // disagree about where a token is.
    let mut scaled = crate::view::Scaled {
        view: deck.view,
        inner: p,
    };
    let p = &mut scaled;
    l.paint(p, deck);
    let (_, h) = l.size();
    if let Some(m) = &deck.message {
        p.text(Point::new(12.0, h - 8.0), FONT, Align::Left, REFUSE, m);
    } else if let Some(note) = &deck.draft {
        // Not a refusal: the graph is on screen, half-built, and this is what the
        // checker would say about it as it stands (ADR-0002 §6).
        p.text(
            Point::new(12.0, h - 8.0),
            FONT,
            Align::Left,
            REFUSE,
            &format!("draft: {note}"),
        );
    }
}

/// The size the table is drawn at. A host needs it before it draws, the same way it
/// needs a layout's `size()` before it can place a canvas.
pub fn table_size(t: &Table) -> (f32, f32) {
    let row_h = 22.0;
    let col_w = 96.0;
    let name_w = 140.0;
    (
        name_w + col_w * t.columns.len() as f32 + 24.0,
        row_h * (t.rows.len() as f32 + 1.0) + 24.0,
    )
}

/// The table view: rows are nodes, columns are firings.
pub fn draw_table(p: &mut impl Painter, t: &Table) {
    let row_h = 22.0;
    let col_w = 96.0;
    let name_w = 140.0;
    let (width, height) = table_size(t);

    p.rect(Rect::new(0.0, 0.0, width, height), BG, None);

    for (c, seq) in t.columns.iter().enumerate() {
        p.text(
            Point::new(name_w + c as f32 * col_w + 8.0, 24.0),
            FONT,
            Align::Left,
            FIRED,
            &seq.to_string(),
        );
    }

    for (r, row) in t.rows.iter().enumerate() {
        let y = 24.0 + (r as f32 + 1.0) * row_h;
        p.text(Point::new(12.0, y), FONT, Align::Left, TEXT, &row.node);
        for (i, cell) in row.cells.iter() {
            p.text(
                Point::new(name_w + *i as f32 * col_w + 8.0, y),
                FONT,
                Align::Left,
                TEXT,
                &cell.value,
            );
        }
    }
}

/// Where the search box goes: the host has to put a text field somewhere, and the
/// top of the rail is the one place that is always empty.
pub fn search_box(l: &dyn crate::layouts::DeckLayout) -> Rect {
    let (w, _) = l.size();
    Rect::new(30.0, 6.0, 320.0f32.min(w - 60.0), 24.0)
}

/// The size a step's token is drawn at — exposed so a host can make its hit areas
/// agree with the picture.
pub fn token_height() -> f32 {
    44.0
}
