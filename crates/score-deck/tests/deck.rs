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
fn an_edit_the_checker_refuses_leaves_the_graph_alone() {
    let (g, r) = ready(FORK);
    let mut d = Deck::with_run(g, &r);
    let before = d.graph.clone();

    // Two steps of the same graph cannot share a name: the checker says so, and
    // its sentence is the message the host shows.
    assert!(!d.rename_node("enrich", "v"));
    assert!(d.message.is_some(), "the refusal is kept, not swallowed");
    assert_eq!(d.graph, before, "a refused edit does not land");
    assert!(!d.can_undo(), "nothing was pushed onto the history");

    // Wiring is checked too, and the sentence names the reason: `aa.out` already
    // feeds `q` through a `[*]` arm, and a port takes one of them.
    let into_p = d
        .graph
        .edges
        .iter()
        .position(|e| e.to.0 == "p")
        .expect("the fork feeds p");
    assert!(!d.retarget(into_p, End::From, "aa"));
    let why = d.message.clone().unwrap_or_default();
    assert!(why.contains("2 `[*]` arms"), "{why}");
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
