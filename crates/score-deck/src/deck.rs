//! The deck's state: two cursors, one filter, and edits that go through the gate.
//!
//! Two cursors, not one focus ([ADR-0002](../../docs/adr/0002-deck-one-crate-two-hosts.md) §4):
//! the space cursor selects a node or an edge, the time cursor (the playhead) stops
//! at one entry. They are separate because "this node is selected" and "we are
//! looking at the twelfth firing" are different questions, and a single focus
//! cannot hold both.
//!
//! Edits are values: a graph is `Clone` and carries a fingerprint, so undo is
//! keeping the previous value, and every edit is checked by `validate` before it is
//! kept — the refusal is the CLI's, word for word (§6).

use score_core::{Graph, Methods, validate::validate_with};

use crate::table::{Table, table};
use score_core::Entry;

/// What the space cursor points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    Node(String),
    Edge(usize),
}

/// One end of an edge, for a retarget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    From,
    To,
}

/// A key, already translated by the host. The host's job ends here: it does not
/// know what `/` or `Tab` mean, only that a key was pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `/`
    OpenSearch,
    /// A character, into the search box or into a rename buffer.
    Char(char),
    Backspace,
    /// `Tab` / `Alt+j`
    Next,
    /// `Alt+k` / `Shift+Tab`
    Prev,
    /// `Enter`
    Commit,
    /// `Esc`
    Cancel,
    /// `r`: rename the selected node.
    BeginRename,
    Undo,
    /// Move the time cursor to an entry index.
    Playhead(usize),
    PlayheadNext,
    PlayheadPrev,
}

#[derive(Debug)]
pub struct Deck {
    pub graph: Graph,
    pub entries: Vec<Entry>,
    pub selection: Option<Selection>,
    /// Index of the entry the time cursor stops at; `entries.len()` is "past the end".
    pub playhead: usize,
    /// `Some` while the search box is open; the string is what has been typed.
    pub query: Option<String>,
    /// Matches for the current query, in graph order (nodes first, then edges).
    pub hits: Vec<Selection>,
    /// Which hit `Next`/`Prev` currently light up.
    pub cursor: usize,
    /// `Some` while a node is being renamed; the string is the new name so far.
    pub rename: Option<String>,
    /// The last refusal, shown as-is. `None` means the last edit was accepted.
    pub message: Option<String>,
    history: Vec<Graph>,
}

impl Deck {
    pub fn new(graph: Graph, entries: Vec<Entry>) -> Self {
        Self {
            graph,
            entries,
            selection: None,
            playhead: 0,
            query: None,
            hits: Vec::new(),
            cursor: 0,
            rename: None,
            message: None,
            history: Vec::new(),
        }
    }

    /// From a finished run: the log is the run's entries.
    pub fn with_run(graph: Graph, run: &score_core::Run) -> Self {
        Self::new(graph, run.entries.clone())
    }

    /// One thing a run being followed handed over. `true` means the run is over
    /// and there is nothing left to wait for.
    ///
    /// A firing lands at the end of the log. The playhead follows it only if it
    /// was already watching the end — a reader who scrubbed back stays where they
    /// put it, because the cursor is theirs and a run finishing is not a reason to
    /// move it. A run that ends badly leaves its refusal in `message`, as the
    /// engine worded it.
    pub fn watch(&mut self, event: crate::follow::Event) -> bool {
        match event {
            crate::follow::Event::Fired(entry) => {
                let watching_end = self.playhead >= self.entries.len();
                self.entries.push(entry);
                if watching_end {
                    self.playhead = self.entries.len();
                }
                false
            }
            crate::follow::Event::Done(end) => {
                if let Err(why) = end {
                    self.message = Some(why);
                }
                true
            }
        }
    }

    /// The facts every layout reads: which steps ran, which arms did not, turns.
    pub fn tracks(&self) -> crate::layout::Tracks {
        crate::layout::tracks(&self.graph, &self.entries)
    }

    /// A layout by name, built against this deck's log.
    pub fn layout(&self, name: &str) -> Box<dyn crate::layouts::DeckLayout> {
        crate::layouts::build(name, &self.tracks())
    }

    pub fn table(&self) -> Table {
        table(&self.entries)
    }

