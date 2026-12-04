//! A third host: SVG, no window.
//!
//! It exists for two reasons. One, a picture that can go into a document without a
//! server or a window manager. Two, verification: in a headless shell the layout can
//! be *seen* — the same `draw` code, written out as a file that can be opened or
//! diffed. It is a host like the other two: it implements four primitives and makes
//! no decisions ([ADR-0002](../../docs/adr/0002-deck-one-crate-two-hosts.md) keeps
//! the decision list at two hosts; a third that draws the same rectangles costs
//! nothing and checks more).

use std::fmt::Write as _;

use crate::deck::Deck;
use crate::draw;
use crate::painter::{Align, Color, Painter, Point, Rect};
use crate::table::Table;

/// An SVG document being written.
pub struct Svg {
    body: String,
    w: f32,
    h: f32,
}

impl Svg {
    pub fn new(w: f32, h: f32) -> Self {
        Self {
            body: String::new(),
            w,
            h,
        }
    }

    fn hex(c: Color) -> String {
        format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
    }

    fn opacity(c: Color) -> f32 {
        c.3 as f32 / 255.0
    }

    pub fn finish(self) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
             viewBox=\"0 0 {w} {h}\">\n<rect width=\"{w}\" height=\"{h}\" fill=\"#f4f1ec\"/>\n{body}</svg>\n",
            w = self.w,
            h = self.h,
            body = self.body
        )
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Painter for Svg {
    fn rect(&mut self, r: Rect, fill: Color, stroke: Option<(Color, f32)>) {
        let stroke_attr = match stroke {
            Some((c, w)) => format!(" stroke=\"{}\" stroke-width=\"{w}\"", Self::hex(c)),
            None => String::new(),
        };
        let _ = writeln!(
            self.body,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" fill-opacity=\"{:.2}\"{stroke_attr}/>",
            r.x,
            r.y,
            r.w,
            r.h,
            Self::hex(fill),
            Self::opacity(fill)
        );
    }

    fn round_rect(&mut self, r: Rect, radius: f32, fill: Color, stroke: Option<(Color, f32)>) {
        let stroke_attr = match stroke {
            Some((c, w)) => format!(" stroke=\"{}\" stroke-width=\"{w}\"", Self::hex(c)),
            None => String::new(),
        };
        let _ = writeln!(
            self.body,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{radius}\" fill=\"{}\" fill-opacity=\"{:.2}\"{stroke_attr}/>",
            r.x,
            r.y,
            r.w,
            r.h,
            Self::hex(fill),
            Self::opacity(fill)
        );
    }

    fn line(&mut self, a: Point, b: Point, color: Color, width: f32) {
        let _ = writeln!(
            self.body,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"{width}\" stroke-opacity=\"{:.2}\"/>",
            a.x,
            a.y,
            b.x,
            b.y,
            Self::hex(color),
            Self::opacity(color)
        );
    }

    fn arc(&mut self, center: Point, radius: f32, from: f32, to: f32, color: Color, width: f32) {
        let tau = std::f32::consts::TAU;
        let p0 = Point::new(
            center.x + radius * (from * tau).cos(),
            center.y + radius * (from * tau).sin(),
        );
        let p1 = Point::new(
            center.x + radius * (to * tau).cos(),
            center.y + radius * (to * tau).sin(),
        );
        let large = if (to - from).abs() > 0.5 { 1 } else { 0 };
        let sweep = if to > from { 1 } else { 0 };
        let _ = writeln!(
            self.body,
            "<path d=\"M {} {} A {radius} {radius} 0 {large} {sweep} {} {}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{width}\" stroke-opacity=\"{:.2}\"/>",
            p0.x,
            p0.y,
            p1.x,
            p1.y,
            Self::hex(color),
            Self::opacity(color)
        );
    }

    fn text(&mut self, at: Point, size: f32, align: Align, color: Color, text: &str) {
        let anchor = match align {
            Align::Left => "start",
            Align::Center => "middle",
            Align::Right => "end",
        };
        let _ = writeln!(
            self.body,
            "<text x=\"{}\" y=\"{}\" font-family=\"monospace\" font-size=\"{size}\" fill=\"{}\" fill-opacity=\"{:.2}\" text-anchor=\"{anchor}\" dominant-baseline=\"middle\">{}</text>",
            at.x,
            at.y,
            Self::hex(color),
            Self::opacity(color),
            escape(text)
        );
    }
}

/// The track view as a document.
pub fn to_svg(deck: &Deck) -> String {
    to_svg_with(deck, "railroad")
}

/// The same picture through a named layout.
pub fn to_svg_with(deck: &Deck, name: &str) -> String {
    let l = deck.layout(name);
    let (w, h) = l.size();
    let mut s = Svg::new(w, h);
    draw::draw(&mut s, deck, &*l);
    s.finish()
}

/// The table view as a document. Its size is decided by the table, not by a layout.
pub fn table_to_svg(t: &Table) -> String {
    let w = 140.0 + 96.0 * t.columns.len() as f32 + 24.0;
    let h = 22.0 * (t.rows.len() as f32 + 1.0) + 24.0;
    let mut s = Svg::new(w, h);
    draw::draw_table(&mut s, t);
    s.finish()
}
