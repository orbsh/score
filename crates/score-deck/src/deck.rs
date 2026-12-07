//! The deck's state: two cursors, one filter, and edits that go through the gate.
//!
//! Two cursors, not one focus ([ADR-0002](../../docs/adr/0002-deck-one-crate-two-hosts.md) §4):
//! the space cursor selects a node or an edge, the time cursor (the playhead) stops
//! at one entry. They are separate because "this node is selected" and "we are
//! looking at the twelfth firing" are different questions, and a single focus
//! cannot hold both.
//!
//! Edits are values: a graph is `Clone` and carries a fingerprint, so undo is
//! keeping the previous value. An edit lands without waiting for the checker: a
//! graph under construction is half-wired by definition, so refusing a step because
//! the rest is not there yet would make building impossible. What the checker says
//! is kept in `draft` — its own sentence, word for word — and the host shows it as
//! a note on the picture, not as a veto (ADR-0002 §6).

use score_core::{Graph, Methods, ops, validate::validate_with, value};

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

/// One input port, as an edge's `to` end: a node and the port on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub node: String,
    pub port: String,
}

impl Port {
    /// The label the search box shows, and the one the filter matches: `a.in`.
    pub fn label(&self) -> String {
        format!("{}.{}", self.node, self.port)
    }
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
    /// `n`: type a line for a new node.
    BeginNewNode,
    /// `e`: type the port to wire the selected node's output to.
    BeginNewEdge,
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
    /// What part of the page is on screen, and at what scale. Default 1:1 from the
    /// top-left, which is what every test and every headless host wants; a window
    /// sets it with `View::fit` when it knows how big it is.
    pub view: crate::view::View,
    /// How big the window is, when there is one. `None` (tests, SVG, a probe with no
    /// window) means the page's own size — the picture is then exactly the layout.
    pub viewport: Option<(f32, f32)>,
    /// `Some` while the search box is open; the string is what has been typed.
    pub query: Option<String>,
    /// Matches for the current query, in graph order (nodes first, then edges).
    pub hits: Vec<Selection>,
    /// Which hit `Next`/`Prev` currently light up.
    pub cursor: usize,
    /// `Some` while a node is being renamed; the string is the new name so far.
    pub rename: Option<String>,
    /// `Some` while a node is being typed: `name = op(a: 1, b: x)`.
    pub new_node: Option<String>,
    /// `Some` while an edge is being made: the node and port it starts from.
    pub new_edge: Option<(String, String)>,
    /// What has been typed to filter the ports of the edge being made.
    pub typed: String,
    /// Ports on offer for the edge being made, in the order the filter found them.
    pub ports: Vec<Port>,
    /// What the checker says about the graph as it stands; `None` means it checks.
    /// Not a refusal: the edit that made it invalid is already in (see the module
    /// doc). Cleared when an edit leaves the graph checking again.
    pub draft: Option<String>,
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
            view: crate::view::View::default(),
            viewport: None,
            query: None,
            hits: Vec::new(),
            cursor: 0,
            rename: None,
            new_node: None,
            new_edge: None,
            typed: String::new(),
            ports: Vec::new(),
            draft: None,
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
                self.extend(std::iter::once(entry));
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

    /// Firings that arrived while the log was being written: they land at the end,
    /// and the playhead follows them only if it was already watching the end. A
    /// reader who scrubbed back stays where they put it — the cursor is theirs, and
    /// a run finishing is not a reason to move it.
    ///
    /// One rule for every host that watches instead of replaying: a channel from a
    /// thread, a file re-read by a page, a socket in somebody else's window.
    pub fn extend(&mut self, entries: impl IntoIterator<Item = Entry>) -> bool {
        let watching_end = self.playhead >= self.entries.len();
        let before = self.entries.len();
        self.entries.extend(entries);
        if watching_end {
            self.playhead = self.entries.len();
        }
        self.entries.len() != before
    }

    /// The log was rewritten under the reader — a compaction kept only what a snapshot
    /// did not already say — so this is the log now. The camera, the layout and the
    /// selection stay: they are about where the reader is looking, not how long the log is.
    pub fn replaced(&mut self, entries: Vec<Entry>) -> bool {
        if entries.len() == self.entries.len() && entries == self.entries {
            return false;
        }
        self.entries = entries;
        if self.playhead > self.entries.len() {
            self.playhead = self.entries.len();
        }
        true
    }

