//! The native host: a window that draws the deck with `egui`'s painter.
//!
//! Everything interesting is elsewhere. This file is three translations and no
//! decisions: points into `egui`'s space, four primitives into four `egui` calls,
//! and key presses into [`Command`]s. If something here needs a rule, the rule
//! belongs in the lib.

use std::sync::mpsc::Receiver;

use eframe::egui;

use crate::deck::{Command, Deck};
use crate::draw::{self, search_box};
use crate::follow::Event;
use crate::painter::{Align, Color, Painter, Point, Rect};

/// The window's state: one deck, one view switch, and — when the log is still
/// being written — the channel it arrives on.
pub struct DeckApp {
    pub deck: Deck,
    /// Track view or table view — the same log, two questions (ADR-0002 §8).
    pub table_view: bool,
    /// Which layout is on screen; `l` cycles it.
    pub layout: &'static str,
    /// `Some` while a run is being followed. Entries are appended as they come;
    /// the layout is derived from the log, so nothing has to be rebuilt.
    pub following: Option<Receiver<Event>>,
}

impl DeckApp {
    pub fn new(deck: Deck) -> Self {
        Self {
            deck,
            layout: "railroad",
            table_view: false,
            following: None,
        }
    }

    /// Watch a run instead of replaying one. Takes the receiving end of
    /// `follow::follow`.
    pub fn following(mut self, entries: Receiver<Event>) -> Self {
        self.following = Some(entries);
        self
    }

    /// Whatever has arrived since the last frame, handed to the deck one event at
    /// a time. The rule for what an event does to the log lives in `Deck::watch`;
    /// this is the window's half: drain, and ask to be called back for the next
    /// firing while the run is still going.
    fn drain(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.following.take() else {
            return;
        };
        for event in rx.try_iter() {
            if self.deck.watch(event) {
                ctx.request_repaint();
                return;
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
        self.following = Some(rx);
    }

    fn key(&mut self, key: &egui::Key, modifiers: egui::Modifiers) {
        let cmd = match key {
            egui::Key::Enter => Some(Command::Commit),
            egui::Key::Escape => Some(Command::Cancel),
            egui::Key::Tab => Some(if modifiers.shift {
                Command::Prev
            } else {
                Command::Next
            }),
            egui::Key::Backspace => Some(Command::Backspace),
            egui::Key::J if modifiers.alt => Some(Command::Next),
            egui::Key::K if modifiers.alt => Some(Command::Prev),
            egui::Key::ArrowRight => Some(Command::PlayheadNext),
            egui::Key::ArrowLeft => Some(Command::PlayheadPrev),
            egui::Key::Z if modifiers.command => Some(Command::Undo),
            _ => None,
        };
        if let Some(cmd) = cmd {
            self.deck.handle(cmd);
        }
    }

    fn text(&mut self, text: &str) {
        // A key that means something only when nothing is being typed: the rest
        // goes into whichever buffer is open.
        let typing = self.deck.typing();
        if !typing {
            match text {
                "/" => {
                    self.deck.handle(Command::OpenSearch);
                    return;
                }
                "r" => {
                    self.deck.handle(Command::BeginRename);
                    return;
                }
                "n" => {
                    self.deck.handle(Command::BeginNewNode);
                    return;
                }
                "e" => {
                    self.deck.handle(Command::BeginNewEdge);
                    return;
                }
                "t" => {
                    self.table_view = !self.table_view;
                    return;
                }
                _ => {}
            }
        }
        for c in text.chars() {
            self.deck.handle(Command::Char(c));
        }
    }
}

impl eframe::App for DeckApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain(ui.ctx());
        let mut keys: Vec<(egui::Key, egui::Modifiers)> = Vec::new();
        let mut texts: Vec<String> = Vec::new();
        ui.ctx().input(|i| {
            for ev in &i.events {
                match ev {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => keys.push((*key, *modifiers)),
                    egui::Event::Text(t) => texts.push(t.clone()),
                    _ => {}
                }
            }
        });
        for (k, m) in keys {
            self.key(&k, m);
        }
        for t in texts {
            self.text(&t);
        }

        let (response, painter) =
            ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let origin = response.rect.min;
        // The window is the frame here too, or a narrow one squeezes the diagram instead
        // of wrapping it. A resize re-fits: the zoom the reader picked was for the size
        // that window had when they picked it.
        self.deck
            .sized(self.layout, (response.rect.width(), response.rect.height()));
        // A click picks the token under the pointer. The deck is keyboard-first — `l`, `/`,
        // `t` are how you move — but a diagram you can point at is a diagram you can click,
        // and this is the one place the mouse has something to say.
        if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            self.deck.click_at(
                self.layout,
                Point::new(at.x - origin.x, at.y - origin.y),
            );
        }
        let mut p = EguiPainter { p: painter, origin };
        if self.table_view {
            draw::draw_table(&mut p, &self.deck.table());
        } else {
            let l = self.deck.layout(self.layout);
            draw::draw(&mut p, &self.deck, &*l);
            // One box, four uses: the search filter, a rename, a new node's line,
            // and the port an edge lands on. The host only decides where it goes.
            let line = self.deck.box_line();
            if let Some((typed, hint)) = line {
                let box_rect = search_box(&*l);
                p.rect(box_rect, draw::BLOCK, Some((draw::SELECT, 1.0)));
                p.text(
                    Point::new(box_rect.x + 8.0, box_rect.center().y),
                    14.0,
                    Align::Left,
                    draw::TEXT,
                    &format!("{typed}   {hint}"),
                );
            }
        }
        ui.ctx().request_repaint();
    }
}

