//! The four primitives a host has to draw, and a recorder that keeps them.
//!
//! A painter is deliberately poor: rectangles, lines, arcs, text. Both hosts can do
//! all four — `<canvas>`'s 2D context and `egui::Painter` — and neither is asked for
//! anything else (no gradients, no images, no font rasterization: text is handed to
//! the host, [ADR-0002](../../docs/adr/0002-deck-one-crate-two-hosts.md) §1, §不做).

/// A point in layout space. The host applies its own scale and offset.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// An axis-aligned rectangle in layout space.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.x + self.w && p.y >= self.y && p.y <= self.y + self.h
    }

    pub fn union(&self, other: Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = (self.x + self.w).max(other.x + other.w);
        let bottom = (self.y + self.h).max(other.y + other.h);
        Rect::new(x, y, right - x, bottom - y)
    }

    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
}

/// RGBA, straight (no premultiplication): the host converts for its own surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u8, pub u8, pub u8, pub u8);

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self(r, g, b, 255)
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self(r, g, b, a)
    }

    /// Dim a colour without changing its hue: the two kinds of "dark" in ADR-0002 §7
    /// are an alpha, not a separate palette.
    pub fn dim(self, factor: f32) -> Self {
        let f = factor.clamp(0.0, 1.0);
        Color(self.0, self.1, self.2, (self.3 as f32 * f) as u8)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// What a host implements. `at` is the anchor the alignment refers to; `y` is the
/// baseline centre of the line, not its top.
pub trait Painter {
    fn rect(&mut self, r: Rect, fill: Color, stroke: Option<(Color, f32)>);
    /// A rectangle with rounded corners. Hosts that cannot round (or do not care)
    /// get the plain one through the default: a rounded token is a look, not a
    /// promise.
    fn round_rect(&mut self, r: Rect, _radius: f32, fill: Color, stroke: Option<(Color, f32)>) {
        self.rect(r, fill, stroke);
    }

    fn line(&mut self, a: Point, b: Point, color: Color, width: f32);
    /// Angles in turns: 0 is +x, 0.25 is +y (screen space, y down).
    fn arc(&mut self, center: Point, radius: f32, from: f32, to: f32, color: Color, width: f32);
    fn text(&mut self, at: Point, size: f32, align: Align, color: Color, text: &str);
}

/// One primitive, as recorded.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rect {
        r: Rect,
        fill: Color,
        stroke: Option<(Color, f32)>,
    },
    Line {
        a: Point,
        b: Point,
        color: Color,
        width: f32,
    },
    Arc {
        center: Point,
        radius: f32,
        from: f32,
        to: f32,
        color: Color,
        width: f32,
    },
    Text {
        at: Point,
        size: f32,
        align: Align,
        color: Color,
        text: String,
    },
}

/// A painter that keeps what it was told to draw. It is how the drawing code is
/// tested without a window, and how a host author checks they read the same shapes.
#[derive(Default, Debug)]
pub struct Record {
    pub shapes: Vec<Shape>,
}

impl Record {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.shapes.iter().filter_map(|s| match s {
            Shape::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
    }

    pub fn rects(&self) -> impl Iterator<Item = &Rect> {
        self.shapes.iter().filter_map(|s| match s {
            Shape::Rect { r, .. } => Some(r),
            _ => None,
        })
    }

    pub fn arcs(&self) -> usize {
        self.shapes
            .iter()
            .filter(|s| matches!(s, Shape::Arc { .. }))
            .count()
    }
}

impl Painter for Record {
    fn rect(&mut self, r: Rect, fill: Color, stroke: Option<(Color, f32)>) {
        self.shapes.push(Shape::Rect { r, fill, stroke });
    }

    fn line(&mut self, a: Point, b: Point, color: Color, width: f32) {
        self.shapes.push(Shape::Line { a, b, color, width });
    }

    fn arc(&mut self, center: Point, radius: f32, from: f32, to: f32, color: Color, width: f32) {
        self.shapes.push(Shape::Arc {
            center,
            radius,
            from,
            to,
            color,
            width,
        });
    }

    fn text(&mut self, at: Point, size: f32, align: Align, color: Color, text: &str) {
        self.shapes.push(Shape::Text {
            at,
            size,
            align,
            color,
            text: text.to_string(),
        });
    }
}