    /// The facts every layout reads: which steps ran, which arms did not, turns.
    pub fn tracks(&self) -> crate::layout::Tracks {
        crate::layout::tracks(&self.graph, &self.entries)
    }

    /// A layout by name, built against this deck's log.
    /// Tell the deck how big the canvas is, and fit the page into it. The window is the
    /// frame: a layout that knows its room wraps instead of squeezing, and the camera has
    /// nothing to scale when the page fits.
    ///
    /// A size *change* re-fits — the zoom the reader picked was for the size that window
    /// had when they picked it. The same size costs nothing and says so, so a host can
    /// call this every frame.
    pub fn sized(&mut self, name: &str, viewport: (f32, f32)) -> bool {
        if self.viewport == Some(viewport) {
            return false;
        }
        self.viewport = Some(viewport);
        self.fit_page(name)
    }

    /// Frame the whole page in whatever room the window gave. This is what "show me all of
    /// it" means — after a search, after a pan, and after a layout change, where the new
    /// diagram is a different size and the old camera would leave half of it off screen.
    pub fn fit_page(&mut self, name: &str) -> bool {
        let Some(viewport) = self.viewport else {
            return false;
        };
        let (w, h) = self.layout(name).size();
        self.view = crate::view::View::fit(crate::painter::Rect::new(0.0, 0.0, w, h), viewport);
        true
    }

    /// A click at a screen point selects the token drawn there — the same camera the
    /// painter used, so what you click is what you see, at any scale. Returns whether
    /// the selection changed, so a host knows whether to redraw.
    pub fn click_at(&mut self, name: &str, at: crate::painter::Point) -> bool {
        let layout = self.layout(name);
        let places = layout.places();
        let Some(place) = crate::layouts::hit_in(places, self.view, at) else {
            return false;
        };
        let picked = Selection::Node(place.node.clone());
        if self.selection.as_ref() == Some(&picked) {
            return false;
        }
        self.selection = Some(picked);
        true
    }

    /// Put the camera on the nodes a search found. A filter that leaves four nodes
    /// scattered over a wide page has done half a job if you still have to hunt for
    /// them, and this is the half the camera can do: fit their box, no larger than 1:1,
    /// with a margin so they are not against the edge.
    ///
    /// Returns whether the view moved — `false` when there is no window, nothing named,
    /// or the layout does not draw those nodes.
    pub fn fit_to_nodes(&mut self, name: &str, nodes: &[String]) -> bool {
        let Some((vw, vh)) = self.viewport else {
            return false;
        };
        if nodes.is_empty() {
            return false;
        }
        let l = self.layout(name);
        let mut box_: Option<crate::painter::Rect> = None;
        for place in l.places() {
            if nodes.contains(&place.node) {
                box_ = Some(match box_ {
                    Some(b) => b.union(place.rect),
                    None => place.rect,
                });
            }
        }
        let Some(b) = box_ else {
            return false;
        };
        const AIR: f32 = 24.0;
        let padded =
            crate::painter::Rect::new(b.x - AIR, b.y - AIR, b.w + AIR * 2.0, b.h + AIR * 2.0);
        self.view = crate::view::View::fit(padded, (vw, vh));
        true
    }

    /// The same for whatever the deck is currently pointing at. Committing a search
    /// clears `hits` (the box closed), so the selection is the fallback: after a commit
    /// the two mean the same thing, and the caller does not have to know which it caught.
    pub fn fit_to_selection(&mut self, name: &str) -> bool {
        let mut nodes: Vec<String> = self
            .hits
            .iter()
            .filter_map(|h| match h {
                Selection::Node(n) => Some(n.clone()),
                _ => None,
            })
            .collect();
        if nodes.is_empty()
            && let Some(Selection::Node(n)) = &self.selection
        {
            nodes.push(n.clone());
        }
        self.fit_to_nodes(name, &nodes)
    }

    pub fn layout(&self, name: &str) -> Box<dyn crate::layouts::DeckLayout> {
        crate::layouts::build_in(name, &self.tracks(), self.viewport)
    }

    pub fn table(&self) -> Table {
        table(&self.entries)
    }

