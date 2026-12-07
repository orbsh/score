//! The railroad layout: the spine you read left to right.
//!
//! Geometry is the `railroad` crate's (vendored in `crate::rr`): rounded tokens,
//! quarter-arc corners, a return rail for a loop. We build its tree from the log, ask
//! it to draw into an `Element` tree, and walk that tree onto our four primitives so a
//! host can paint it — and so the paint can change with state while the geometry
//! stays theirs.

use std::collections::BTreeSet;

use crate::deck::{Deck, Selection};
use crate::draw::{BACK, BG, BLOCK, GRID, PLAYHEAD, SELECT, STROKE, TEXT, WIRE};
use crate::layout::Tracks;
use crate::layouts::{DeckLayout, Place};
use crate::painter::{Align, Color, Painter, Point, Rect};
use crate::rr::svg::{Element, HDir};
use crate::rr::{Choice, Empty, End, Node, Repeat, Sequence, Stack, Start, Terminal};

/// Paper has no glow: a token that did not run is a lighter box with a grey edge, and
/// a token the playhead has not reached is drawn in grey ink.
const FAINT: Color = Color::rgb(0x8a, 0x86, 0x7c);
const PAD: i64 = 10;
/// Room above the first row. A node that fired more than once is labelled `x2` at
/// `rect.y - 7`, and a token on the top row has only `PAD` above it: seven of those ten
/// units are not a line of type, so that label was drawn off the top of the page. The
/// whole picture therefore starts lower, and is taller by the difference.
const TOP: i64 = 24;

/// The tree: a spine of tokens, an alternative where the log shows a road not taken,
/// and a repeat where a step ran more than once.
/// The spine, wrapped: a rail wider than the window is broken into rows at token
/// boundaries (never through a token) and stacked. One row is the old diagram, so a
/// window wide enough to show it gets exactly what it always got; a narrow one gets a
/// tall readable page instead of a shrunk illegible one — which is the whole point of
/// not scaling up, and of not squeezing down either.
fn wrap(rows: Vec<Vec<Box<dyn Node>>>) -> Box<dyn Node> {
    let mut rows = rows;
    if rows.len() <= 1 {
        return Box::new(Sequence::new(rows.pop().unwrap_or_default()));
    }
    Box::new(Stack::new(
        rows.into_iter()
            .map(|r| Box::new(Sequence::new(r)) as Box<dyn Node>)
            .collect(),
    ))
}

/// Cut `items` into rows no wider than `max`, keeping order and never splitting one.
fn rows_of(items: Vec<Box<dyn Node>>, max: i64) -> Vec<Vec<Box<dyn Node>>> {
    // A row is not the sum of its children: the sequence puts space between them, and
    // that space is what pushes a "fits" row over the window. The gap is counted here,
    // per child, so the row that is cut is cut before it overflows rather than after.
    const GAP: i64 = 16;
    let mut rows: Vec<Vec<Box<dyn Node>>> = Vec::new();
    let mut row: Vec<Box<dyn Node>> = Vec::new();
    let mut wide = 0;
    for item in items {
        let w = item.width() + GAP;
        if !row.is_empty() && wide + w > max {
            rows.push(std::mem::take(&mut row));
            wide = 0;
        }
        wide += w;
        row.push(item);
    }
    if !row.is_empty() {
        rows.push(row);
    }
    rows
}

fn tree(t: &Tracks, max_width: i64) -> Box<dyn Node> {
    let mut items: Vec<Box<dyn Node>> = vec![Box::new(Start)];

    for s in &t.steps {
        let token: Box<dyn Node> = Box::new(Terminal::new(s.node.clone()));
        let token: Box<dyn Node> = if s.turns > 1 {
            Box::new(Repeat::new(token, Box::new(Empty)))
        } else {
            token
        };
        if s.arms.is_empty() {
            items.push(token);
        } else {
            // The first child is drawn on the spine and the rest hang below.
            let mut arms: Vec<Box<dyn Node>> = vec![token];
            for a in &s.arms {
                arms.push(Box::new(Terminal::new(a.node.clone())));
            }
            items.push(Box::new(Choice::new(arms)));
        }
    }

    items.push(Box::new(End));
    if max_width <= 0 {
        return Box::new(Sequence::new(items));
    }
    wrap(rows_of(items, max_width))
}

pub struct Railroad {
    t: Tracks,
    el: Element,
    places: Vec<Place>,
    w: f32,
    h: f32,
}