/// `egui`'s painter, seen through the deck's four primitives.
struct EguiPainter {
    p: egui::Painter,
    origin: egui::Pos2,
}

fn at(origin: egui::Pos2, p: Point) -> egui::Pos2 {
    egui::pos2(origin.x + p.x, origin.y + p.y)
}

fn on(origin: egui::Pos2, r: Rect) -> egui::Rect {
    egui::Rect::from_min_size(at(origin, Point::new(r.x, r.y)), egui::vec2(r.w, r.h))
}

fn ink(c: Color) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c.0, c.1, c.2, c.3)
}

impl Painter for EguiPainter {
    fn rect(&mut self, r: Rect, fill: Color, stroke: Option<(Color, f32)>) {
        let rect = on(self.origin, r);
        self.p
            .rect_filled(rect, egui::CornerRadius::ZERO, ink(fill));
        if let Some((c, w)) = stroke {
            self.p.rect_stroke(
                rect,
                egui::CornerRadius::ZERO,
                egui::Stroke::new(w, ink(c)),
                egui::StrokeKind::Inside,
            );
        }
    }

    fn round_rect(
        &mut self,
        r: crate::painter::Rect,
        radius: f32,
        fill: crate::painter::Color,
        stroke: Option<(crate::painter::Color, f32)>,
    ) {
        let rect = on(self.origin, r);
        self.p.rect(
            rect,
            radius,
            ink(fill),
            stroke.map_or(egui::Stroke::NONE, |(c, w)| egui::Stroke::new(w, ink(c))),
            egui::StrokeKind::Inside,
        );
    }

    fn line(&mut self, a: Point, b: Point, color: Color, width: f32) {
        self.p.line_segment(
            [at(self.origin, a), at(self.origin, b)],
            egui::Stroke::new(width, ink(color)),
        );
    }

    fn arc(&mut self, center: Point, radius: f32, from: f32, to: f32, color: Color, width: f32) {
        // A polyline: `egui` has no arc, and the deck's budget is four primitives,
        // not "whatever the host happens to have".
        const STEPS: usize = 24;
        let c = at(self.origin, center);
        let mut prev = None;
        for i in 0..=STEPS {
            let t = from + (to - from) * (i as f32 / STEPS as f32);
            let angle = t * std::f32::consts::TAU;
            let p = egui::pos2(c.x + radius * angle.cos(), c.y + radius * angle.sin());
            if let Some(q) = prev {
                self.p
                    .line_segment([q, p], egui::Stroke::new(width, ink(color)));
            }
            prev = Some(p);
        }
    }

    fn text(&mut self, at_point: Point, size: f32, align: Align, color: Color, text: &str) {
        let anchor = match align {
            Align::Left => egui::Align2::LEFT_CENTER,
            Align::Center => egui::Align2::CENTER_CENTER,
            Align::Right => egui::Align2::RIGHT_CENTER,
        };
        self.p.text(
            at(self.origin, at_point),
            anchor,
            text,
            egui::FontId::proportional(size),
            ink(color),
        );
    }
}
