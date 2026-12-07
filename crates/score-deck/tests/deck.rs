// Everything the deck decides is decided here: layers, columns, what a key does,
// what the checker refused. No window, no DOM, no pixels — the hosts only draw and
// translate keys (ADR-0002 §验收).

use score_core::{Methods, exec, validate::validate_with};
use score_deck::{Command, Deck, End, Record, layouts, table, tracks};

fn parse(src: &str) -> score_core::Graph {
    score_lang::parse(src).expect("parse")
}

fn ready(src: &str) -> (score_core::Graph, score_core::Run) {
    let mut g = parse(src);
    validate_with(&mut g, &Methods::std()).expect("the example is valid");
    let r = exec::run(&g, true).expect("run");
    (g, r)
}

const FORK: &str = include_str!("../../../examples/fork.score");
const RING: &str = include_str!("../../../examples/ring.score");
const MERGE: &str = include_str!("../../../examples/merge.score");
const SUM: &str = include_str!("../../../examples/sum.score");
const BRANCH: &str = include_str!("../../../examples/branch.score");

/// The name a node got. A node the text only mentions on the right of an edge is
/// named after its op with a suffix (`print_1`), so a test asks the graph instead
/// of guessing.
fn named(g: &score_core::Graph, op: &str) -> String {
    g.nodes
        .iter()
        .find(|n| n.op == op)
        .unwrap_or_else(|| panic!("no `{op}` node"))
        .name
        .clone()
}

#[test]
fn the_spine_is_the_log_and_every_step_is_a_token_on_it() {
    let (g, r) = ready(FORK);
    let t = tracks(&g, &r.entries);
    let names: Vec<&str> = t.steps.iter().map(|s| s.node.as_str()).collect();
    assert_eq!(names, ["v", "enrich", "aa", "p", "q"]);

    // The railroad layout puts every step on one rail, in log order, and nothing
    // hangs below a fork: both arms ran.
    let l = layouts::build("railroad", &t);
    let places = l.places();
    assert_eq!(places.len(), 5);
    let y0 = places[0].rect.center().y;
    for (i, place) in places.iter().enumerate() {
        assert_eq!(place.node, names[i]);
        assert!(
            (place.rect.center().y - y0).abs() < 0.5,
            "{} is on the rail",
            place.node
        );
        if i > 0 {
            assert!(place.rect.x >= places[i - 1].rect.x + places[i - 1].rect.w);
        }
        assert!(!place.skipped);
    }
    assert!(t.unused.is_empty());
}

#[test]
fn a_ring_is_one_step_that_turned_five_times() {
    let (g, r) = ready(RING);
    let print = named(&g, "print");
    let t = tracks(&g, &r.entries);

    let names: Vec<&str> = t.steps.iter().map(|s| s.node.as_str()).collect();
    assert_eq!(
        names,
        ["zero", "one", "acc", print.as_str()],
        "five turns is one step, not five"
    );
    assert_eq!(t.step("acc").expect("acc").turns, 5);
    assert!(t.skipped().is_empty(), "a ring has no alternatives");
}

#[test]
fn a_branch_hangs_its_skipped_arm_below_the_step_that_chose() {
    let (g, r) = ready(BRANCH);
    let t = tracks(&g, &r.entries);
    let n = t.step("n").expect("n is a step");
    let arm: Vec<&str> = n.arms.iter().map(|a| a.node.as_str()).collect();
    assert_eq!(arm, ["print_2"], "only the road not taken hangs below");

    // The layouts agree on the facts, each in its own geometry.
    let l = layouts::build("railroad", &t);
    let step = l.places().iter().find(|p| p.node == "n").expect("n");
    let skipped = l
        .places()
        .iter()
        .find(|p| p.node == "print_2")
        .expect("print_2");
    assert!(skipped.skipped);
    assert!(skipped.rect.y > step.rect.y, "an alternative is not a rank");
}

#[test]
fn search_cycles_then_commit_selects() {
    let (g, r) = ready(RING);
    let mut d = Deck::with_run(g, &r);

    d.handle(Command::OpenSearch);
    for c in "ac".chars() {
        d.handle(Command::Char(c));
    }
    // A query matches nodes first and edges after: `acc` matches the node and the
    // two edges that run through it, and the node is what the cursor starts on.
    assert!(
        d.hits.len() > 1,
        "edges through `acc` match too: {:?}",
        d.hits
    );
    assert_eq!(d.hits[0], score_deck::Selection::Node("acc".to_string()));
    assert_eq!(d.highlighted().as_deref(), Some("acc"));

    d.handle(Command::Commit);
    assert!(d.query.is_none(), "committing closes the search box");
    assert_eq!(
        d.selection,
        Some(score_deck::Selection::Node("acc".to_string()))
    );
}

