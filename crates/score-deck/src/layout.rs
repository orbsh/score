//! Layout: `(Graph, &[Entry]) -> rectangles`. A pure function, no I/O, no clock.
//!
//! Vertical is layering (who feeds whom), horizontal is firing order (the log),
//! and an edge that closes a ring does not take part in the layering — it is drawn
//! as an arc around the outside. That split is what makes a ring readable: the
//! loop is visible as a loop, not as a long horizontal sprawl.

use std::collections::{BTreeMap, BTreeSet};

use score_core::{Entry, Graph};

use crate::painter::{Point, Rect};

pub const MARGIN: f32 = 24.0;
pub const BLOCK_W: f32 = 132.0;
pub const BLOCK_H: f32 = 40.0;
pub const LANE_H: f32 = 58.0;
pub const COL_GAP: f32 = 26.0;
/// The gap between two columns of blocks: a firing lands on a column, so the
/// horizontal axis is the log's `seq`, one column apart.
pub const COL_W: f32 = BLOCK_W + COL_GAP;

/// Where one node sits. `column` is the entry index of its first firing; a node
/// that never fired sits one column past the end, which is where "it never ran"
/// belongs on a time axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub node: String,
    /// The operator behind the name: two nodes can share an op (`print_1`,
    /// `print_2`), and the picture should say what they do, not just what they are
    /// called.
    pub op: String,
    pub lane: usize,
    pub column: usize,
    /// Every entry index this node produced, in order. A ring fires the same block
    /// many times; the host draws the repeats as ticks.
    pub fires: Vec<usize>,
}

impl Block {
    pub fn rect(&self) -> Rect {
        Rect::new(column_x(self.column), lane_y(self.lane), BLOCK_W, BLOCK_H)
    }

    pub fn fired(&self) -> bool {
        !self.fires.is_empty()
    }
}

/// One edge. `back` is the same fact the ring's guard uses: this edge closes a cycle.
#[derive(Clone, Debug, PartialEq)]
pub struct Wire {
    pub from: (String, String),
    pub to: (String, String),
    pub back: bool,
}

/// The whole picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub lanes: usize,
    pub blocks: BTreeMap<String, Block>,
    pub wires: Vec<Wire>,
    /// One column per entry, plus one for nodes that never fired.
    pub columns: usize,
    pub width: f32,
    pub height: f32,
}

impl Layout {
    pub fn x_at(&self, column: usize) -> f32 {
        column_x(column)
    }

    pub fn y_at(&self, lane: usize) -> f32 {
        lane_y(lane)
    }

    /// The node under a point, if any: the host needs this for a click, and a test
    /// needs it to say "this rectangle is that node".
    pub fn hit(&self, p: Point) -> Option<&Block> {
        self.blocks.values().find(|b| b.rect().contains(p))
    }

    pub fn back_edges(&self) -> impl Iterator<Item = &Wire> {
        self.wires.iter().filter(|w| w.back)
    }
}

pub const fn column_x(column: usize) -> f32 {
    MARGIN + column as f32 * COL_W
}

pub const fn lane_y(lane: usize) -> f32 {
    MARGIN + lane as f32 * LANE_H
}

/// Lay a graph out against a log.
///
/// `entries` is the whole log; only the node names and their order are used here —
/// values are the table view's business ([crate::table]).
pub fn layout(g: &Graph, entries: &[Entry]) -> Layout {
    let names: Vec<&str> = g.nodes.iter().map(|n| n.name.as_str()).collect();

    // Reachability is what tells a back edge from a forward one: an edge u -> v
    // closes a cycle exactly when v can already reach u.
    let mut out: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in &g.edges {
        out.entry(e.from.0.as_str())
            .or_default()
            .push(e.to.0.as_str());
    }
    let mut reaches: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for &start in &names {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(n) = stack.pop() {
            for &next in out.get(n).map(Vec::as_slice).unwrap_or_default() {
                if seen.insert(next) {
                    stack.push(next);
                }
            }
        }
        reaches.insert(start, seen);
    }

    let wires: Vec<Wire> = g
        .edges
        .iter()
        .map(|e| Wire {
            from: e.from.clone(),
            to: e.to.clone(),
            back: reaches
                .get(e.to.0.as_str())
                .is_some_and(|s| s.contains(e.from.0.as_str())),
        })
        .collect();

    // Layering: longest path over the forward edges. The edge set without back
    // edges is a DAG (every cycle has at least one such edge, and all of them are
    // removed), so this converges; the cap is a guard, not a bound that is reached.
    let mut lane: BTreeMap<&str, usize> = names.iter().map(|&n| (n, 0)).collect();
    for _ in 0..names.len().max(1) {
        let mut changed = false;
        for w in wires.iter().filter(|w| !w.back) {
            let want = lane.get(w.from.0.as_str()).copied().unwrap_or(0) + 1;
            let slot = lane.entry(w.to.0.as_str()).or_insert(0);
            if want > *slot {
                *slot = want;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // Columns: the entry index of the first firing, one past the end for a node
    // that never fired.
    let mut first: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        first.entry(e.node.as_str()).or_insert(i);
    }

    let columns = entries.len() + 1;
    let mut blocks = BTreeMap::new();
    for &n in &names {
        let column = first.get(n).copied().unwrap_or(entries.len());
        let fires = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.node == n)
            .map(|(i, _)| i)
            .collect();
        let op = g.node(n).map(|node| node.op.clone()).unwrap_or_default();
        blocks.insert(
            n.to_string(),
            Block {
                node: n.to_string(),
                op,
                lane: lane.get(n).copied().unwrap_or(0),
                column,
                fires,
            },
        );
    }

    let lanes = blocks.values().map(|b| b.lane + 1).max().unwrap_or(0);
    let width = column_x(columns.max(1)) + MARGIN;
    let height = lane_y(lanes) + MARGIN;

    Layout {
        lanes,
        blocks,
        wires,
        columns,
        width,
        height,
    }
}
