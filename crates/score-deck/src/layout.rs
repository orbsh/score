//! The facts any layout needs, and nothing about where anything goes.
//!
//! A log says which steps ran, in what order, which arms of a choice did not run,
//! and how many turns a step took. Those facts are the same whether the picture is a
//! railroad diagram, a force-directed field, or something not invented yet — so they
//! live here, and the geometry lives behind [`crate::layouts::DeckLayout`].

use std::collections::{BTreeMap, BTreeSet};

use score_core::{Entry, Graph};

/// A road a step did not take.
#[derive(Clone, Debug, PartialEq)]
pub struct Arm {
    pub node: String,
}

/// One step: a node and the firings it made before the next step started.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The log position of the first firing.
    pub seq: usize,
    pub node: String,
    pub op: String,
    /// The value the last firing produced, shortened for a label.
    pub value: String,
    /// How many times this step ran before the next one started; a ring is one step
    /// with `turns` above one.
    pub turns: usize,
    /// The arms that did not run. The one that did is the next step.
    pub arms: Vec<Arm>,
    /// A literal: a layout may draw it as a circle rather than a pill.
    pub constant: bool,
}

/// Everything a layout is given.
#[derive(Clone, Debug, PartialEq)]
pub struct Tracks {
    pub steps: Vec<Step>,
    /// Nodes that never ran and are nobody's arm.
    pub unused: Vec<String>,
}

impl Tracks {
    /// How many steps the playhead has reached, at a given log position.
    pub fn reached(&self, seq: usize) -> usize {
        self.steps
            .iter()
            .rposition(|s| s.seq <= seq)
            .map(|i| i + 1)
            .unwrap_or(0)
    }

    pub fn step(&self, node: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.node == node)
    }

    /// The nodes that did not run, as a set a painter can ask about.
    pub fn skipped(&self) -> BTreeSet<&str> {
        self.steps
            .iter()
            .flat_map(|s| s.arms.iter().map(|a| a.node.as_str()))
            .collect()
    }
}

fn short(value: &str) -> String {
    let one: String = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 22 {
        let head: String = one.chars().take(21).collect();
        format!("{head}…")
    } else {
        one
    }
}

/// Read the log against the graph.
pub fn tracks(g: &Graph, entries: &[Entry]) -> Tracks {
    // Consecutive firings of one node are one step: that is what a ring looks like in
    // a log, and drawing it as five would say five.
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        match groups.last_mut() {
            Some((node, at)) if *node == e.node => at.push(i),
            _ => groups.push((e.node.clone(), vec![i])),
        }
    }

    let mut out: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in &g.edges {
        let targets = out.entry(e.from.0.as_str()).or_default();
        if !targets.contains(&e.to.0.as_str()) {
            targets.push(e.to.0.as_str());
        }
    }
    let ran: BTreeSet<&str> = entries.iter().map(|e| e.node.as_str()).collect();

    let mut steps = Vec::new();
    for (node, at) in &groups {
        let op = g.node(node).map(|n| n.op.clone()).unwrap_or_default();
        let targets = out.get(node.as_str()).cloned().unwrap_or_default();

        // Only the roads that did not run: the one that did is the next step, and
        // listing it twice would say the program went both ways.
        let mut arms = Vec::new();
        if targets.iter().any(|t| !ran.contains(t)) {
            for t in targets
                .iter()
                .filter(|t| **t != node.as_str() && !ran.contains(**t))
            {
                arms.push(Arm {
                    node: t.to_string(),
                });
            }
        }

        steps.push(Step {
            constant: op == "lit" || op == "value" || op == "const",
            seq: at[0],
            node: node.clone(),
            value: short(&format!("{}", entries[at[at.len() - 1]].value)),
            turns: at.len(),
            arms,
            op,
        });
    }

    let mut shown: BTreeSet<&str> = ran.clone();
    for s in &steps {
        for a in &s.arms {
            shown.insert(a.node.as_str());
        }
    }
    let unused: Vec<String> = g
        .nodes
        .iter()
        .map(|n| n.name.as_str())
        .filter(|n| !shown.contains(n))
        .map(str::to_string)
        .collect();

    Tracks { steps, unused }
}