#[test]
fn search_matches_edges_by_their_two_ends() {
    let (g, r) = ready(FORK);
    let mut d = Deck::with_run(g, &r);

    d.handle(Command::OpenSearch);
    for c in "enrich".chars() {
        d.handle(Command::Char(c));
    }
    d.handle(Command::Commit);
    // `enrich` is both a node and the tail of its edges: the first hit is the node,
    // which is the order the filter promises (nodes, then edges).
    assert_eq!(
        d.selection,
        Some(score_deck::Selection::Node("enrich".to_string()))
    );
}

#[test]
fn a_rename_is_checked_and_undo_brings_the_old_value_back() {
    let (g, r) = ready(FORK);
    let mut d = Deck::with_run(g, &r);

    assert!(d.rename_node("enrich", "lift"));
    assert!(d.graph.node("lift").is_some());
    assert!(d.graph.node("enrich").is_none());
    // Everything that named it followed: the edges into and out of it.
    assert!(d.graph.edges.iter().any(|e| e.from.0 == "lift"));
    assert!(d.graph.edges.iter().any(|e| e.to.0 == "lift"));
    assert!(d.message.is_none());

    assert!(d.undo());
    assert!(d.graph.node("enrich").is_some());
    assert!(d.graph.node("lift").is_none());
}

#[test]
fn an_edit_that_leaves_the_graph_unchecked_still_lands() {
    let (g, r) = ready(FORK);
    let mut d = Deck::with_run(g, &r);
    let before = d.graph.clone();

    // Two nodes cannot share a name. The edit lands anyway — a graph under
    // construction passes through states that do not check (ADR-0002 §6) — and
    // what the checker says is kept, in its own words, as a note.
    assert!(d.rename_node("enrich", "v"), "not refused at the door");
    assert!(d.message.is_none(), "the deck itself did not speak");
    let note = d.draft.clone().expect("the checker has something to say");
    assert!(note.contains('v'), "{note}");
    assert_ne!(d.graph, before);

    assert!(d.undo());
    assert_eq!(d.graph, before, "undo is keeping the value");
    assert!(d.draft.is_none(), "the old value checks");

    // Wiring is noted the same way: `aa.out` already feeds `q` through a `[*]`
    // arm, and a port takes one of them.
    let (g, r) = ready(FORK);
    let mut d = Deck::with_run(g, &r);
    let into_p = d
        .graph
        .edges
        .iter()
        .position(|e| e.to.0 == "p")
        .expect("the fork feeds p");
    assert!(d.retarget(into_p, End::From, "aa"));
    let why = d.draft.clone().unwrap_or_default();
    assert!(why.contains("2 `[*]` arms"), "{why}");
}

#[test]
fn a_node_is_built_from_the_line_you_type_and_wired_from_a_port_list() {
    let (g, _r) = ready(SUM);
    let mut d = Deck::new(g, vec![]);

    // `n`: the language's own shape, as a line.
    d.handle(Command::BeginNewNode);
    for c in "t = add(b: 3)".chars() {
        d.handle(Command::Char(c));
    }
    d.handle(Command::Commit);
    let t = d
        .graph
        .nodes
        .iter()
        .find(|n| n.name == "t")
        .expect("the node lands");
    assert_eq!(t.op, "add");
    assert!(matches!(t.args.get("b"), Some(score_core::Arg::Lit(_))));
    assert!(d.new_node.is_none(), "the buffer closed");
    let note = d.draft.clone().expect("nothing feeds `t.a` yet");
    assert!(note.contains('a'), "{note}");

    // `e`: the filter offers ports, not the nodes that own them (ADR-0002 §5).
    d.selection = Some(score_deck::Selection::Node(named(&d.graph, "lit")));
    d.handle(Command::BeginNewEdge);
    let all: Vec<String> = d.ports.iter().map(|p| p.label()).collect();
    assert!(all.iter().any(|l| l == "t.a"), "{all:?}");
    for c in "t.".chars() {
        d.handle(Command::Char(c));
    }
    assert!(d.ports.iter().all(|p| p.node == "t"), "{:?}", d.ports);
    assert_eq!(d.highlighted_port().as_deref(), Some("t.a"));
    d.handle(Command::Commit);

    let from = named(&d.graph, "lit");
    assert!(
        d.graph
            .edges
            .iter()
            .any(|e| e.from.0 == from && e.to == ("t".to_string(), "a".to_string())),
        "{:?}",
        d.graph.edges
    );
    assert!(d.draft.is_none(), "wired: {:?}", d.draft);
}

#[test]
fn a_line_that_is_not_a_node_keeps_its_own_sentence() {
    let (g, _r) = ready(SUM);
    let mut d = Deck::new(g, vec![]);
    let before = d.graph.clone();

    assert!(!d.add_node("t add(b: 3)"), "no `=` in it");
    assert!(
        d.message.clone().unwrap_or_default().contains("name = op"),
        "{:?}",
        d.message
    );
    assert!(!d.can_undo(), "a sentence from the deck, not an edit");
    assert_eq!(d.graph, before);

    // No graph has two nodes with one name; this is the deck's rule, and saying it
    // here is cheaper than letting the checker find it later.
    assert!(!d.add_node("a = add(b: 1)"));
    assert!(
        d.message.clone().unwrap_or_default().contains("already a node"),
        "{:?}",
        d.message
    );
    assert_eq!(d.graph, before);
}