impl Railroad {
    pub fn new(t: &Tracks, viewport: Option<(f32, f32)>) -> Self {
        // The room a row has: the window's width, less the page's own margins. A window
        // narrower than that is not a reason to squeeze the type — it is a reason to
        // wrap, which is why the number is used for rows and not for a scale.
        // A page can never be narrower than the widest single token: a terminal is one
        // node and wrapping does not cut it. So the window is a target for rows, and the
        // page that comes out is `max(window, widest token)` wide, not the window.
        let max_width = match viewport {
            Some((w, _)) => w as i64 - PAD * 2,
            None => 0,
        };
        let seq = tree(t, max_width);
        let el = seq.draw(PAD, TOP, HDir::LTR);
        let skipped = t.skipped();
        let mut places = Vec::new();
        collect(&el, "", &skipped, &mut places);
        Self {
            w: (seq.width() + PAD * 2) as f32,
            h: (seq.height() + TOP + PAD) as f32,
            t: t.clone(),
            el,
            places,
        }
    }
}

impl DeckLayout for Railroad {
    fn name(&self) -> &'static str {
        "railroad"
    }

    fn size(&self) -> (f32, f32) {
        (self.w, self.h)
    }

    fn places(&self) -> &[Place] {
        &self.places
    }

    fn paint(&self, p: &mut dyn Painter, deck: &Deck) {
        p.rect(Rect::new(0.0, 0.0, self.w, self.h), BG, None);
        // Their stylesheet's 15px grid: a sheet of graph paper under the rail.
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

        let st = State {
            t: &self.t,
            reached: self.t.reached(deck.playhead),
            selected: match &deck.selection {
                Some(Selection::Node(n)) => Some(n.as_str()),
                _ => None,
            },
            skipped: self.t.skipped(),
        };

        paint_el(p, &self.el, "", &st);

        // The value the log recorded, under the token it belongs to.
        for place in &self.places {
            let Some(step) = self.t.step(&place.node) else {
                continue;
            };
            p.text(
                Point::new(place.rect.center().x, place.rect.y + place.rect.h + 11.0),
                10.5,
                Align::Center,
                if place.skipped { FAINT } else { TEXT.dim(0.75) },
                &step.value,
            );
            if step.turns > 1 {
                p.text(
                    Point::new(place.rect.center().x, place.rect.y - 7.0),
                    10.5,
                    Align::Center,
                    BACK,
                    &format!("x{}", step.turns),
                );
            }
        }

        // The playhead: a column over the rail. An execution is a position.
        let head = match self.places.get(st.reached.saturating_sub(1)) {
            Some(pl) => pl.rect.x - 8.0,
            None => self.w - 12.0,
        };
        p.line(
            Point::new(head, 18.0),
            Point::new(head, self.h),
            PLAYHEAD,
            2.0,
        );
        p.text(
            Point::new(head + 10.0, 11.0),
            11.0,
            Align::Left,
            PLAYHEAD,
            &format!("seq {}", deck.playhead),
        );
    }
}

struct State<'a> {
    t: &'a Tracks,
    reached: usize,
    selected: Option<&'a str>,
    skipped: BTreeSet<&'a str>,
}

fn collect(el: &Element, inherited: &str, skipped: &BTreeSet<&str>, out: &mut Vec<Place>) {
    let class = el
        .attrs()
        .get("class")
        .map(String::as_str)
        .unwrap_or(inherited);
    if el.tag() == "g" {
        if matches!(class, "terminal" | "nonterminal")
            && let Some((name, rect)) = token_of(el)
        {
            out.push(Place {
                skipped: skipped.contains(name.as_str()),
                node: name,
                rect,
            });
            return;
        }
        for k in el.kids() {
            collect(k, class, skipped, out);
        }
    }
}

fn paint_el(p: &mut dyn Painter, el: &Element, inherited: &str, st: &State<'_>) {
    let class = el
        .attrs()
        .get("class")
        .map(String::as_str)
        .unwrap_or(inherited);
    match el.tag() {
        "g" => {
            if matches!(class, "terminal" | "nonterminal")
                && let Some((name, rect)) = token_of(el)
            {
                token(p, &name, rect, st);
                return;
            }
            for k in el.kids() {
                paint_el(p, k, class, st);
            }
        }
        "path" => {
            if let Some(d) = el.attrs().get("d") {
                path(p, d, WIRE, 3.0);
            }
        }
        "rect" => {
            if let Some(r) = rect_of(el) {
                p.rect(r, Color::rgb(0xee, 0xea, 0xe2), None);
            }
        }
        _ => {}
    }
}

fn token(p: &mut dyn Painter, name: &str, rect: Rect, st: &State<'_>) {
    let skipped = st.skipped.contains(name);
    let here =
        st.t.steps
            .iter()
            .position(|s| s.node == name)
            .is_some_and(|i| i < st.reached);
    let selected = st.selected == Some(name);

    let fill = if skipped { BLOCK.dim(0.35) } else { BLOCK };
    let stroke = if selected {
        SELECT
    } else if skipped || !here {
        FAINT
    } else {
        STROKE
    };
    p.round_rect(
        rect,
        11.0,
        fill,
        Some((stroke, if selected { 3.0 } else { 2.5 })),
    );

    let ink = if skipped || !here { FAINT } else { TEXT };
    p.text(
        Point::new(rect.center().x, rect.center().y + 1.0),
        13.0,
        Align::Center,
        ink,
        name,
    );
    if skipped {
        p.text(
            Point::new(rect.x + rect.w + 6.0, rect.center().y),
            9.0,
            Align::Left,
            BACK,
            "skipped",
        );
    }
}