    pub fn undo(&mut self) -> bool {
        match self.history.pop() {
            Some(prev) => {
                self.graph = prev;
                self.message = None;
                self.draft = check(&mut self.graph);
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
                } else if let Some(buf) = self.new_node.as_mut() {
                    buf.push(c);
                    true
                } else if let Some(q) = self.query.as_mut() {
                    q.push(c);
                    self.refilter();
                    true
                } else if self.new_edge.is_some() {
                    // An edge's buffer is its own filter: the thing being typed is
                    // the port, not the node (ADR-0002 §5).
                    self.typed.push(c);
                    self.refilter_ports();
                    true
                } else {
                    false
                }
            }
            Command::Backspace => {
                if let Some(buf) = self.rename.as_mut() {
                    buf.pop();
                    true
                } else if let Some(buf) = self.new_node.as_mut() {
                    buf.pop();
                    true
                } else if let Some(q) = self.query.as_mut() {
                    q.pop();
                    self.refilter();
                    true
                } else if self.new_edge.is_some() {
                    self.typed.pop();
                    self.refilter_ports();
                    true
                } else {
                    false
                }
            }
            Command::Next => {
                let n = if self.new_edge.is_some() {
                    self.ports.len()
                } else {
                    self.hits.len()
                };
                if n > 0 {
                    self.cursor = (self.cursor + 1) % n;
                    true
                } else {
                    false
                }
            }
            Command::Prev => {
                let n = if self.new_edge.is_some() {
                    self.ports.len()
                } else {
                    self.hits.len()
                };
                if n > 0 {
                    self.cursor = (self.cursor + n - 1) % n;
                    true
                } else {
                    false
                }
            }
            Command::Commit => self.commit(),
            Command::Cancel => {
                let was = self.typing() || !self.ports.is_empty();
                self.query = None;
                self.rename = None;
                self.new_node = None;
                self.new_edge = None;
                self.typed.clear();
                self.ports.clear();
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
            Command::BeginNewNode => {
                self.query = None;
                self.rename = None;
                self.new_edge = None;
                self.typed.clear();
                self.ports.clear();
                self.cursor = 0;
                self.new_node = Some(String::new());
                self.message = None;
                true
            }
            // An edge starts at a node's exit and ends at somebody's input, and
            // what the filter offers is the second half — the ports, not the nodes
            // that own them (ADR-0002 §5).
            Command::BeginNewEdge => {
                let Some(Selection::Node(n)) = self.selection.clone() else {
                    self.message = Some("select a node to start an edge".to_string());
                    return true;
                };
                let port = self.out_port_of(&n);
                self.query = None;
                self.rename = None;
                self.new_node = None;
                self.typed.clear();
                self.cursor = 0;
                self.new_edge = Some((n, port));
                self.refilter_ports();
                self.message = None;
                true
            }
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
        if let Some(line) = self.new_node.clone() {
            self.new_node = None;
            self.add_node(&line);
            return true;
        }
        if let Some((node, port)) = self.new_edge.clone() {
            self.new_edge = None;
            self.typed.clear();
            let picked = self.ports.get(self.cursor).cloned();
            self.ports.clear();
            self.cursor = 0;
            if let Some(p) = picked {
                let (to_node, to_port) = (p.node, p.port);
                self.connect((&node, &port), (&to_node, &to_port));
            }
            return true;
        }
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
        self.land(g, Some(Selection::Node(new.to_string())))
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
        self.land(g, Some(Selection::Edge(edge)))
    }

    /// The exit port a node writes on: its own if the parser said so, else the
    /// method's default, else `out`.
    fn out_port_of(&self, name: &str) -> String {
        self.graph
            .nodes
            .iter()
            .find(|n| n.name == name)
            .map(|n| n.out_port.clone())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "out".to_string())
    }

    /// A node from a line: `t = add(b: 3)` or `t = add`. Literals are read by the
    /// same reader the CLI's `--in` uses; anything else is a reference to another
    /// node, and whether that node exists is the checker's sentence, not ours.
    pub fn add_node(&mut self, line: &str) -> bool {
        let Some((name, rest)) = line.split_once('=') else {
            self.message = Some(format!("write it as `name = op(a: 1)`, not `{line}`"));
            return false;
        };
        let (name, rest) = (name.trim(), rest.trim());
        if name.is_empty() || rest.is_empty() {
            self.message = Some(format!("write it as `name = op(a: 1)`, not `{line}`"));
            return false;
        }
        if self.graph.nodes.iter().any(|n| n.name == name) {
            self.message = Some(format!("there is already a node named `{name}`"));
            return false;
        }
        let (op, args_text) = match rest.split_once('(') {
            Some((op, tail)) => (op.trim(), Some(tail.trim_end_matches(')'))),
            None => (rest, None),
        };
        let mut args = std::collections::BTreeMap::new();
        if let Some(text) = args_text {
            for pair in text.split(',') {
                let pair = pair.trim();
                if pair.is_empty() {
                    continue;
                }
                let Some((k, v)) = pair.split_once(':') else {
                    self.message = Some(format!("`{pair}` is not `name: value`"));
                    return false;
                };
                let v = v.trim();
                let arg = match value::from_json(v) {
                    Ok(lit) => score_core::Arg::Lit(lit),
                    Err(_) => score_core::Arg::Ref(v.to_string()),
                };
                args.insert(k.trim().to_string(), arg);
            }
        }
        let line = self.graph.nodes.iter().map(|n| n.line).max().unwrap_or(0) + 1;
        let node = score_core::Node {
            name: name.to_string(),
            op: op.to_string(),
            args,
            out_port: out_port_for(op),
            line,
        };
        let mut g = self.graph.clone();
        g.nodes.push(node);
        self.land(g, Some(Selection::Node(name.to_string())))
    }