#[test]
fn the_table_has_a_row_per_node_and_a_column_per_firing() {
    let (_, r) = ready(FORK);
    let t = table(&r.entries);
    assert_eq!(t.columns.len(), r.entries.len());
    assert_eq!(t.rows.len(), 5);
    let first = &t.rows[0];
    assert_eq!(first.node, "v");
    assert!(first.cells.values().any(|c| c.value == "1"));
}

#[test]
fn drawing_has_one_token_per_step_and_a_rail_that_returns() {
    let (g, r) = ready(RING);
    let print = named(&g, "print");
    let d = Deck::with_run(g, &r);
    let l = d.layout("railroad");
    let mut rec = Record::new();
    score_deck::draw::draw(&mut rec, &d, &*l);

    assert!(rec.rects().count() >= l.places().len());
    for name in ["zero", "one", "acc", print.as_str()] {
        assert!(rec.texts().any(|t| t == name), "`{name}` is drawn");
    }
    assert!(rec.arcs() >= 4, "corners: {}", rec.arcs());
    assert!(rec.texts().any(|t| t == "x5"), "the repeat is stated");

    let mut t = Record::new();
    score_deck::draw::draw_table(&mut t, &d.table());
    assert!(t.texts().any(|s| s == "acc"));
}

/// Two layouts, one deck: the facts do not change, the picture does. This is what the
/// trait is for — the commands, the checker and the table view never learn about it.
#[test]
fn a_layout_is_swappable_by_name() {
    let (g, r) = ready(RING);
    let d = Deck::with_run(g, &r);
    let rail = d.layout("railroad");
    let field = d.layout("force");

    assert_eq!(rail.name(), "railroad");
    assert_eq!(field.name(), "force");

    let mut a: Vec<&str> = rail.places().iter().map(|p| p.node.as_str()).collect();
    let mut b: Vec<&str> = field.places().iter().map(|p| p.node.as_str()).collect();
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b, "the same nodes are on the page");

    // And they really are different pictures: same node, different place.
    let pos = |l: &dyn score_deck::DeckLayout, n: &str| {
        l.places()
            .iter()
            .find(|p| p.node == n)
            .map(|p| (p.rect.x, p.rect.y))
    };
    assert_ne!(pos(&*rail, "acc"), pos(&*field, "acc"));

    // A key cycles them, and the last one comes back to the first.
    let mut seen = vec![rail.name()];
    let mut name = layouts::next(rail.name());
    while name != rail.name() {
        seen.push(name);
        name = layouts::next(name);
    }
    assert_eq!(seen, ["railroad", "force"]);
}

#[test]
fn an_edge_can_be_re_pointed_and_the_old_value_is_kept_for_undo() {
    let (g, r) = ready(FORK);
    let mut d = Deck::with_run(g, &r);
    let into_p = d
        .graph
        .edges
        .iter()
        .position(|e| e.to.0 == "p")
        .expect("the fork feeds p");
    assert_eq!(d.graph.edges[into_p].from.0, "enrich");

    assert!(d.retarget(into_p, End::From, "v"), "{:?}", d.message);
    assert_eq!(d.graph.edges[into_p].from.0, "v");
    assert_eq!(d.selection, Some(score_deck::Selection::Edge(into_p)));

    assert!(d.undo());
    assert_eq!(d.graph.edges[into_p].from.0, "enrich");
}

#[test]
fn the_svg_host_draws_the_same_picture_without_a_window() {
    let (g, r) = ready(RING);
    let print = named(&g, "print");
    let d = Deck::with_run(g, &r);
    let svg = score_deck::svg::to_svg(&d);

    assert!(svg.starts_with("<svg"), "a document, not a dump");
    for name in ["zero", "one", "acc", print.as_str()] {
        assert!(
            svg.contains(&format!(">{name}</text>")),
            "`{name}` is drawn"
        );
    }
    // The ring is a path with an arc command: same rule as the egui host, which
    // means the arc angle arithmetic is exercised without a GPU.
    assert!(svg.contains(" A "), "the back edge became an arc");

    let t = score_deck::svg::table_to_svg(&d.table());
    assert!(t.contains("<text"), "the table is a grid of text");
}

fn overlap(a: score_deck::Rect, b: score_deck::Rect) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
}

