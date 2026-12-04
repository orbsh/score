//! Drawing, shared by both hosts: same shapes in the same order, so a native window
//! and a canvas look like the same tool with different fonts.
//!
//! The drawing is a pure walk over the layout. It does not measure text (the host
//! does), does not know about DPI, and never touches an event: everything here is
//! `Painter` calls, which is why the tests can count them.

use crate::deck::{Deck, Selection};
use crate::layout::{BLOCK_H, BLOCK_W, Layout};
use crate::painter::{Align, Color, Painter, Point, Rect};
use crate::table::Table;

pub const BG: Color = Color::rgb(0x14, 0x16, 0x1a);
pub const LANE: Color = Color::rgb(0x1c, 0x1f, 0x26);
pub const BLOCK: Color = Color::rgb(0x24, 0x28, 0x31);
pub const STROKE: Color = Color::rgb(0x3a, 0x40, 0x4d);
pub const TEXT: Color = Color::rgb(0xe6, 0xe9, 0xef);
pub const FIRED: Color = Color::rgb(0x5b, 0xa8, 0xff);
pub const SELECT: Color = Color::rgb(0xff, 0xd0, 0x66);
pub const WIRE: Color = Color::rgb(0x5a, 0x63, 0x73);
pub const BACK: Color = Color::rgb(0xb0, 0x7f, 0xe0);
pub const PLAYHEAD: Color = Color::rgb(0xff, 0xa8, 0x3d);

const DIM: f32 = 0.38;
const FONT: f32 = 13.0;

/// Where a wire goes, as axis-aligned segments plus the point it enters.
///
/// It is a separate function because it is the part that can be wrong in a way a
/// picture only hints at: an orthogonal run along a lane's middle passes through the
/// blocks in that lane, and then a fan-out reads as a chain. Exposed so a test can
/// assert no segment crosses a block.
pub fn wire_path(from: Rect, to: Rect) -> (Vec<(Point, Point)>, Point) {
    let sx = from.center().x;
    let tx = to.center().x;
    let same_lane = (from.y - to.y).abs() < 1.0;
    let mut segs = Vec::new();

    let (y, head) = if same_lane {
        let y = from.y - 10.0;
        segs.push((Point::new(sx, from.y), Point::new(sx, y)));
        (y, 1.0)
    } else if to.y > from.y {
        let y = (from.y + from.h + to.y) / 2.0;
        segs.push((Point::new(sx, from.y + from.h), Point::new(sx, y)));
        (y, 1.0)
    } else {
        let y = (to.y + to.h + from.y) / 2.0;
        segs.push((Point::new(sx, from.y), Point::new(sx, y)));
        (y, -1.0)
    };

    segs.push((Point::new(sx, y), Point::new(tx, y)));
    let entry = if same_lane || head > 0.0 {
        Point::new(tx, to.y)
    } else {
        Point::new(tx, to.y + to.h)
    };
    segs.push((Point::new(tx, y), entry));
    (segs, entry)
}