fn token_of(el: &Element) -> Option<(String, Rect)> {
    let rect = el.kids().iter().find(|k| k.tag() == "rect")?;
    let text = el.kids().iter().find(|k| k.tag() == "text")?;
    let name = text.content()?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    Some((name, rect_of(rect)?))
}

fn rect_of(el: &Element) -> Option<Rect> {
    let get = |k: &str| el.attrs().get(k).and_then(|v| v.parse::<f32>().ok());
    Some(Rect::new(
        get("x")?,
        get("y")?,
        get("width")?,
        get("height")?,
    ))
}

/// An SVG path, in the subset the railroad crate emits: moves, lines and endpoint
/// arcs.
fn path(p: &mut dyn Painter, d: &str, color: Color, w: f32) {
    let t: Vec<&str> = d.split_whitespace().collect();
    let mut i = 0;
    let mut cur = Point::new(0.0, 0.0);
    let mut start = cur;
    let mut cmd = ' ';
    while i < t.len() {
        let first = t[i].chars().next().unwrap_or(' ');
        if first.is_ascii_alphabetic() {
            cmd = first;
            i += 1;
            if cmd == 'Z' || cmd == 'z' {
                p.line(cur, start, color, w);
                cur = start;
            }
            continue;
        }
        let take = |i: &mut usize| -> f32 {
            let v = t[*i].parse::<f32>().unwrap_or(0.0);
            *i += 1;
            v
        };
        match cmd {
            'M' => {
                cur = Point::new(take(&mut i), take(&mut i));
                start = cur;
                cmd = 'L';
            }
            'm' => {
                cur = Point::new(cur.x + take(&mut i), cur.y + take(&mut i));
                start = cur;
                cmd = 'l';
            }
            'L' => {
                let e = Point::new(take(&mut i), take(&mut i));
                p.line(cur, e, color, w);
                cur = e;
            }
            'l' => {
                let e = Point::new(cur.x + take(&mut i), cur.y + take(&mut i));
                p.line(cur, e, color, w);
                cur = e;
            }
            'H' => {
                let e = Point::new(take(&mut i), cur.y);
                p.line(cur, e, color, w);
                cur = e;
            }
            'h' => {
                let e = Point::new(cur.x + take(&mut i), cur.y);
                p.line(cur, e, color, w);
                cur = e;
            }
            'V' => {
                let e = Point::new(cur.x, take(&mut i));
                p.line(cur, e, color, w);
                cur = e;
            }
            'v' => {
                let e = Point::new(cur.x, cur.y + take(&mut i));
                p.line(cur, e, color, w);
                cur = e;
            }
            'A' | 'a' => {
                let r = take(&mut i);
                let _ry = take(&mut i);
                let _rot = take(&mut i);
                let flags = (take(&mut i) != 0.0, take(&mut i) != 0.0);
                let (x, y) = (take(&mut i), take(&mut i));
                let end = if cmd == 'a' {
                    Point::new(cur.x + x, cur.y + y)
                } else {
                    Point::new(x, y)
                };
                arc(p, cur, end, r, flags, color, w);
                cur = end;
            }
            _ => i += 1,
        }
    }
}

/// An endpoint arc: the two centres the chord allows, one of which matches the
/// large/sweep flags.
fn arc(
    p: &mut dyn Painter,
    a: Point,
    b: Point,
    r: f32,
    (large, sweep): (bool, bool),
    color: Color,
    w: f32,
) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let chord = (dx * dx + dy * dy).sqrt();
    if chord == 0.0 || r <= 0.0 {
        return;
    }
    let h = (r * r - (chord / 2.0).powi(2)).max(0.0).sqrt();
    let (ux, uy) = (dx / chord, dy / chord);
    let (px, py) = (-uy, ux);
    let (mx, my) = ((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);

    for sign in [1.0f32, -1.0] {
        let c = Point::new(mx + px * h * sign, my + py * h * sign);
        let a0 = (a.y - c.y).atan2(a.x - c.x) / std::f32::consts::TAU;
        let a1 = (b.y - c.y).atan2(b.x - c.x) / std::f32::consts::TAU;
        let mut d = a1 - a0;
        if sweep {
            while d <= 0.0 {
                d += 1.0;
            }
        } else {
            while d >= 0.0 {
                d -= 1.0;
            }
        }
        if (d.abs() > 0.5) == large {
            p.arc(c, r, a0, a0 + d, color, w);
            return;
        }
    }
}