/// Two tokens never share a spot in the railroad layout. Worth a test because that
/// layout is arithmetic: an arm wider than the token above it, or a value label one
/// gap too high, would draw two names on top of each other and still "work".
#[test]
fn no_two_tokens_overlap() {
    for src in [FORK, RING, MERGE, BRANCH] {
        let (g, r) = ready(src);
        let t = tracks(&g, &r.entries);
        let l = layouts::build("railroad", &t);
        let places = l.places();
        for i in 0..places.len() {
            for j in i + 1..places.len() {
                assert!(
                    !overlap(places[i].rect, places[j].rect),
                    "`{}` and `{}` overlap in {:?}",
                    places[i].node,
                    places[j].node,
                    &src[..16]
                );
            }
        }
    }
}

/// The force layout is deterministic: no clock, no rng, so the same program draws the
/// same field twice.
#[test]
fn the_field_is_the_same_every_time() {
    let (g, r) = ready(RING);
    let t = tracks(&g, &r.entries);
    let a = layouts::build("force", &t);
    let b = layouts::build("force", &t);
    let pos = |l: &dyn score_deck::DeckLayout| {
        l.places()
            .iter()
            .map(|p| (p.node.clone(), p.rect.x, p.rect.y))
            .collect::<Vec<_>>()
    };
    assert_eq!(pos(&*a), pos(&*b));
}

/// Following a run hands over the same firings a finished run left behind, in the
/// same order, and then says it is over. The window is only a reader of this.
#[test]
fn following_a_run_hands_over_the_firings_it_will_have() {
    let (g, whole) = ready(RING);
    let events = score_deck::follow::follow(g);
    let mut got = Vec::new();
    let mut ended = false;
    while let Ok(event) = events.recv() {
        match event {
            score_deck::follow::Event::Fired(e) => got.push(e),
            score_deck::follow::Event::Done(end) => {
                end.expect("the run finished");
                ended = true;
            }
        }
    }
    assert!(ended, "the channel closes after the end");
    assert_eq!(got, whole.entries, "the same firings, in the order they fired");
}

/// A run that fails says so on the same channel, in the engine's words: a window
/// watching a broken program has to show the refusal rather than sit blank.
#[test]
fn a_followed_run_that_fails_says_why() {
    // `bound.score` calls a method the CLI's stack does not have, and
    // `follow` builds the same stack.
    let g = parse(include_str!("../../../examples/bound.score"));
    let events = score_deck::follow::follow(g);
    let mut why = None;
    while let Ok(event) = events.recv() {
        if let score_deck::follow::Event::Done(end) = event {
            why = Some(end.expect_err("the run cannot finish"));
        }
    }
    let why = why.expect("the channel closes after the end");
    assert!(
        why.contains("no method `recall`"),
        "the refusal is the engine's own: {why}"
    );
}

/// A firing that arrives while the window is open lands at the end of the log,
/// and the playhead goes with it only if it was already there: scrubbing back is
/// the reader saying where they are, and a run finishing does not move them.
#[test]
fn a_followed_firing_lands_at_the_end_and_leaves_a_scrubbed_reader_alone() {
    use score_deck::follow::Event;
    let (g, whole) = ready(RING);
    let mut deck = Deck::new(g, Vec::new());
    for entry in whole.entries.iter().take(3) {
        assert!(!deck.watch(Event::Fired(entry.clone())), "not the end");
    }
    assert_eq!(deck.playhead, 3, "watching the end means staying at it");

    deck.handle(Command::PlayheadPrev);
    let put = deck.playhead;
    deck.watch(Event::Fired(whole.entries[3].clone()));
    assert_eq!(deck.playhead, put, "the cursor is the reader's");
    assert_eq!(deck.entries.len(), 4, "the firing landed all the same");

    assert!(deck.watch(Event::Done(Err("run failed: boom".into()))));
    assert_eq!(
        deck.message.as_deref(),
        Some("run failed: boom"),
        "the refusal is shown as the engine worded it"
    );
}

/// The browser host is told the picture as bytes. What it is told must be the same
/// primitives, in the same order, that the recorder sees — otherwise the two hosts
/// are drawing two different programs ([ADR-0002] §1: one painter, four primitives).
#[test]
fn the_canvas_gets_the_same_shapes_the_recorder_sees() {
    use score_deck::host_canvas::{self, Shape as Cmd};

    let (g, r) = ready(RING);
    let d = Deck::with_run(g, &r);
    let bytes = host_canvas::picture(&d, "railroad");
    let (w, h, mine) = host_canvas::decode(&bytes).expect("the buffer decodes");

    let l = d.layout("railroad");
    let (lw, lh) = l.size();
    assert_eq!((w, h), (lw, lh), "the page is told the size the layout wants");

    let mut rec = Record::new();
    score_deck::draw::draw(&mut rec, &d, &*l);
    assert_eq!(mine.len(), rec.shapes.len(), "{mine:?}");
    for (a, b) in mine.iter().zip(rec.shapes.iter()) {
        let same = match (a, b) {
            // A rounded token is a look: the recorder's default rounds nothing, so
            // the rectangle is what both of them carry.
            (Cmd::Rect(r1, f1, s1), score_deck::Shape::Rect { r: r2, fill: f2, stroke: s2 })
            | (Cmd::RoundRect(r1, _, f1, s1), score_deck::Shape::Rect { r: r2, fill: f2, stroke: s2 }) => {
                r1 == r2 && f1 == f2 && s1 == s2
            }
            (Cmd::Line(a1, b1, c1, w1), score_deck::Shape::Line { a: a2, b: b2, color: c2, width: w2 }) => {
                a1 == a2 && b1 == b2 && c1 == c2 && w1 == w2
            }
            (
                Cmd::Arc(c1, r1, f1, t1, col1, w1),
                score_deck::Shape::Arc { center, radius, from, to, color, width },
            ) => c1 == center && r1 == radius && f1 == from && t1 == to && col1 == color && w1 == width,
            (Cmd::Text(p1, s1, a1, c1, t1), score_deck::Shape::Text { at, size, align, color, text }) => {
                p1 == at && s1 == size && a1 == align && c1 == color && t1 == text
            }
            _ => false,
        };
        assert!(same, "{a:?} is not {b:?}");
    }
}

