//! The force layout: the same log, laid out as a field instead of a line.
//!
//! Steps repel each other, consecutive steps pull together, and a skipped arm is tied
//! to the step that chose against it. It answers a different question than the
//! railroad: not "in what order" but "what is dense, what is far, what hangs off".
//!
//! Deterministic on purpose — a fixed number of relaxation rounds and a golden-angle
//! start, no clock and no rng — so a test can assert positions and two runs of the
//! same program draw the same picture.

use crate::deck::{Deck, Selection};
use crate::draw::{BACK, BG, BLOCK, GRID, PLAYHEAD, SELECT, STROKE, TEXT, WIRE};
use crate::layout::Tracks;
use crate::layouts::{DeckLayout, Place};
use crate::painter::{Align, Color, Painter, Point, Rect};

/// The paper's grey: a token the playhead has not reached.
const FAINT: Color = Color::rgb(0x8a, 0x86, 0x7c);

const NODE_H: f32 = 40.0;
const MARGIN: f32 = 40.0;
const ROUNDS: usize = 240;

pub struct Force {
    t: Tracks,
    places: Vec<Place>,
    links: Vec<(usize, usize)>,
    w: f32,
    h: f32,
}

impl Force {
    pub fn new(t: &Tracks, viewport: Option<(f32, f32)>) -> Self {
        // One place per step, then one per skipped arm, then the unused nodes.
        let mut places: Vec<Place> = Vec::new();
        for s in &t.steps {
            places.push(Place {
                node: s.node.clone(),
                rect: Rect::new(0.0, 0.0, width(&s.node), NODE_H),
                skipped: false,
            });
        }
        let mut links = Vec::new();
        for i in 1..t.steps.len() {
            links.push((i - 1, i));
        }
        for (i, s) in t.steps.iter().enumerate() {
            for a in &s.arms {
                places.push(Place {
                    node: a.node.clone(),
                    rect: Rect::new(0.0, 0.0, width(&a.node), NODE_H),
                    skipped: true,
                });
                links.push((i, places.len() - 1));
            }
        }
        for n in &t.unused {
            places.push(Place {
                node: n.clone(),
                rect: Rect::new(0.0, 0.0, width(n), NODE_H),
                skipped: true,
            });
        }

        // Start on a golden-angle spiral: spread out, no two at the same spot.
        let n = places.len().max(1) as f32;
        for (i, p) in places.iter_mut().enumerate() {
            let angle = i as f32 * 2.399_963;
            let radius = 22.0 * (i as f32).sqrt() + 60.0;
            p.rect.x = radius * angle.cos() + n * 40.0;
            p.rect.y = radius * angle.sin() + n * 40.0;
        }

        let mut f = Force {
            t: t.clone(),
            places,
            links,
            w: 0.0,
            h: 0.0,
        };
        f.relax();
        f.fit();
        // A window bigger than the field is room, not a reason to stretch: the field is
        // centred in it at its own size, so the page IS the window and the camera has
        // nothing to scale. A window smaller than the field is left alone — the camera
        // shrinks that, which is what a wheel is for.
        if let Some((vw, vh)) = viewport {
            let dx = ((vw - f.w) / 2.0).max(0.0);
            let dy = ((vh - f.h) / 2.0).max(0.0);
            for p in &mut f.places {
                p.rect.x += dx;
                p.rect.y += dy;
            }
            f.w = f.w.max(vw);
            f.h = f.h.max(vh);
        }
        f
    }

    /// Repulsion between every pair, a spring along every link, then settle.
    fn relax(&mut self) {
        for round in 0..ROUNDS {
            let cooling = 1.0 - round as f32 / ROUNDS as f32;
            let mut push = vec![(0.0f32, 0.0f32); self.places.len()];

            for i in 0..self.places.len() {
                for j in i + 1..self.places.len() {
                    let (a, b) = (self.places[i].rect.center(), self.places[j].rect.center());
                    let (dx, dy) = (b.x - a.x, b.y - a.y);
                    let d2 = (dx * dx + dy * dy).max(1.0);
                    let d = d2.sqrt();
                    // The spring length is the sum of the two half-widths plus air:
                    // tokens should not touch, and should not drift into the void.
                    let want = (self.places[i].rect.w + self.places[j].rect.w) / 2.0 + 70.0;
                    let pull = (want * want / d2).min(60.0);
                    let (fx, fy) = (dx / d * pull, dy / d * pull);
                    push[i].0 -= fx;
                    push[i].1 -= fy;
                    push[j].0 += fx;
                    push[j].1 += fy;
                }
            }

            for (i, j) in &self.links {
                let (a, b) = (self.places[*i].rect.center(), self.places[*j].rect.center());
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let d = (dx * dx + dy * dy).sqrt().max(1.0);
                let want = (self.places[*i].rect.w + self.places[*j].rect.w) / 2.0 + 90.0;
                let pull = ((d - want) * 0.08) * cooling;
                let (fx, fy) = (dx / d * pull, dy / d * pull);
                push[*i].0 += fx;
                push[*i].1 += fy;
                push[*j].0 -= fx;
                push[*j].1 -= fy;
            }

            for (p, (fx, fy)) in self.places.iter_mut().zip(push) {
                let cap = 14.0 * cooling;
                p.rect.x += fx.clamp(-cap, cap);
                p.rect.y += fy.clamp(-cap, cap);
            }
        }
    }