    /// The ports an edge may land on: every input of every other node. Ordered by
    /// the graph, then by the port's place in the signature — the same order twice.
    fn refilter_ports(&mut self) {
        let q = self.typed.to_lowercase();
        self.ports.clear();
        let Some((from, _)) = self.new_edge.clone() else {
            return;
        };
        for n in &self.graph.nodes {
            if n.name == from {
                continue;
            }
            for port in inputs_of(&n.op) {
                let p = Port {
                    node: n.name.clone(),
                    port,
                };
                if p.label().to_lowercase().contains(&q) {
                    self.ports.push(p);
                }
            }
        }
        if self.cursor >= self.ports.len() {
            self.cursor = 0;
        }
    }

    /// What the one box shows while it is open: the line typed so far, and the
    /// thing `Tab` would commit. One rule, so the window and the canvas agree.
    pub fn box_line(&self) -> Option<(String, String)> {
        if self.query.is_some() {
            return Some((
                self.query.clone().unwrap_or_default(),
                self.highlighted().unwrap_or_default(),
            ));
        }
        if let Some(buf) = &self.new_node {
            return Some((buf.clone(), "name = op(a: 1)".to_string()));
        }
        if let Some((_, port)) = &self.new_edge {
            return Some((
                format!("{port} -> {}", self.typed),
                self.highlighted_port().unwrap_or_default(),
            ));
        }
        self.rename.clone().map(|buf| (buf, String::new()))
    }

    /// The port the edge being made would land on, as the host shows it.
    pub fn highlighted_port(&self) -> Option<String> {
        self.ports.get(self.cursor).map(Port::label)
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
        self.land(g, Some(Selection::Edge(last)))
    }

    /// Keep a candidate graph and say what the checker thinks of it. Every edit
    /// lands, because a graph being built passes through states that do not check
    /// (a node with nothing wired to it); the sentence is a note the host shows,
    /// not a veto (ADR-0002 §6).
    fn land(&mut self, mut candidate: Graph, selection: Option<Selection>) -> bool {
        let note = check(&mut candidate);
        self.history
            .push(std::mem::replace(&mut self.graph, candidate));
        self.selection = selection;
        self.draft = note;
        self.message = None;
        true
    }

    /// Whether a buffer is open: the host types into the deck, not into whatever
    /// it likes.
    pub fn typing(&self) -> bool {
        self.query.is_some()
            || self.rename.is_some()
            || self.new_node.is_some()
            || self.new_edge.is_some()
    }
}

/// What the checker says, in its own words; `None` means the graph checks.
fn check(g: &mut Graph) -> Option<String> {
    validate_with(g, &Methods::std()).err()
}

/// The input ports of a method: an operator's signature, or a host method's
/// parameters. A name nobody described has no ports to offer.
fn inputs_of(op: &str) -> Vec<String> {
    if let Some(sig) = ops::signature(op) {
        return sig.ins.iter().map(|(n, _)| (*n).to_string()).collect();
    }
    match Methods::std().interface(op) {
        Some(i) => i.params.into_iter().map(|p| p.name).collect(),
        None => Vec::new(),
    }
}

/// The exit port a new node writes on, before any use site has said otherwise.
fn out_port_for(op: &str) -> String {
    ops::signature(op)
        .and_then(ops::default_out)
        .map(str::to_string)
        .or_else(|| Methods::std().interface(op).and_then(|i| i.out_port))
        .unwrap_or_else(|| "out".to_string())
}