/// The table is the other question about the same log, and the page asks it the same
/// way the window does — by name (ADR-0002 §8).
#[test]
fn the_page_can_show_the_table_too() {
    use score_deck::host_canvas;

    let (g, r) = ready(RING);
    let d = Deck::with_run(g, &r);
    let bytes = host_canvas::picture(&d, "table");
    let (w, h, shapes) = host_canvas::decode(&bytes).expect("the buffer decodes");

    let t = d.table();
    assert_eq!((w, h), score_deck::draw::table_size(&t), "the page sizes to it");
    let mut rec = Record::new();
    score_deck::draw::draw_table(&mut rec, &t);
    assert_eq!(shapes.len(), rec.shapes.len(), "{shapes:?}");
    assert!(
        !shapes
            .iter()
            .any(|s| matches!(s, host_canvas::Shape::Arc(..))),
        "a table has no rails: {shapes:?}"
    );
}

/// Watching a log that is being written: new firings land at the end, and a reader
/// who scrubbed back is left where they put the playhead. One rule, used by the
/// channel in the window and by the polling page.
#[test]
fn a_reader_who_scrubbed_back_is_not_dragged_to_the_end() {
    let (g, r) = ready(RING);
    let mut d = Deck::with_run(g, &r);
    let n = d.entries.len();
    assert!(n > 2, "the ring fires more than twice");

    d.playhead = 1;
    assert!(d.extend(r.entries.iter().cloned()), "the same entries are new again");
    assert_eq!(d.playhead, 1, "the cursor is the reader's");

    d.playhead = d.entries.len();
    let grew = d.entries.len() + 1;
    d.extend(r.entries.iter().take(1).cloned());
    assert_eq!(d.entries.len(), grew);
    assert_eq!(d.playhead, grew, "watching the end means following it");
}

/// A journal that was rewritten under the reader — a compaction kept only what a snapshot
/// did not already say — is a new log, not a shorter one to be ignored. The camera, the
/// layout and the playhead are about where the reader is looking, so they stay.
#[test]
fn a_journal_that_was_rewritten_under_the_reader_is_the_log_now() {
    let (g, r) = ready(RING);
    let mut d = Deck::with_run(g, &r);
    let n = d.entries.len();
    let camera = d.view;
    let picked = d.selection.clone();

    assert!(
        !d.replaced(r.entries.clone()),
        "the same log says nothing new"
    );
    assert_eq!(d.view, camera);

    let shorter: Vec<_> = r.entries[1..].to_vec();
    assert!(d.replaced(shorter.clone()), "a different log is news");
    assert_eq!(d.entries.len(), n - 1);
    assert_eq!(d.view, camera, "the camera did not move");
    assert_eq!(d.selection, picked, "and neither did the selection");
    assert!(d.playhead <= d.entries.len(), "the playhead stays inside the log");
}

/// A page is a page: nothing the layouts draw may fall outside the size they ask for.
/// The failure this pins was real — a repeated node on the first row put its `x2` label
/// above the top edge, where a canvas simply stops drawing it.
#[test]
fn nothing_is_drawn_outside_the_page() {
    use score_deck::host_canvas::{self, Shape as Cmd};

    let (g, r) = ready(RING);
    let d = Deck::with_run(g, &r);
    for view in ["railroad", "force"] {
        let (w, h, shapes) = host_canvas::decode(&host_canvas::picture(&d, view))
            .unwrap_or_else(|e| panic!("{view}: {e}"));
        let inside = |x: f32, y: f32, what: &str| {
            assert!(
                (0.0..=w).contains(&x) && (0.0..=h).contains(&y),
                "{view}: {what} at ({x:.1}, {y:.1}) is outside a {w:.0}x{h:.0} page"
            );
        };
        for s in &shapes {
            match s {
                Cmd::Rect(rect, ..) | Cmd::RoundRect(rect, ..) => {
                    inside(rect.x, rect.y, "a corner");
                    inside(rect.x + rect.w, rect.y + rect.h, "a corner");
                }
                Cmd::Line(a, b, ..) => {
                    inside(a.x, a.y, "a line end");
                    inside(b.x, b.y, "a line end");
                }
                Cmd::Arc(c, radius, ..) => {
                    inside(c.x - radius, c.y - radius, "an arc edge");
                    inside(c.x + radius, c.y + radius, "an arc edge");
                }
                // Text sits ON its baseline, so its box starts one cap-height higher.
                Cmd::Text(at, size, _, _, text) => {
                    inside(at.x, at.y - size, text);
                    inside(at.x, at.y, text);
                }
            }
        }
    }
}

