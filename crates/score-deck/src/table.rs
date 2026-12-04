//! The table view: the same log as a grid.
//!
//! The track view shows shape — who fired when, which value crossed which lane —
//! and cannot show a value. This view answers "at `seq` 12, what was in that list",
//! with rows as nodes and columns as firings ([ADR-0002](../../docs/adr/0002-deck-one-crate-two-hosts.md) §8).
//!
//! No new data: `Entry { seq, node, port, value }` is enough for both views, which
//! is the point — a container's body does not appear here as rows, and that absence
//! is the boundary made visible rather than hidden.

use std::collections::BTreeMap;

use score_core::Entry;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub node: String,
    /// One cell per firing of this node, keyed by entry index.
    pub cells: BTreeMap<usize, Cell>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub seq: usize,
    pub port: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// Column headings: the `seq` of each firing, in log order.
    pub columns: Vec<usize>,
    /// Rows in the order the nodes first fired; a node that never fired is absent,
    /// because this view is of the log and not of the graph.
    pub rows: Vec<Row>,
}

/// Rows by first firing, columns by `seq`. A node that fires many times gets many
/// cells on one row — that is what makes a ring's progress readable at a glance.
pub fn table(entries: &[Entry]) -> Table {
    let columns: Vec<usize> = entries.iter().map(|e| e.seq).collect();

    let mut order: Vec<String> = Vec::new();
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        if !rows.contains_key(&e.node) {
            order.push(e.node.clone());
            rows.insert(
                e.node.clone(),
                Row {
                    node: e.node.clone(),
                    cells: BTreeMap::new(),
                },
            );
        }
        if let Some(row) = rows.get_mut(&e.node) {
            row.cells.insert(
                i,
                Cell {
                    seq: e.seq,
                    port: e.port.clone(),
                    value: e.value.to_string(),
                },
            );
        }
    }

    Table {
        columns,
        rows: order.into_iter().filter_map(|n| rows.remove(&n)).collect(),
    }
}
