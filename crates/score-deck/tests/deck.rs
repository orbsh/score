// Everything the deck decides is decided here: layers, columns, what a key does,
// what the checker refused. No window, no DOM, no pixels — the hosts only draw and
// translate keys (ADR-0002 §验收).

use score_core::{Methods, exec, validate::validate_with};
use score_deck::{Command, Deck, End, Record, layout, table};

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
fn layers_are_who_feeds_whom_and_columns_are_the_log() {
    let (g, r) = ready(FORK);
    let l = layout(&g, &r.entries);

    let lane = |n: &str| l.blocks[n].lane;
    assert_eq!(lane("v"), 0);
    assert_eq!(lane("enrich"), 1);
    assert_eq!(lane("aa"), 1);
    assert_eq!(lane("p"), 2);
    assert_eq!(lane("q"), 2);
    assert_eq!(l.lanes, 3);

    // The horizontal axis is firing order: every block sits on the column of its
    // first firing, and the columns ascend with the log.
    let mut columns: Vec<usize> = l.blocks.values().map(|b| b.column).collect();
    columns.sort_unstable();
    assert_eq!(columns, vec![0, 1, 2, 3, 4]);

    assert_eq!(l.wires.len(), 4);
    assert_eq!(l.back_edges().count(), 0, "a fork has no ring in it");
    assert_eq!(l.columns, r.entries.len() + 1);
}

#[test]
fn a_ring_is_one_arc_and_does_not_take_part_in_layering() {
    let (g, r) = ready(RING);
    let l = layout(&g, &r.entries);

    let backs: Vec<&score_deck::Wire> = l.back_edges().collect();
    assert_eq!(backs.len(), 1, "{:?}", l.wires);
    assert_eq!(backs[0].from.0, "acc");
    assert_eq!(backs[0].to.0, "acc");

    // The back edge does not push `acc` down a lane; it is the same lane it would
    // have without the loop.
    let print = named(&g, "print");
    assert_eq!(l.blocks["zero"].lane, 0);
    assert_eq!(l.blocks["one"].lane, 0);
    assert_eq!(l.blocks["acc"].lane, 1);
    assert_eq!(l.blocks[&print].lane, 2);

    // Five firings of one block, then the exit.
    assert_eq!(l.blocks["acc"].fires.len(), 5);
    assert_eq!(l.blocks["acc"].column, l.blocks["acc"].fires[0]);
    assert!(l.blocks[&print].column > l.blocks["acc"].column);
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
fn drawing_has_one_shape_per_thing_it_says_it_draws() {
    let (g, r) = ready(RING);
    let print = named(&g, "print");
    let d = Deck::with_run(g, &r);
    let l = d.layout();
    let mut rec = Record::new();
    score_deck::draw::draw(&mut rec, &d, &l);

    // One rect for the background and one per lane, plus one per block.
    assert!(rec.rects().count() >= l.lanes + l.blocks.len());
    // Every node's name is on screen.
    for name in ["zero", "one", "acc", print.as_str()] {
        assert!(rec.texts().any(|t| t == name), "`{name}` is drawn");
    }
    // The ring is an arc, and nothing else is.
    assert_eq!(rec.arcs(), 1);

    let mut t = Record::new();
    score_deck::draw::draw_table(&mut t, &d.table());
    assert!(t.texts().any(|s| s == "acc"));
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

/// A segment of the routing, against a rectangle. Both are axis-aligned, so an
/// overlap test is enough.
fn crosses(a: score_deck::Point, b: score_deck::Point, r: score_deck::Rect) -> bool {
    let x0 = a.x.min(b.x);
    let x1 = a.x.max(b.x);
    let y0 = a.y.min(b.y);
    let y1 = a.y.max(b.y);
    x0 < r.x + r.w && x1 > r.x && y0 < r.y + r.h && y1 > r.y
}

#[test]
fn no_wire_crosses_a_block() {
    for src in [FORK, RING, MERGE] {
        let (g, r) = ready(src);
        let l = layout(&g, &r.entries);
        for w in &l.wires {
            // A self-loop is an arc on its own block, drawn by the painter.
            if w.from.0 == w.to.0 {
                continue;
            }
            let from = l.blocks[&w.from.0].rect();
            let to = l.blocks[&w.to.0].rect();
            let (segs, _) = score_deck::draw::wire_path(from, to);
            for (a, b) in segs {
                for (name, block) in &l.blocks {
                    if *name == w.from.0 || *name == w.to.0 {
                        continue;
                    }
                    assert!(
                        !crosses(a, b, block.rect().inset(1.0)),
                        "`{}` -> `{}` runs through `{name}`",
                        w.from.0,
                        w.to.0
                    );
                }
            }
        }
    }
}