/// The camera is the only thing between a page and a window, so it has to be the same
/// thing in both directions: a click where a token was painted must select that token.
#[test]
fn a_click_lands_where_the_camera_painted_the_token() {
    use score_deck::painter::Point;
    use score_deck::view::View;

    let (g, r) = ready(RING);
    let mut d = Deck::with_run(g, &r);
    let places = d.layout("railroad").places().to_vec();
    assert!(!places.is_empty(), "the example draws something to click");

    d.view = View {
        scale: 0.5,
        origin: Point::new(11.0, 7.0),
    };
    for place in &places {
        let on_screen = d.view.to_screen(place.rect.center());
        let hit = score_deck::layouts::hit_in(&places, d.view, on_screen)
            .unwrap_or_else(|| panic!("nothing under {:?}", place.node));
        assert_eq!(hit.node, place.node, "the camera put the click elsewhere");
    }
}

/// Zooming in is not offered: a page at 1:1 is as large as this tool draws, and a small
/// page in a big window is centred rather than enlarged. Shrinking is the useful half.
#[test]
fn the_camera_shrinks_a_large_page_and_never_enlarges_a_small_one() {
    use score_deck::painter::Rect;
    use score_deck::view::View;

    let small = View::fit(Rect::new(0.0, 0.0, 300.0, 80.0), (1200.0, 800.0));
    assert_eq!(small.scale, 1.0, "a page that fits is not enlarged");
    assert_eq!(small.origin, score_deck::painter::Point::new(-450.0, -360.0), "and it is centred");

    let large = View::fit(Rect::new(0.0, 0.0, 3000.0, 1000.0), (1200.0, 800.0));
    assert!(large.scale < 1.0, "a page wider than the window is shrunk");
    assert_eq!(large.scale, 0.4, "by the tighter of the two sides");
}

/// A spine wider than the window wraps into rows rather than being squeezed: 1:1 is the
/// smallest type this tool draws, so a narrow window is a reason to be taller, not a
/// reason to be illegible.
#[test]
fn a_narrow_window_wraps_the_spine_instead_of_squeezing_it() {
    let (g, r) = ready(MERGE);
    let mut d = Deck::with_run(g, &r);
    let tokens = d.layout("railroad").places().len();
    let natural = d.layout("railroad").size();
    assert!(natural.0 > 300.0, "the example is wider than the window used here");

    d.viewport = Some((300.0, 700.0));
    let wrapped = d.layout("railroad").size();
    // 306, not 300: a token wider than the window cannot be split, so the page is as
    // wide as that token. What matters is that it came down from 494 and did not get
    // squeezed into unreadable type.
    assert!(
        wrapped.0 < natural.0 && wrapped.0 <= 320.0,
        "the wrap brought the page near the window: {wrapped:?} vs {natural:?}"
    );
    assert!(wrapped.1 > natural.1, "the page is taller: {wrapped:?} vs {natural:?}");
    assert_eq!(
        d.layout("railroad").places().len(),
        tokens,
        "wrapping moves tokens, it does not lose them"
    );

    // And a window wide enough keeps the old picture exactly.
    d.viewport = Some((4000.0, 700.0));
    assert_eq!(d.layout("railroad").size(), natural, "a wide window wraps nothing");
}

/// A field in a window bigger than itself is centred in it at its own size — room is
/// not a reason to stretch. A window smaller than the field is left alone: the camera
/// shrinks that, which is what the wheel is for.
#[test]
fn the_field_is_centred_in_a_big_window_and_left_alone_in_a_small_one() {
    let (g, r) = ready(FORK);
    let mut d = Deck::with_run(g, &r);
    let natural = d.layout("force").size();

    d.viewport = Some((900.0, 600.0));
    let big = d.layout("force").size();
    assert!(
        big.0 >= 900.0 && big.1 >= 600.0,
        "a big window is the page: {big:?}"
    );
    for p in d.layout("force").places() {
        assert!(
            p.rect.x >= 0.0 && p.rect.y >= 0.0 && p.rect.x + p.rect.w <= big.0,
            "`{}` is off the page at {:?}",
            p.node,
            p.rect
        );
    }

    d.viewport = Some((120.0, 90.0));
    assert_eq!(
        d.layout("force").size(),
        natural,
        "a window too small to hold the field does not change it"
    );
}