/// The track view: lanes, wires, blocks, the playhead.
pub fn draw(p: &mut impl Painter, deck: &Deck, l: &Layout) {
    p.rect(Rect::new(0.0, 0.0, l.width, l.height), BG, None);

    for lane in 0..l.lanes {
        let y = l.y_at(lane);
        p.rect(Rect::new(0.0, y - 9.0, l.width, BLOCK_H + 18.0), LANE, None);
        p.text(
            Point::new(6.0, y + 2.0),
            9.0,
            Align::Left,
            TEXT.dim(0.25),
            &lane.to_string(),
        );
    }

    // The horizontal axis is the log, so it gets ticks and numbers: without them a
    // reader sees a graph, not a graph over time.
    for column in 0..l.columns {
        let x = l.x_at(column);
        p.line(
            Point::new(x - 2.0, 0.0),
            Point::new(x - 2.0, l.height),
            TEXT.dim(0.06),
            1.0,
        );
        p.text(
            Point::new(x + 2.0, 8.0),
            9.0,
            Align::Left,
            TEXT.dim(0.3),
            &column.to_string(),
        );
    }

    // Wires first, so blocks sit on top of them.
    for w in &l.wires {
        let (Some(a), Some(b)) = (l.blocks.get(&w.from.0), l.blocks.get(&w.to.0)) else {
            continue;
        };
        let from = a.rect();
        let to = b.rect();
        let start = Point::new(from.x + from.w, from.center().y);
        if w.from.0 == w.to.0 {
            // A ring: a C on the right of its own block, with an arrow back in at the
            // top. The head is what stops it from reading as decoration.
            let c = Point::new(start.x + 6.0, from.center().y);
            p.arc(c, 24.0, -0.25, 0.25, BACK, 1.5);
            let entry = Point::new(c.x, c.y - 24.0);
            p.line(entry, Point::new(entry.x - 7.0, entry.y + 4.0), BACK, 1.5);
            p.line(entry, Point::new(entry.x + 1.0, entry.y + 6.0), BACK, 1.5);
        } else if w.back {
            // A back edge between two blocks goes under the lanes and comes up.
            let y = to.y + to.h + 12.0;
            p.line(start, Point::new(start.x + 12.0, start.y), BACK, 1.5);
            p.line(
                Point::new(start.x + 12.0, start.y),
                Point::new(start.x + 12.0, y),
                BACK,
                1.5,
            );
            p.line(
                Point::new(start.x + 12.0, y),
                Point::new(to.x + 20.0, y),
                BACK,
                1.5,
            );
            p.line(
                Point::new(to.x + 20.0, y),
                Point::new(to.x + 20.0, to.y + to.h),
                BACK,
                1.5,
            );
        } else {
            // Orthogonal routing through the empty band between lanes.
            let (segs, entry) = wire_path(from, to);
            for (a, b) in segs {
                p.line(a, b, WIRE, 1.5);
            }
            let head = if entry.y <= to.y + 1.0 { 1.0 } else { -1.0 };
            p.line(
                entry,
                Point::new(entry.x - 4.0, entry.y - 7.0 * head),
                WIRE,
                1.5,
            );
            p.line(
                entry,
                Point::new(entry.x + 4.0, entry.y - 7.0 * head),
                WIRE,
                1.5,
            );
            p.rect(
                Rect::new(entry.x - 2.0, entry.y - 2.0, 4.0, 4.0),
                WIRE,
                None,
            );
        }
    }

    for block in l.blocks.values() {
        let r = block.rect();
        let selected = deck.selection.as_ref() == Some(&Selection::Node(block.node.clone()));
        let stroke = if selected {
            Some((SELECT, 2.0))
        } else if block.fired() {
            Some((FIRED, 1.5))
        } else {
            Some((STROKE, 1.0))
        };
        let fill = if block.fired() { BLOCK } else { BLOCK.dim(DIM) };
        p.rect(r, fill, stroke);
        let ink = if block.fired() { TEXT } else { TEXT.dim(DIM) };
        p.text(
            Point::new(r.x + 10.0, r.center().y - 7.0),
            FONT,
            Align::Left,
            ink,
            &block.node,
        );
        p.text(
            Point::new(r.x + 10.0, r.center().y + 8.0),
            10.0,
            Align::Left,
            ink.dim(0.6),
            &block.op,
        );
        // Repeat firings are ticks along the bottom edge: a ring that fired five
        // times shows five marks without drawing five blocks.
        if block.fires.len() > 1 {
            for (i, _) in block.fires.iter().enumerate().skip(1) {
                let x = r.x + 8.0 + i as f32 * 6.0;
                p.line(
                    Point::new(x, r.y + r.h - 5.0),
                    Point::new(x, r.y + r.h - 1.0),
                    FIRED,
                    1.5,
                );
            }
        }
    }

    // The time cursor is a column, not a focus: it can sit between blocks.
    let x = l.x_at(deck.playhead);
    p.line(
        Point::new(x - 1.0, 0.0),
        Point::new(x - 1.0, l.height),
        PLAYHEAD,
        2.0,
    );
    p.text(
        Point::new(x + 6.0, 12.0),
        FONT,
        Align::Left,
        PLAYHEAD,
        &format!("seq {}", deck.playhead),
    );

    // The message line: the checker's own words when an edit was refused.
    if let Some(m) = &deck.message {
        p.text(
            Point::new(12.0, l.height - 10.0),
            FONT,
            Align::Left,
            Color::rgb(0xff, 0x7b, 0x72),
            m,
        );
    }
}

/// The table view: rows are nodes, columns are firings.
pub fn draw_table(p: &mut impl Painter, t: &Table) {
    let row_h = 22.0;
    let col_w = 96.0;
    let name_w = 140.0;
    let width = name_w + col_w * t.columns.len() as f32 + 24.0;
    let height = row_h * (t.rows.len() as f32 + 1.0) + 24.0;

    p.rect(Rect::new(0.0, 0.0, width, height), BG, None);

    // Header: the seq of each column.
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

/// Where the search box goes: the host has to put a text field somewhere.
pub fn search_box(l: &Layout) -> Rect {
    Rect::new(12.0, 8.0, (BLOCK_W * 2.0).min(l.width - 24.0), 26.0)
}
