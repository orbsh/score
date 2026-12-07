//! The camera: how much of a page a window shows, and at what scale.
//!
//! A layout draws in page coordinates and knows nothing about windows. A host has a
//! window and knows nothing about pages. This is the one place the two meet, and it
//! meets them in exactly two directions: `to_screen` for painting, `to_page` for a
//! click. Anything that maps a point has to use one of these, which is why the picture
//! and the hit test cannot drift apart.

use crate::painter::{Align, Color, Painter, Point, Rect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Never above 1.0. A page at its own size is as large as this tool draws: window
    /// pixels and page units share no unit, so enlarging would only make type big for
    /// no reason. Shrinking is the useful direction — a large program is read as an
    /// outline first, then zoomed into.
    pub scale: f32,
    /// The page point shown at the window's top-left corner.
    pub origin: Point,
}

impl Default for View {
    fn default() -> Self {
        Self {
            scale: 1.0,
            origin: Point::new(0.0, 0.0),
        }
    }
}

impl View {
    pub fn to_screen(&self, p: Point) -> Point {
        Point::new(
            (p.x - self.origin.x) * self.scale,
            (p.y - self.origin.y) * self.scale,
        )
    }

    pub fn to_page(&self, p: Point) -> Point {
        Point::new(
            p.x / self.scale + self.origin.x,
            p.y / self.scale + self.origin.y,
        )
    }

    /// Zoom about a screen point: the page point under it stays where it is. The
    /// limits live here, not in a host — a host that multiplies the scale itself can
    /// offer a zoom this camera does not have, and then its pointer maths drifts from
    /// the picture.
    pub fn zoom_about(&mut self, anchor: Point, factor: f32) {
        let under = self.to_page(anchor);
        self.scale = (self.scale * factor).clamp(0.02, 1.0);
        self.origin = Point::new(
            under.x - anchor.x / self.scale,
            under.y - anchor.y / self.scale,
        );
    }

    /// The camera that shows `inside` in a `viewport`, centred, no larger than 1:1.
    /// This is what a window does on open, and what a filter result will ask for.
    pub fn fit(inside: Rect, viewport: (f32, f32)) -> Self {
        let sx = viewport.0 / inside.w.max(1.0);
        let sy = viewport.1 / inside.h.max(1.0);
        let scale = sx.min(sy).clamp(0.02, 1.0);
        let mid = inside.center();
        Self {
            scale,
            origin: Point::new(
                mid.x - viewport.0 / (2.0 * scale),
                mid.y - viewport.1 / (2.0 * scale),
            ),
        }
    }
}

/// A painter that shows one page on a screen: every primitive is mapped once, here, so
/// no host and no layout has to know the camera exists.
pub struct Scaled<'a> {
    pub view: View,
    pub inner: &'a mut dyn Painter,
}

impl Scaled<'_> {
    fn r(&self, r: Rect) -> Rect {
        let at = self.view.to_screen(Point::new(r.x, r.y));
        Rect::new(at.x, at.y, r.w * self.view.scale, r.h * self.view.scale)
    }
}

impl Painter for Scaled<'_> {
    fn rect(&mut self, r: Rect, fill: Color, stroke: Option<(Color, f32)>) {
        let s = self.view.scale;
        self.inner
            .rect(self.r(r), fill, stroke.map(|(c, w)| (c, w * s)));
    }

    fn round_rect(&mut self, r: Rect, radius: f32, fill: Color, stroke: Option<(Color, f32)>) {
        let s = self.view.scale;
        self.inner.round_rect(
            self.r(r),
            radius * s,
            fill,
            stroke.map(|(c, w)| (c, w * s)),
        );
    }

    fn line(&mut self, a: Point, b: Point, color: Color, width: f32) {
        self.inner.line(
            self.view.to_screen(a),
            self.view.to_screen(b),
            color,
            width * self.view.scale,
        );
    }

    fn arc(&mut self, center: Point, radius: f32, from: f32, to: f32, color: Color, width: f32) {
        self.inner.arc(
            self.view.to_screen(center),
            radius * self.view.scale,
            from,
            to,
            color,
            width * self.view.scale,
        );
    }

    fn text(&mut self, at: Point, size: f32, align: Align, color: Color, text: &str) {
        self.inner.text(
            self.view.to_screen(at),
            size * self.view.scale,
            align,
            color,
            text,
        );
    }
}