    /// Move the field into positive space and size the canvas to it.
    fn fit(&mut self) {
        let (mut x0, mut y0) = (f32::MAX, f32::MAX);
        let (mut x1, mut y1) = (f32::MIN, f32::MIN);
        for p in &self.places {
            x0 = x0.min(p.rect.x);
            y0 = y0.min(p.rect.y);
            x1 = x1.max(p.rect.x + p.rect.w);
            y1 = y1.max(p.rect.y + p.rect.h);
        }
        for p in &mut self.places {
            p.rect.x += MARGIN - x0;
            p.rect.y += MARGIN - y0;
        }
        // The page is the field plus its margin, and nothing else: the 40 and 30 that
        // used to be added here were slack with no reason written down. What the margin
        // has to cover is the two lines of type outside the tokens — the value under a
        // node (`rect.y + rect.h + 11`, so ~14 tall) and the `xN` above it (`- 7`) — and
        // 40 does that twice over.
        self.w = (x1 - x0) + MARGIN * 2.0;
        self.h = (y1 - y0) + MARGIN * 2.0;
    }
}

impl DeckLayout for Force {
    fn name(&self) -> &'static str {
        "force"
    }

    fn size(&self) -> (f32, f32) {
        (self.w, self.h)
    }

    fn places(&self) -> &[Place] {
        &self.places
    }

    fn paint(&self, p: &mut dyn Painter, deck: &Deck) {
        p.rect(Rect::new(0.0, 0.0, self.w, self.h), BG, None);
        let mut x = 0.0;
        while x < self.w {
            p.line(
                Point::new(x, 0.0),
                Point::new(x, self.h),
                GRID.dim(0.06),
                1.0,
            );
            x += 15.0;
        }
        let mut y = 0.0;
        while y < self.h {
            p.line(
                Point::new(0.0, y),
                Point::new(self.w, y),
                GRID.dim(0.06),
                1.0,
            );
            y += 15.0;
        }

        let reached = self.t.reached(deck.playhead);

        // The playhead is the step being looked at: a ring drawn *under* the tokens,
        // so it frames one instead of covering its name.
        if let Some(place) = self.places.get(reached.saturating_sub(1)) {
            p.round_rect(
                Rect::new(
                    place.rect.x - 6.0,
                    place.rect.y - 6.0,
                    place.rect.w + 12.0,
                    place.rect.h + 12.0,
                ),
                15.0,
                BG,
                Some((PLAYHEAD, 2.5)),
            );
            p.text(
                Point::new(place.rect.x - 6.0, place.rect.y - 14.0),
                11.0,
                Align::Left,
                PLAYHEAD,
                &format!("seq {}", deck.playhead),
            );
        }
        let selected = match &deck.selection {
            Some(Selection::Node(n)) => Some(n.as_str()),
            _ => None,
        };

        // Edges first, so tokens sit on them: the log's order as a thread through the
        // field, faint where the playhead has not been.
        for (i, j) in &self.links {
            let (a, b) = (self.places[*i].rect, self.places[*j].rect);
            let past = *i < reached && *j < reached;
            let ink = if past { WIRE } else { WIRE.dim(0.35) };
            let from = Point::new(a.center().x, a.y + a.h);
            let to = Point::new(b.center().x, b.y);
            p.line(from, to, ink, if past { 2.5 } else { 1.5 });
            // An arrowhead at the far end: direction is the log's.
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            let len = (dx * dx + dy * dy).sqrt().max(1.0);
            let (ux, uy) = (dx / len, dy / len);
            p.line(
                to,
                Point::new(to.x - ux * 8.0 - uy * 4.0, to.y - uy * 8.0 + ux * 4.0),
                ink,
                2.0,
            );
            p.line(
                to,
                Point::new(to.x - ux * 8.0 + uy * 4.0, to.y - uy * 8.0 - ux * 4.0),
                ink,
                2.0,
            );
        }

        for (i, place) in self.places.iter().enumerate() {
            let step = self.t.step(&place.node);
            let here = step.is_some() && i < reached && !place.skipped;
            let selected = selected == Some(place.node.as_str());
            let fill = if place.skipped {
                BLOCK.dim(0.35)
            } else {
                BLOCK
            };
            let stroke = if selected {
                SELECT
            } else if here {
                STROKE
            } else if place.skipped {
                BACK
            } else {
                FAINT
            };
            p.round_rect(
                place.rect,
                11.0,
                fill,
                Some((stroke, if selected { 3.0 } else { 2.5 })),
            );
            p.text(
                Point::new(place.rect.center().x, place.rect.center().y),
                13.0,
                Align::Center,
                if here {
                    TEXT
                } else if place.skipped {
                    BACK
                } else {
                    FAINT
                },
                &place.node,
            );
            if let (Some(step), true) = (step, place.skipped) {
                p.text(
                    Point::new(place.rect.center().x, place.rect.y + place.rect.h + 10.0),
                    9.5,
                    Align::Center,
                    BACK,
                    "skipped",
                );
                let _ = step;
            }
            if let Some(step) = step.filter(|_| !place.skipped) {
                p.text(
                    Point::new(place.rect.center().x, place.rect.y - 9.0),
                    10.0,
                    Align::Center,
                    TEXT.dim(0.6),
                    &step.value,
                );
            }
        }
    }
}

/// A token's width from its name: the field has no measuring host.
fn width(name: &str) -> f32 {
    (name.chars().count() as f32 * 7.6 + 34.0).max(88.0)
}
