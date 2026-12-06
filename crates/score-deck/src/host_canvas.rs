//! The browser's half of the deck: four primitives out of wasm, and nothing else.
//!
//! What a host does is draw and translate keys; what the *browser* has to be told
//! is `what to draw` in a form it can read without a binding generator. So the
//! picture crosses as one flat buffer: a header of two `f32` (the size the layout
//! wants), then commands, each led by a one-byte kind:
//!
//! ```text
//! 0 rect        x y w h  rgba  [0] | [1 rgba width]
//! 1 round rect  x y w h  radius rgba  [0] | [1 rgba width]
//! 2 line        ax ay bx by  rgba width
//! 3 arc         cx cy r from to  rgba width
//! 4 text        x y size  align  rgba  u32 len  utf8
//! ```
//!
//! `from`/`to` are turns (0 is +x, 0.25 is +y), the same units as [`Painter`].
//!
//! Nothing here parses text or names a DOM type: the graph and the journal are
//! already binary (`Graph::decode`, `journal::read`), so the page only has to fetch
//! two files, copy them into wasm memory, and hand key codes over
//! ([ADR-0002](../../docs/adr/0002-deck-one-crate-two-hosts.md) §1, §不做).
//!
//! The encoding is a plain function and is tested natively. The exports a page calls
//! live in `score-deck-wasm`, because they need `#[no_mangle]` and this workspace
//! forbids `unsafe` — that crate is the one exception, and it decides nothing.

use crate::deck::Deck;
use crate::draw;
use crate::painter::{Align, Color, Painter, Point, Rect};

/// One primitive, as bytes.
pub struct Out {
    buf: Vec<u8>,
    /// The same shapes, kept whole: what a native test compares against
    /// [`crate::painter::Record`].
    pub shapes: Vec<Shape>,
}

/// A decoded command, for the test that pins the layout of the buffer.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rect(Rect, Color, Option<(Color, f32)>),
    RoundRect(Rect, f32, Color, Option<(Color, f32)>),
    Line(Point, Point, Color, f32),
    Arc(Point, f32, f32, f32, Color, f32),
    Text(Point, f32, Align, Color, String),
}

impl Default for Out {
    fn default() -> Self {
        Self::new(0.0, 0.0)
    }
}

impl Out {
    pub fn new(width: f32, height: f32) -> Self {
        let mut buf = Vec::new();
        buf.extend_from_slice(&width.to_le_bytes());
        buf.extend_from_slice(&height.to_le_bytes());
        Self {
            buf,
            shapes: Vec::new(),
        }
    }

    pub fn finish(self) -> Vec<u8> {
        self.buf
    }