/// A filter that leaves two nodes on a wide page is only half useful if you still have
/// to find them: committing the search moves the camera onto their box.
#[test]
fn finishing_a_search_puts_the_camera_on_what_it_found() {
    let (g, r) = ready(MERGE);
    let mut d = Deck::with_run(g, &r);
    d.viewport = Some((900.0, 600.0));
    d.view = score_deck::view::View::fit(
        score_deck::painter::Rect::new(0.0, 0.0, 494.0, 56.0),
        (900.0, 600.0),
    );
    let before = d.view;

    d.hits = vec![score_deck::deck::Selection::Node("total".into()), score_deck::deck::Selection::Node("print_1".into())];
    assert!(d.fit_to_selection("railroad"), "the camera moved");
    assert_ne!(d.view, before, "and not to where it was");

    // Everything it found is on screen, and nothing is outside the window.
    for place in d.layout("railroad").places() {
        if place.node != "total" && place.node != "print_1" {
            continue;
        }
        let at = d.view.to_screen(place.rect.center());
        assert!(
            (0.0..=900.0).contains(&at.x) && (0.0..=600.0).contains(&at.y),
            "`{}` is off screen at {at:?}",
            place.node
        );
    }

    // A search that found nothing leaves the camera alone.
    d.hits.clear();
    let settled = d.view;
    assert!(!d.fit_to_selection("railroad"));
    assert_eq!(d.view, settled, "no hits, no move");
}

/// Committing a search CLEARS `hits` — the box that held them is gone — so a camera that
/// only read `hits` never moved. This is the state the page is in when it asks: nothing
/// in `hits`, the match in `selection`.
#[test]
fn the_camera_fits_what_a_closed_search_selected() {
    let (g, r) = ready(MERGE);
    let mut d = Deck::with_run(g, &r);
    d.viewport = Some((900.0, 600.0));
    let before = d.view;
    d.hits.clear();
    d.selection = Some(score_deck::deck::Selection::Node("print_1".into()));

    assert!(d.fit_to_selection("railroad"), "the selection is enough to fit");
    assert_ne!(d.view, before);
    let place = d
        .layout("railroad")
        .places()
        .iter()
        .find(|p| p.node == "print_1")
        .expect("the token is drawn")
        .rect
        .center();
    let at = d.view.to_screen(place);
    assert!((0.0..=900.0).contains(&at.x), "{at:?}");
}

/// A wheel is a zoom about the pointer: the page point under it must not move, or the
/// picture slides out from under the hand. The limits live in `View`, so a host cannot
/// offer a zoom the camera does not have.
#[test]
fn a_zoom_holds_the_point_under_the_pointer_still() {
    use score_deck::painter::{Point, Rect};
    use score_deck::view::View;

    let mut v = View::fit(Rect::new(0.0, 0.0, 494.0, 56.0), (900.0, 600.0));
    assert_eq!(v.scale, 1.0, "the page fits, so 1:1");
    let anchor = Point::new(300.0, 200.0);
    let was = v.to_page(anchor);

    v.zoom_about(anchor, 0.5);
    assert!((v.scale - 0.5).abs() < 1e-6, "{}", v.scale);
    let now = v.to_page(anchor);
    assert!(
        (now.x - was.x).abs() < 0.01 && (now.y - was.y).abs() < 0.01,
        "the page point under the pointer moved: {was:?} -> {now:?}"
    );

    // 1:1 is a ceiling: from 0.5, asking for eight times lands on 1.0 and stops there.
    v.zoom_about(anchor, 8.0);
    assert_eq!(v.scale, 1.0, "no zoom in past 1:1");
    let back = v.to_page(anchor);
    assert!(
        (back.x - was.x).abs() < 0.01 && (back.y - was.y).abs() < 0.01,
        "the anchor holds on the way back too: {was:?} -> {back:?}"
    );

    // At 1:1 a zoom in is exactly nothing.
    let held = v;
    v.zoom_about(anchor, 4.0);
    assert_eq!(v, held, "asking for more than 1:1 changes nothing when already there");
}