    pub fn undo(&mut self) -> bool {
        match self.history.pop() {
            Some(prev) => {
                self.graph = prev;
                self.message = None;
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Apply a command. Returns whether the host should redraw.
    pub fn handle(&mut self, cmd: Command) -> bool {
        match cmd {
            Command::OpenSearch => {
                self.query = Some(String::new());
                self.refilter();
                true
            }
            Command::Char(c) => {
                if let Some(buf) = self.rename.as_mut() {
                    buf.push(c);
                    true
                } else if let Some(q) = self.query.as_mut() {
                    q.push(c);
                    self.refilter();
                    true
                } else {
                    false
                }
            }
            Command::Backspace => {
                if let Some(buf) = self.rename.as_mut() {
                    buf.pop();
                    true
                } else if let Some(q) = self.query.as_mut() {
                    q.pop();
                    self.refilter();
                    true
                } else {
                    false
                }
            }
            Command::Next => {
                if !self.hits.is_empty() {
                    self.cursor = (self.cursor + 1) % self.hits.len();
                    true
                } else {
                    false
                }
            }
            Command::Prev => {
                if !self.hits.is_empty() {
                    self.cursor = (self.cursor + self.hits.len() - 1) % self.hits.len();
                    true
                } else {
                    false
                }
            }
            Command::Commit => self.commit(),
            Command::Cancel => {
                let was = self.query.is_some() || self.rename.is_some();
                self.query = None;
                self.rename = None;
                self.hits.clear();
                self.cursor = 0;
                was
            }
            Command::BeginRename => match &self.selection {
                Some(Selection::Node(n)) => {
                    self.rename = Some(n.clone());
                    true
                }
                _ => {
                    self.message = Some("select a node to rename".to_string());
                    true
                }
            },
            Command::Undo => self.undo(),
            Command::Playhead(i) => {
                let i = i.min(self.entries.len());
                if i == self.playhead {
                    false
                } else {
                    self.playhead = i;
                    true
                }
            }
            Command::PlayheadNext => {
                if self.playhead < self.entries.len() {
                    self.playhead += 1;
                    true
                } else {
                    false
                }
            }
            Command::PlayheadPrev => {
                if self.playhead > 0 {
                    self.playhead -= 1;
                    true
                } else {
                    false
                }
            }
        }
    }

    fn commit(&mut self) -> bool {
        if self.rename.is_some() {
            let new = self.rename.clone().unwrap_or_default();
            match &self.selection {
                Some(Selection::Node(old)) => {
                    let old = old.clone();
                    self.rename = None;
                    return self.rename_node(&old, &new);
                }
                _ => {
                    self.rename = None;
                    return false;
                }
            }
        }
        if self.query.is_some() {
            self.query = None;
            if let Some(hit) = self.hits.get(self.cursor).cloned() {
                self.selection = Some(hit);
            }
            self.hits.clear();
            self.cursor = 0;
            return true;
        }
        false
    }

    fn refilter(&mut self) {
        let q = self.query.clone().unwrap_or_default().to_lowercase();
        self.hits.clear();
        self.cursor = 0;
        if q.is_empty() {
            // Everything matches an empty query: the cursor starts at the first node.
            self.hits.extend(
                self.graph
                    .nodes
                    .iter()
                    .map(|n| Selection::Node(n.name.clone())),
            );
            return;
        }
        for n in &self.graph.nodes {
            if n.name.to_lowercase().contains(&q) {
                self.hits.push(Selection::Node(n.name.clone()));
            }
        }
        for (i, e) in self.graph.edges.iter().enumerate() {
            let label = format!("{}.{}->{}.{}", e.from.0, e.from.1, e.to.0, e.to.1);
            if label.to_lowercase().contains(&q) {
                self.hits.push(Selection::Edge(i));
            }
        }
    }

    /// The hit the cursor is on, as a label the host shows in the search box.
    pub fn highlighted(&self) -> Option<String> {
        self.hits.get(self.cursor).map(|s| match s {
            Selection::Node(n) => n.clone(),
            Selection::Edge(i) => self.graph.edges.get(*i).map_or_else(
                || "?".to_string(),
                |e| format!("{}.{} -> {}.{}", e.from.0, e.from.1, e.to.0, e.to.1),
            ),
        })
    }

    /// Rename a node and everything that names it: edges, attributes, worked-out
    /// types. Checked like any other edit; a refusal leaves the graph untouched.
    pub fn rename_node(&mut self, old: &str, new: &str) -> bool {
        if old == new || new.is_empty() {
            return false;
        }
        let mut g = self.graph.clone();
        let Some(node) = g.nodes.iter_mut().find(|n| n.name == old) else {
            self.message = Some(format!("no node named `{old}`"));
            return false;
        };
        node.name = new.to_string();
        for e in &mut g.edges {
            if e.from.0 == old {
                e.from.0 = new.to_string();
            }
            if e.to.0 == old {
                e.to.0 = new.to_string();
            }
        }
        if let Some(attrs) = g.node_attrs.remove(old) {
            g.node_attrs.insert(new.to_string(), attrs);
        }
        if let Some(ty) = g.node_tys.remove(old) {
            g.node_tys.insert(new.to_string(), ty);
        }
        self.accept(g, Some(Selection::Node(new.to_string())))
    }

    /// Move one end of an edge to another node. The port is kept: a retarget is
    /// about wiring, not about ports (ADR-0002 §5 keeps port choice for new edges).
    pub fn retarget(&mut self, edge: usize, end: End, node: &str) -> bool {
        let mut g = self.graph.clone();
        let Some(e) = g.edges.get_mut(edge) else {
            self.message = Some(format!("no edge at {edge}"));
            return false;
        };
        match end {
            End::From => e.from.0 = node.to_string(),
            End::To => e.to.0 = node.to_string(),
        }
        self.accept(g, Some(Selection::Edge(edge)))
    }

    /// A new edge, from one port to another.
    pub fn connect(&mut self, from: (&str, &str), to: (&str, &str)) -> bool {
        let mut g = self.graph.clone();
        let line = g.edges.last().map_or(1, |e| e.line);
        let last = g.edges.len();
        g.edges.push(score_core::Edge {
            from: (from.0.to_string(), from.1.to_string()),
            to: (to.0.to_string(), to.1.to_string()),
            guard: score_core::Guard::Always,
            line,
        });
        self.accept(g, Some(Selection::Edge(last)))
    }

    /// Keep a candidate graph only if the checker agrees. The refusal sentence is
    /// the checker's own, so the host prints it unchanged.
    fn accept(&mut self, mut candidate: Graph, selection: Option<Selection>) -> bool {
        match validate_with(&mut candidate, &Methods::std()) {
            Ok(()) => {
                self.history
                    .push(std::mem::replace(&mut self.graph, candidate));
                self.selection = selection;
                self.message = None;
                true
            }
            Err(why) => {
                self.message = Some(why);
                false
            }
        }
    }
}