    fn byte(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn float(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn color(&mut self, c: Color) {
        self.buf.extend_from_slice(&[c.0, c.1, c.2, c.3]);
    }

    fn stroke(&mut self, s: Option<(Color, f32)>) {
        match s {
            None => self.byte(0),
            Some((c, w)) => {
                self.byte(1);
                self.color(c);
                self.float(w);
            }
        }
    }

    fn align(&mut self, a: Align) {
        self.byte(match a {
            Align::Left => 0,
            Align::Center => 1,
            Align::Right => 2,
        });
    }

    fn rect_at(&mut self, r: Rect) {
        self.float(r.x);
        self.float(r.y);
        self.float(r.w);
        self.float(r.h);
    }

    fn point(&mut self, p: Point) {
        self.float(p.x);
        self.float(p.y);
    }
}

impl Painter for Out {
    fn rect(&mut self, r: Rect, fill: Color, stroke: Option<(Color, f32)>) {
        self.byte(0);
        self.rect_at(r);
        self.color(fill);
        self.stroke(stroke);
        self.shapes.push(Shape::Rect(r, fill, stroke));
    }

    fn round_rect(&mut self, r: Rect, radius: f32, fill: Color, stroke: Option<(Color, f32)>) {
        self.byte(1);
        self.rect_at(r);
        self.float(radius);
        self.color(fill);
        self.stroke(stroke);
        self.shapes.push(Shape::RoundRect(r, radius, fill, stroke));
    }

    fn line(&mut self, a: Point, b: Point, color: Color, width: f32) {
        self.byte(2);
        self.point(a);
        self.point(b);
        self.color(color);
        self.float(width);
        self.shapes.push(Shape::Line(a, b, color, width));
    }

    fn arc(&mut self, center: Point, radius: f32, from: f32, to: f32, color: Color, width: f32) {
        self.byte(3);
        self.point(center);
        self.float(radius);
        self.float(from);
        self.float(to);
        self.color(color);
        self.float(width);
        self.shapes
            .push(Shape::Arc(center, radius, from, to, color, width));
    }

    fn text(&mut self, at: Point, size: f32, align: Align, color: Color, text: &str) {
        self.byte(4);
        self.point(at);
        self.float(size);
        self.align(align);
        self.color(color);
        self.buf
            .extend_from_slice(&(text.len() as u32).to_le_bytes());
        self.buf.extend_from_slice(text.as_bytes());
        self.shapes
            .push(Shape::Text(at, size, align, color, text.to_string()));
    }
}

/// The whole picture: the view paints, then the one box a host puts on top.
///
/// `view` is a layout's name or `table` — the same two questions the window answers
/// (ADR-0002 §8), because the switch is a fact about the log, not about a host.
pub fn picture(deck: &Deck, view: &str) -> Vec<u8> {
    if view == "table" {
        let t = deck.table();
        let (w, h) = crate::draw::table_size(&t);
        let mut out = Out::new(w, h);
        draw::draw_table(&mut out, &t);
        return out.finish();
    }
    let l = deck.layout(view);
    // A window shows the window; a page with no window shows itself. The camera maps
    // what is drawn either way, so this only decides the edges of the sheet.
    let (w, h) = deck.viewport.unwrap_or_else(|| l.size());
    let mut out = Out::new(w, h);
    draw::draw(&mut out, deck, &*l);
    if let Some((typed, hint)) = deck.box_line() {
        let r = draw::search_box(&*l);
        out.rect(r, draw::BLOCK, Some((draw::SELECT, 1.0)));
        out.text(
            Point::new(r.x + 8.0, r.center().y),
            14.0,
            Align::Left,
            draw::TEXT,
            &format!("{typed}   {hint}"),
        );
    }
    out.finish()
}

pub fn decode(bytes: &[u8]) -> Result<(f32, f32, Vec<Shape>), String> {
    let mut rd = Reader { at: 0, bytes };
    let w = rd.float()?;
    let h = rd.float()?;
    let mut shapes = Vec::new();
    while rd.at < bytes.len() {
        let kind = rd.byte()?;
        shapes.push(match kind {
            0 => {
                let rect = rd.rect()?;
                let fill = rd.color()?;
                let stroke = rd.stroke()?;
                Shape::Rect(rect, fill, stroke)
            }
            1 => {
                let rect = rd.rect()?;
                let radius = rd.float()?;
                let fill = rd.color()?;
                let stroke = rd.stroke()?;
                Shape::RoundRect(rect, radius, fill, stroke)
            }
            2 => {
                let a = rd.point()?;
                let b = rd.point()?;
                let color = rd.color()?;
                let width = rd.float()?;
                Shape::Line(a, b, color, width)
            }
            3 => {
                let c = rd.point()?;
                let radius = rd.float()?;
                let from = rd.float()?;
                let to = rd.float()?;
                let color = rd.color()?;
                let width = rd.float()?;
                Shape::Arc(c, radius, from, to, color, width)
            }
            4 => {
                let at = rd.point()?;
                let size = rd.float()?;
                let align = match rd.byte()? {
                    0 => Align::Left,
                    1 => Align::Center,
                    2 => Align::Right,
                    other => return Err(format!("no alignment `{other}`")),
                };
                let color = rd.color()?;
                let n = rd.u32()? as usize;
                let text = rd.bytes(n)?;
                Shape::Text(at, size, align, color, text)
            }
            other => return Err(format!("no command `{other}`")),
        });
    }
    Ok((w, h, shapes))
}

struct Reader<'a> {
    at: usize,
    bytes: &'a [u8],
}

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Result<String, String> {
        let end = self.at + n;
        let s = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| "the buffer ends mid-command".to_string())?;
        self.at = end;
        String::from_utf8(s.to_vec()).map_err(|e| e.to_string())
    }

    fn byte(&mut self) -> Result<u8, String> {
        let b = *self
            .bytes
            .get(self.at)
            .ok_or_else(|| "the buffer ends mid-command".to_string())?;
        self.at += 1;
        Ok(b)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let end = self.at + 4;
        let s = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| "the buffer ends mid-command".to_string())?;
        self.at = end;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn float(&mut self) -> Result<f32, String> {
        let end = self.at + 4;
        let s = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| "the buffer ends mid-command".to_string())?;
        self.at = end;
        Ok(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn color(&mut self) -> Result<Color, String> {
        let end = self.at + 4;
        let s = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| "the buffer ends mid-command".to_string())?;
        self.at = end;
        Ok(Color(s[0], s[1], s[2], s[3]))
    }

    fn point(&mut self) -> Result<Point, String> {
        Ok(Point::new(self.float()?, self.float()?))
    }

    fn rect(&mut self) -> Result<Rect, String> {
        Ok(Rect::new(
            self.float()?,
            self.float()?,
            self.float()?,
            self.float()?,
        ))
    }

    fn stroke(&mut self) -> Result<Option<(Color, f32)>, String> {
        match self.byte()? {
            0 => Ok(None),
            1 => Ok(Some((self.color()?, self.float()?))),
            other => Err(format!("no stroke flag `{other}`")),
        }
    }
}