/// Wires go around tokens, never through them. Reading a screenshot made me report the
/// return rail as crossing the spine; the coordinates say otherwise — it leaves the row at
/// x 217, runs below it at y 64 where no token is, and comes back at x 173, with every
/// horizontal at the row's own y lying in a gap. This pins that.
#[test]
fn no_wire_is_drawn_through_a_token() {
    use score_deck::host_canvas::{self, Shape as Cmd};

    let (g, r) = ready(RING);
    let d = Deck::with_run(g, &r);
    let places = d.layout("railroad").places().to_vec();
    let (_, _, shapes) = host_canvas::decode(&host_canvas::picture(&d, "railroad"))
        .expect("the page decodes");

    let through = |places: &[score_deck::layouts::Place], shapes: &[Cmd]| -> Vec<String> {
        let mut hits = Vec::new();
        for s in shapes {
            let Cmd::Line(a, b, _, weight) = s else { continue };
            if *weight < 3.0 || (a.y - b.y).abs() > 0.5 {
                continue;
            }
            let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
            for p in places {
                let inside_row = a.y > p.rect.y && a.y < p.rect.y + p.rect.h;
                let overlaps = lo < p.rect.x + p.rect.w && hi > p.rect.x;
                if inside_row && overlaps {
                    hits.push(format!("`{}` at y {}", p.node, a.y));
                }
            }
        }
        hits
    };
    assert_eq!(
        through(&places, &shapes),
        Vec::<String>::new(),
        "a wire runs through a token"
    );

    // The check is worth something: a wire drawn through the middle of `acc` is caught.
    let fake = vec![Cmd::Line(
        score_deck::painter::Point::new(180.0, 40.0),
        score_deck::painter::Point::new(210.0, 40.0),
        score_deck::painter::Color::rgba(0, 0, 0, 255),
        3.0,
    )];
    assert_eq!(through(&places, &fake), vec!["`acc` at y 40".to_string()]);
}

/// What a host does every frame: hand the deck its canvas size. The rule is small and was
/// in the egui host, where nothing could reach it — a size change re-fits, the same size
/// costs nothing, and a narrow window wraps rather than squeezing.
#[test]
fn the_window_tells_the_deck_its_room_and_a_change_refits() {
    let (g, r) = ready(MERGE);
    let mut d = Deck::with_run(g, &r);
    assert!(d.viewport.is_none(), "nothing has said how big the canvas is");

    assert!(d.sized("railroad", (900.0, 600.0)), "the first size is a change");
    assert_eq!(d.viewport, Some((900.0, 600.0)));
    let wide = d.layout("railroad").size();
    assert_eq!(d.view.scale, 1.0, "the page fits at 1:1: {:?}", wide);

    let held = d.view;
    assert!(!d.sized("railroad", (900.0, 600.0)), "the same size changes nothing");
    assert_eq!(d.view, held);

    assert!(d.sized("railroad", (300.0, 700.0)), "a narrower window is a change");
    let narrow = d.layout("railroad").size();
    assert!(
        narrow.0 < wide.0 && narrow.1 > wide.1,
        "narrower and taller, not squeezed: {narrow:?} vs {wide:?}"
    );
    // 0.98, not 1.0: the page is 6 units wider than the window because a token wider than
    // the window cannot be split. That is the only thing the camera has to take up.
    assert!(
        d.view.scale > 0.95,
        "near 1:1, the overflow being the unsplittable token: {}",
        d.view.scale
    );
}

/// Panning away and then asking for the whole page gets the whole page back — and that is
/// not the same thing as the window telling the deck its size, because the size did not
/// change. A layout switch is the case that needs it: the other diagram is a different
/// size, so the camera from the first one frames a page that is no longer there.
#[test]
fn fitting_the_page_is_not_the_same_as_a_resize() {
    let (g, r) = ready(MERGE);
    let mut d = Deck::with_run(g, &r);
    assert!(d.sized("railroad", (900.0, 600.0)));
    let framed = d.view;

    d.view.zoom_about(score_deck::painter::Point::new(10.0, 10.0), 0.5);
    assert_ne!(d.view, framed, "the camera moved");
    assert!(!d.sized("railroad", (900.0, 600.0)), "the size did not change");

    assert!(d.fit_page("railroad"), "asking for the page works anyway");
    assert_eq!(d.view, framed, "and it is the same frame as before");

    // Without a window there is nothing to fit into, and it says so.
    let (g, r) = ready(MERGE);
    let mut d = Deck::with_run(g, &r);
    assert!(!d.fit_page("railroad"));
}

/// A click picks what is drawn under it, and the camera decides what that is: the same
/// screen point means a different token at another scale or offset, and a click in the
/// margin is not a selection.
#[test]
fn a_click_picks_the_token_under_the_pointer() {
    let (g, r) = ready(MERGE);
    let mut d = Deck::with_run(g, &r);
    assert!(d.sized("railroad", (900.0, 600.0)));
    assert_eq!(d.selection, None, "nothing is picked before anything is clicked");

    let total = d
        .layout("railroad")
        .places()
        .iter()
        .find(|p| p.node == "total")
        .expect("the token is drawn")
        .rect
        .center();
    let on_screen = d.view.to_screen(total);
    assert!(
        d.click_at("railroad", on_screen),
        "the click landed on `total`"
    );
    assert_eq!(d.selection, Some(score_deck::deck::Selection::Node("total".into())));

    // The same click again changes nothing, and a click in the margin is not a selection.
    assert!(!d.click_at("railroad", on_screen), "already picked");
    assert!(
        !d.click_at("railroad", score_deck::painter::Point::new(2.0, 2.0)),
        "the margin picks nothing"
    );
    assert_eq!(d.selection, Some(score_deck::deck::Selection::Node("total".into())), "and keeps what was");
}
