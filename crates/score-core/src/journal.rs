//! The run journal: a binary record of one firing per entry, the reader that
//! turns it back into a seed for a resumed run, and the same thing as JSON
//! Lines for reading by eye or by `jq`.

use std::collections::BTreeMap;

use crate::exec::Entry;
use crate::value::{Value, json_string};

pub const MAGIC: &[u8; 4] = b"SCRJ";
pub const VERSION: u8 = 5;

/// Magic, version, fingerprint, and one varint for "no inputs": the fewest bytes a
/// header can be. Anything shorter is a file that is still being written.
const MIN_HEADER: usize = 4 + 1 + 8 + 1;

/// One thing a run leaves behind (ADR-0016). `Fired` is the ordinary case; the
/// other three are why the item is not just an entry: a step can wait for an
/// answer, and a value can leave the run without being delivered to a port.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Fired(Entry),
    Park(Park),
    Answer(Answer),
    Yield(Yield),
    /// A state to start from: a segment's first record (ADR-0012 §5).
    From(Snapshot),
}

impl Record {
    /// The order it was written in. All four kinds share one count, so a journal
    /// can be read as one stream even though each kind is looked at on its own.
    pub fn seq(&self) -> usize {
        match self {
            Record::Fired(e) => e.seq,
            Record::Park(p) => p.seq,
            Record::Answer(a) => a.seq,
            Record::Yield(y) => y.seq,
            Record::From(s) => s.seq,
        }
    }
}

/// A step that fired and is waiting for its answer: no value, no port. The token
/// is this record's own `seq` — unique, monotone, and recomputable from the file
/// — while `key` is whatever the host wants to call the wait. The engine never
/// reads the key.
#[derive(Debug, Clone, PartialEq)]
pub struct Park {
    pub seq: usize,
    pub frame: usize,
    pub node: String,
    pub token: u64,
    pub key: String,
    /// The stamps the firing read, frozen here. The answer arrives after other
    /// firings have moved them; recomputing then would record the wrong turn.
    pub marks: Vec<u64>,
}

/// The answer to a park, or the refusal that ends it.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub seq: usize,
    pub token: u64,
    pub value: Value,
}

/// A value a step handed to the outside when it fired: it leaves the run, and it
/// is not delivered to any port (ADR-0012 §1).
#[derive(Debug, Clone, PartialEq)]
pub struct Yield {
    pub seq: usize,
    pub frame: usize,
    pub scope: Scope,
    pub value: Value,
}

/// A run starting from a state rather than from the beginning: what a segment of
/// a rotating journal begins with, so that segment can be resumed on its own
/// (ADR-0012 §5). It is the root frame's state as replay would have left it —
/// values and their stamps, the queues, what has been consumed, what fired, and
/// the steps still waiting for answers.
///
/// It is only written at a phase boundary with no call in flight, so the state it
/// describes is a whole frame and nothing is owed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub seq: usize,
    /// `(node, port)`, the value it holds, and the turn that value arrived in.
    pub values: Vec<((String, String), Value, u64)>,
    /// Arrivals that have not had their turn yet.
    pub backlog: Vec<((String, String), Vec<Value>)>,
    pub consumed: Vec<((String, String), u64)>,
    pub fired: Vec<(String, Vec<u64>)>,
    pub seeded: Vec<String>,
    /// Arrivals waiting on a decision that could not be made yet.
    pub parked: Vec<((String, String), Value)>,
    pub cursor: usize,
    pub fired_in_pass: bool,
    /// Steps waiting for an answer, with the token the host would use.
    pub held: Vec<HeldIn>,
}

/// One step a resumed run is still waiting for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeldIn {
    pub token: u64,
    pub node: String,
    pub key: String,
    pub marks: Vec<u64>,
    /// Where a `collect` was draining from, and how much was taken: the batch it
    /// had already lifted out of the queue.
    pub drain: Option<(String, String, usize)>,
}

/// Where a yielded value came from: the root program, or a path into a container
/// body — the call node and which element was running.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Scope {
    #[default]
    Root,
    In(Vec<(String, usize)>),
}

/// The header: which program this is a run of, and what it was given at its
/// entry. Written before the run starts when the journal is kept up to date as
/// it goes — a crash halfway leaves a journal whose entries can still be
/// replayed.
pub fn header(graph: u64, inputs: &BTreeMap<String, Value>) -> Vec<u8> {
    let mut out = Out::new();
    out.start(graph, inputs);
    out.buf
}

/// FNV-1a, 32 bits: what a record is checked against when it is read back. Not a
/// cryptographic hash — the question is "did these bytes change after they were written",
/// which is a disk's question, not an attacker's.
fn digest(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in bytes {
        h ^= u32::from(*b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// A journal of firings: the shape a run that never waited leaves behind.
pub fn write(graph: u64, entries: &[Entry]) -> Vec<u8> {
    let records: Vec<Record> = entries.iter().cloned().map(Record::Fired).collect();
    write_with(graph, &BTreeMap::new(), &records)
}

/// A journal is the record of a run, and a run's entry is part of what happened:
/// without it a resume could not be the same run, it would be a different one
/// wearing the journal. So the entry goes in the header.
pub fn write_with(graph: u64, inputs: &BTreeMap<String, Value>, records: &[Record]) -> Vec<u8> {
    let mut out = Out::new();
    out.start(graph, inputs);
    for r in records {
        out.record(r);
    }
    out.buf
}

/// The first `keep` firings with the header: what a run killed halfway leaves.
/// A cut anywhere else is a cut record, which is refused rather than read as a
/// shorter run.
pub fn cut(bytes: &[u8], keep: usize) -> Vec<u8> {
    let mut r = In::new(bytes);
    let mut head = Vec::new();
    // The header is not a place to recover a fragment: either it is whole or the
    // file is not a journal at all.
    if r.skip_header(&mut head).is_err() {
        return bytes.to_vec();
    }
    let mut out = head;
    for _ in 0..keep {
        let at = r.at;
        match r.varint() {
            Ok(len) => {
                let end = r.at + len as usize;
                if end > r.buf.len() {
                    break;
                }
                r.at = end;
                out.extend_from_slice(&r.buf[at..end]);
            }
            Err(_) => break,
        }
    }
    out
}

/// A record's fields are fixed, so the file carries no field names: a firing is
/// `seq, frame, node, port, op, value`, in that order. The strings a program names —
/// nodes, ports, operators, record keys, variant tags — are interned: the first
/// time one appears it is written once and given a number, and after that the
/// record carries the number. Only the values are dynamic, so only they are
/// written out in full.
pub struct Out {
    buf: Vec<u8>,
    names: BTreeMap<String, u64>,
}

impl Out {
    pub fn new() -> Self {
        Out {
            buf: Vec::new(),
            names: BTreeMap::new(),
        }
    }

    fn start(&mut self, graph: u64, inputs: &BTreeMap<String, Value>) {
        self.buf.extend_from_slice(MAGIC);
        self.buf.push(VERSION);
        self.buf.extend_from_slice(&graph.to_le_bytes());
        put_varint(&mut self.buf, inputs.len() as u64);
        for (k, v) in inputs {
            put_name(&mut self.buf, &mut self.names, k);
            put_value(&mut self.buf, &mut self.names, v);
        }
    }

    /// One record: a tag, then the fields that kind has. The length prefix is
    /// outside the tag, so a cut inside a record is still a cut record.
    fn record(&mut self, r: &Record) {
        let mut body: Vec<u8> = Vec::new();
        match r {
            Record::Fired(e) => {
                body.push(0);
                put_varint(&mut body, e.seq as u64);
                put_varint(&mut body, e.frame as u64);
                put_name(&mut body, &mut self.names, &e.node);
                put_name(&mut body, &mut self.names, &e.port);
                put_name(&mut body, &mut self.names, &e.op);
                put_value(&mut body, &mut self.names, &e.value);
            }
            Record::Park(q) => {
                body.push(1);
                put_varint(&mut body, q.seq as u64);
                put_varint(&mut body, q.frame as u64);
                put_name(&mut body, &mut self.names, &q.node);
                put_varint(&mut body, q.token);
                put_raw(&mut body, &q.key);
                put_varint(&mut body, q.marks.len() as u64);
                for m in &q.marks {
                    put_varint(&mut body, *m);
                }
            }
            Record::Answer(a) => {
                body.push(2);
                put_varint(&mut body, a.seq as u64);
                put_varint(&mut body, a.token);
                put_value(&mut body, &mut self.names, &a.value);
            }
            Record::Yield(y) => {
                body.push(3);
                put_varint(&mut body, y.seq as u64);
                put_varint(&mut body, y.frame as u64);
                match &y.scope {
                    Scope::Root => put_varint(&mut body, 0),
                    Scope::In(path) => {
                        put_varint(&mut body, 1);
                        put_varint(&mut body, path.len() as u64);
                        for (node, at) in path {
                            put_name(&mut body, &mut self.names, node);
                            put_varint(&mut body, *at as u64);
                        }
                    }
                }
                put_value(&mut body, &mut self.names, &y.value);
            }
            Record::From(f) => {
                body.push(4);
                put_varint(&mut body, f.seq as u64);
                put_varint(&mut body, f.values.len() as u64);
                for ((node, port), v, stamp) in &f.values {
                    put_name(&mut body, &mut self.names, node);
                    put_name(&mut body, &mut self.names, port);
                    put_value(&mut body, &mut self.names, v);
                    put_varint(&mut body, *stamp);
                }
                put_varint(&mut body, f.backlog.len() as u64);
                for ((node, port), q) in &f.backlog {
                    put_name(&mut body, &mut self.names, node);
                    put_name(&mut body, &mut self.names, port);
                    put_varint(&mut body, q.len() as u64);
                    for v in q {
                        put_value(&mut body, &mut self.names, v);
                    }
                }
                put_varint(&mut body, f.consumed.len() as u64);
                for ((node, port), stamp) in &f.consumed {
                    put_name(&mut body, &mut self.names, node);
                    put_name(&mut body, &mut self.names, port);
                    put_varint(&mut body, *stamp);
                }
                put_varint(&mut body, f.fired.len() as u64);
                for (node, marks) in &f.fired {
                    put_name(&mut body, &mut self.names, node);
                    put_varint(&mut body, marks.len() as u64);
                    for m in marks {
                        put_varint(&mut body, *m);
                    }
                }
                put_varint(&mut body, f.seeded.len() as u64);
                for node in &f.seeded {
                    put_name(&mut body, &mut self.names, node);
                }
                put_varint(&mut body, f.parked.len() as u64);
                for ((node, port), v) in &f.parked {
                    put_name(&mut body, &mut self.names, node);
                    put_name(&mut body, &mut self.names, port);
                    put_value(&mut body, &mut self.names, v);
                }
                put_varint(&mut body, f.cursor as u64);
                body.push(u8::from(f.fired_in_pass));
                put_varint(&mut body, f.held.len() as u64);
                for h in &f.held {
                    put_varint(&mut body, h.token);
                    put_name(&mut body, &mut self.names, &h.node);
                    put_raw(&mut body, &h.key);
                    put_varint(&mut body, h.marks.len() as u64);
                    for m in &h.marks {
                        put_varint(&mut body, *m);
                    }
                    match &h.drain {
                        None => body.push(0),
                        Some((node, port, n)) => {
                            body.push(1);
                            put_name(&mut body, &mut self.names, node);
                            put_name(&mut body, &mut self.names, port);
                            put_varint(&mut body, *n as u64);
                        }
                    }
                }
            }
        }
        // The length counts the checksum too, so a record cut short is still a cut
        // record and not a record whose last four bytes happen to be missing.
        let sum = digest(&body);
        put_varint(&mut self.buf, body.len() as u64 + 4);
        self.buf.extend_from_slice(&body);
        self.buf.extend_from_slice(&sum.to_le_bytes());
    }
}

impl Default for Out {
    fn default() -> Self {
        Out::new()
    }
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_raw(out: &mut Vec<u8>, s: &str) {
    put_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// A name, interned: `0` says "this one is new, here it is", `n > 0` means
/// "number `n - 1`".
fn put_name(out: &mut Vec<u8>, names: &mut BTreeMap<String, u64>, s: &str) {
    match names.get(s) {
        Some(id) => put_varint(out, id + 1),
        None => {
            let id = names.len() as u64;
            names.insert(s.to_string(), id);
            out.push(0);
            put_raw(out, s);
        }
    }
}

const UNIT: u8 = 0;
const BOOL: u8 = 1;
const INT: u8 = 2;
const TEXT: u8 = 3;
const LIST: u8 = 4;
const RECORD: u8 = 5;
const VARIANT: u8 = 6;

fn put_value(out: &mut Vec<u8>, names: &mut BTreeMap<String, u64>, v: &Value) {
    match v {
        Value::Unit => out.push(UNIT),
        Value::Bool(b) => {
            out.push(BOOL);
            out.push(u8::from(*b));
        }
        Value::Int(i) => {
            out.push(INT);
            // Zigzag: small negatives are as short as small positives.
            put_varint(out, ((*i << 1) ^ (*i >> 63)) as u64);
        }
        Value::Text(t) => {
            out.push(TEXT);
            put_raw(out, t);
        }
        Value::List(items) => {
            out.push(LIST);
            put_varint(out, items.len() as u64);
            for item in items {
                put_value(out, names, item);
            }
        }
        Value::Record(fields) => {
            out.push(RECORD);
            put_varint(out, fields.len() as u64);
            for (k, v) in fields {
                put_name(out, names, k);
                put_value(out, names, v);
            }
        }
        Value::Variant { tag, fields } => {
            out.push(VARIANT);
            put_name(out, names, tag);
            put_varint(out, fields.len() as u64);
            for (k, v) in fields {
                put_name(out, names, k);
                put_value(out, names, v);
            }
        }
    }
}

/// One JSON value on its own, for a run's input: `--in total=42`,
/// `--in tags=["a","b"]`. It is the same reader the journal uses, so an input
/// is written the way a recorded value is.
pub fn value_text(src: &str) -> Result<Value, String> {
    let mut p = Parser {
        b: src.as_bytes(),
        i: 0,
        depth: 0,
    };
    // The one mistake worth a sentence is a bare word where a value goes: the
    // reader has written `--in name=ada` and the answer is how a text is
    // written. The rest of the parser's own words stay inside.
    let j = p.value().map_err(|e| match e.as_str() {
        "bad number" | "bad literal" => format!(
            "`{src}` is not a value: a text is written with quotes (`\"{e}\"`), a number as `5`, a list as `[1, 2]`, a record as `{{\"a\": 1}}`",
            e = src.replace('\\', "\\\\").replace('"', "\\\"")
        ),
        _ => e,
    })?;
    p.ws();
    if p.i != src.len() {
        let rest = &src[p.i..];
        // `3.5` is the other thing written by hand that has no reading here.
        if rest.starts_with('.') && matches!(j, Json::Int(_)) {
            return Err(format!(
                "`{src}` has no reading: this language has Int and no float"
            ));
        }
        return Err(format!("trailing text after the value: {rest}"));
    }
    to_value(&j).ok_or_else(|| "this value cannot cross into a program".to_string())
}

impl Journal {
    /// The firings alone: what a run that never waited leaves, and what the
    /// callers that only care about values ask for.
    pub fn fired(&self) -> Vec<Entry> {
        self.records
            .iter()
            .filter_map(|r| match r {
                Record::Fired(e) => Some(e.clone()),
                _ => None,
            })
            .collect()
    }

    /// The header must name the program this run is of: a journal from another
    /// graph is a different run, not a prefix of this one.
    pub fn check(&self, graph: u64) -> Result<(), String> {
        match self.graph {
            Some(h) if h != graph => Err(format!(
                "the journal was written for graph {h:016x}, this program is {graph:016x}"
            )),
            _ => Ok(()),
        }
    }
}

pub struct Journal {
    /// The fingerprint of the graph the records were produced by, when the
    /// file carries a header.
    pub graph: Option<u64>,
    /// What the run was given at its entry. Empty for a program with no entry.
    pub inputs: BTreeMap<String, Value>,
    /// Every record, in the order the run wrote them.
    pub records: Vec<Record>,
}

impl Journal {
    /// The shortest form of this journal that still says the same thing: the newest
    /// `From` at or before `seq`, and everything after it. A snapshot supersedes every
    /// record before it — `rebuild` replaces the state when it meets one — so dropping
    /// that prefix changes nothing a reader can observe. This is what a backend with
    /// segments skips instead of reading, and why `--resume` need not replay a long run
    /// from its first firing.
    ///
    /// `usize::MAX` means "the newest snapshot there is".
    pub fn from_seq(&self, seq: usize) -> Journal {
        let start = self
            .records
            .iter()
            .rposition(|r| matches!(r, Record::From(_)) && r.seq() <= seq);
        Journal {
            graph: self.graph,
            inputs: self.inputs.clone(),
            records: match start {
                Some(i) => self.records[i..].to_vec(),
                None => self.records.clone(),
            },
        }
    }
}

/// The reader. A journal is `MAGIC, version, fingerprint, inputs`, then one
/// record per firing. A record says its own length, so a cut inside one is a cut
/// firing — refused by name — rather than a run that is quietly shorter. A file
/// that starts with `{` is the JSON Lines form instead: same header, same
/// entries, one object a line.
///
/// This tool writes version 5 and reads version 5. Anything else is refused
/// rather than replayed field by field as if the format had not moved.
pub fn read(bytes: &[u8]) -> Result<Journal, String> {
    if bytes.first() == Some(&b'{') {
        return read_jsonl(bytes);
    }
    let mut r = In::new(bytes);
    r.header()?;
    let graph = r.graph;
    let inputs = r.inputs.clone();
    let mut records = Vec::new();
    let mut names = std::mem::take(&mut r.names);
    let mut at_record = 0usize;
    while r.at < r.buf.len() {
        at_record += 1;
        let cut = || {
            format!(
                "record {at_record}: this journal stops in the middle of a record — one record is one thing the run did, and the rest of that one was never written"
            )
        };
        let len = r.varint().map_err(|_| cut())? as usize;
        let end = r.at + len;
        if end > r.buf.len() {
            return Err(format!(
                "record {at_record}: this journal stops in the middle of a record — the record says {len} bytes and {} are left",
                r.buf.len() - r.at
            ));
        }
        if len < 4 {
            return Err(format!(
                "record {at_record}: the length says {len} bytes, which cannot hold its checksum — the file is not what this tool wrote"
            ));
        }
        let (body, sum) = r.buf[r.at..end].split_at(len - 4);
        let stored = u32::from_le_bytes([sum[0], sum[1], sum[2], sum[3]]);
        if digest(body) != stored {
            return Err(format!(
                "record {at_record}: the record's bytes do not match the checksum written with them — something changed them after the run",
            ));
        }
        let mut b = In::with_names(body, std::mem::take(&mut names));
        let parsed = b.record();
        names = b.names;
        r.at = end;
        records.push(parsed.map_err(|e| format!("record {at_record}: {e}"))?);
    }
    Ok(Journal {
        graph,
        inputs,
        records,
    })
}

/// What a poll of a journal that someone else is still writing turned up.
#[derive(Debug)]
pub enum Step {
    /// Nothing new: no more bytes, or the last record is not finished yet.
    Nothing,
    /// The records that completed since the last poll.
    More(Vec<Record>),
    /// The file is not the one this tail was reading — a compaction replaced it with a
    /// shorter one — so everything was read from the top again.
    Replaced(Vec<Record>),
}

/// A reader for a journal that grows. It keeps its place, its interning table and what it
/// has read so far, so a poll costs the bytes that arrived and not the whole file.
///
/// Two things are deliberately not errors here: a record that is still being written (the
/// writer appends a whole record at a time, but the reader can look in the middle of that
/// write) and a file that has been replaced. Both are what following a live run looks
/// like, and both are answered by waiting or by starting again rather than by refusing.
#[derive(Default)]
pub struct Tail {
    at: usize,
    started: bool,
    names: Vec<String>,
    graph: Option<u64>,
    inputs: BTreeMap<String, Value>,
    records: Vec<Record>,
}

impl Tail {
    pub fn new() -> Self {
        Tail::default()
    }

    /// Bytes of the file already accounted for.
    pub fn consumed(&self) -> usize {
        self.at
    }

    /// Everything read so far, as the reader would have returned it.
    pub fn journal(&self) -> Journal {
        Journal {
            graph: self.graph,
            inputs: self.inputs.clone(),
            records: self.records.clone(),
        }
    }

    /// Read what arrived since the last call. The bytes can be the whole file each time —
    /// that is what a poll of one file looks like — and only the new part is parsed.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Step, String> {
        // Shorter than what was read before: the file was rewritten under us. A
        // compaction writes the newest snapshot and what follows it, so the only way back
        // is to start at the top.
        let replaced = bytes.len() < self.at;
        if replaced {
            *self = Tail::new();
        }

        if !self.started {
            let mut r = In::new(bytes);
            match r.header() {
                Ok(()) => {}
                Err(e) => {
                    // A header that is not all there yet is not a bad journal.
                    if bytes.len() < MIN_HEADER {
                        return Ok(Step::Nothing);
                    }
                    return Err(e);
                }
            }
            self.graph = r.graph;
            self.inputs = r.inputs.clone();
            self.names = r.names;
            self.at = r.at;
            self.started = true;
        }

        let mut fresh = Vec::new();
        while self.at < bytes.len() {
            let start = self.at;
            let mut r = In::at(bytes, start);
            r.names = std::mem::take(&mut self.names);
            let len = match r.varint() {
                Ok(n) => n as usize,
                // The length itself is not all there yet.
                Err(_) => {
                    self.names = r.names;
                    return Ok(Step::Nothing);
                }
            };
            let end = r.at + len;
            if end > bytes.len() || len < 4 {
                self.names = r.names;
                self.at = start;
                if fresh.is_empty() {
                    return Ok(Step::Nothing);
                }
                self.records.extend(fresh.iter().cloned());
                return Ok(if replaced {
                    Step::Replaced(fresh)
                } else {
                    Step::More(fresh)
                });
            }
            let (body, sum) = bytes[r.at..end].split_at(len - 4);
            let stored = u32::from_le_bytes([sum[0], sum[1], sum[2], sum[3]]);
            if digest(body) != stored {
                self.names = r.names;
                return Err(format!(
                    "record at byte {start}: the record's bytes do not match the checksum written with them — something changed them after the run"
                ));
            }
            let mut b = In::with_names(body, std::mem::take(&mut r.names));
            let parsed = b.record();
            self.names = b.names;
            match parsed {
                Ok(rec) => {
                    fresh.push(rec);
                    self.at = end;
                }
                Err(e) => return Err(format!("record at byte {start}: {e}")),
            }
        }
        if fresh.is_empty() {
            Ok(Step::Nothing)
        } else {
            self.records.extend(fresh.iter().cloned());
            Ok(if replaced {
                Step::Replaced(fresh)
            } else {
                Step::More(fresh)
            })
        }
    }
}

struct In<'a> {
    buf: &'a [u8],
    at: usize,
    names: Vec<String>,
    graph: Option<u64>,
    inputs: BTreeMap<String, Value>,
}

impl<'a> In<'a> {
    fn new(buf: &'a [u8]) -> Self {
        In {
            buf,
            at: 0,
            names: Vec::new(),
            graph: None,
            inputs: BTreeMap::new(),
        }
    }

    /// A reader that starts `at` bytes in, with no names yet — what a tail needs when it
    /// resumes in the middle of a file it has already read the header of.
    fn at(buf: &'a [u8], at: usize) -> Self {
        In {
            buf,
            at,
            names: Vec::new(),
            graph: None,
            inputs: BTreeMap::new(),
        }
    }

    fn with_names(buf: &'a [u8], names: Vec<String>) -> Self {
        In {
            buf,
            at: 0,
            names,
            graph: None,
            inputs: BTreeMap::new(),
        }
    }

    fn byte(&mut self) -> Result<u8, String> {
        let b = *self
            .buf
            .get(self.at)
            .ok_or_else(|| "the record ends early".to_string())?;
        self.at += 1;
        Ok(b)
    }

    fn varint(&mut self) -> Result<u64, String> {
        let mut v = 0u64;
        let mut shift = 0u32;
        loop {
            let b = self.byte()?;
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
            if shift > 63 {
                return Err("a number too wide to read".to_string());
            }
        }
    }

    fn raw_text(&mut self) -> Result<String, String> {
        let n = self.varint()? as usize;
        let end = self.at + n;
        if end > self.buf.len() {
            return Err("the record ends early".to_string());
        }
        let s = std::str::from_utf8(&self.buf[self.at..end])
            .map_err(|_| "a text that is not utf-8".to_string())?
            .to_string();
        self.at = end;
        Ok(s)
    }

    fn name(&mut self) -> Result<String, String> {
        let code = self.varint()?;
        if code == 0 {
            let s = self.raw_text()?;
            self.names.push(s.clone());
            Ok(s)
        } else {
            self.names
                .get(code as usize - 1)
                .cloned()
                .ok_or_else(|| format!("name number {code} was never written"))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("a value nested too deep".to_string());
        }
        match self.byte()? {
            UNIT => Ok(Value::Unit),
            BOOL => Ok(Value::Bool(self.byte()? != 0)),
            INT => {
                let u = self.varint()?;
                Ok(Value::Int(((u >> 1) as i64) ^ -((u & 1) as i64)))
            }
            TEXT => Ok(Value::Text(self.raw_text()?)),
            LIST => {
                let n = self.varint()? as usize;
                let mut items = Vec::with_capacity(n.min(1024));
                for _ in 0..n {
                    items.push(self.value(depth + 1)?);
                }
                Ok(Value::List(items))
            }
            RECORD => {
                let n = self.varint()? as usize;
                let mut fields = BTreeMap::new();
                for _ in 0..n {
                    let k = self.name()?;
                    let v = self.value(depth + 1)?;
                    fields.insert(k, v);
                }
                Ok(Value::Record(fields))
            }
            VARIANT => {
                let tag = self.name()?;
                let n = self.varint()? as usize;
                let mut fields = BTreeMap::new();
                for _ in 0..n {
                    let k = self.name()?;
                    let v = self.value(depth + 1)?;
                    fields.insert(k, v);
                }
                Ok(Value::Variant { tag, fields })
            }
            other => Err(format!("value tag {other} is not one this tool writes")),
        }
    }

    /// One record: the tag says which kind, and each kind reads its own fields.
    fn record(&mut self) -> Result<Record, String> {
        match self.byte()? {
            0 => {
                let seq = self.varint()? as usize;
                let frame = self.varint()? as usize;
                let node = self.name()?;
                let port = self.name()?;
                let op = self.name()?;
                let value = self.value(0)?;
                Ok(Record::Fired(Entry {
                    seq,
                    frame,
                    node,
                    op,
                    port,
                    value,
                }))
            }
            1 => {
                let seq = self.varint()? as usize;
                let frame = self.varint()? as usize;
                let node = self.name()?;
                let token = self.varint()?;
                let key = self.raw_text()?;
                let n = self.varint()? as usize;
                let mut marks = Vec::with_capacity(n);
                for _ in 0..n {
                    marks.push(self.varint()?);
                }
                Ok(Record::Park(Park {
                    seq,
                    frame,
                    node,
                    token,
                    key,
                    marks,
                }))
            }
            2 => {
                let seq = self.varint()? as usize;
                let token = self.varint()?;
                let value = self.value(0)?;
                Ok(Record::Answer(Answer { seq, token, value }))
            }
            3 => {
                let seq = self.varint()? as usize;
                let frame = self.varint()? as usize;
                let scope = match self.varint()? {
                    0 => Scope::Root,
                    _ => {
                        let n = self.varint()? as usize;
                        let mut path = Vec::with_capacity(n);
                        for _ in 0..n {
                            let node = self.name()?;
                            let at = self.varint()? as usize;
                            path.push((node, at));
                        }
                        Scope::In(path)
                    }
                };
                let value = self.value(0)?;
                Ok(Record::Yield(Yield {
                    seq,
                    frame,
                    scope,
                    value,
                }))
            }
            4 => {
                let seq = self.varint()? as usize;
                let n = self.varint()? as usize;
                let mut values = Vec::with_capacity(n);
                for _ in 0..n {
                    let node = self.name()?;
                    let port = self.name()?;
                    let v = self.value(0)?;
                    let stamp = self.varint()?;
                    values.push(((node, port), v, stamp));
                }
                let n = self.varint()? as usize;
                let mut backlog = Vec::with_capacity(n);
                for _ in 0..n {
                    let node = self.name()?;
                    let port = self.name()?;
                    let k = self.varint()? as usize;
                    let mut q = Vec::with_capacity(k);
                    for _ in 0..k {
                        q.push(self.value(0)?);
                    }
                    backlog.push(((node, port), q));
                }
                let n = self.varint()? as usize;
                let mut consumed = Vec::with_capacity(n);
                for _ in 0..n {
                    let node = self.name()?;
                    let port = self.name()?;
                    consumed.push(((node, port), self.varint()?));
                }
                let n = self.varint()? as usize;
                let mut fired = Vec::with_capacity(n);
                for _ in 0..n {
                    let node = self.name()?;
                    let k = self.varint()? as usize;
                    let mut marks = Vec::with_capacity(k);
                    for _ in 0..k {
                        marks.push(self.varint()?);
                    }
                    fired.push((node, marks));
                }
                let n = self.varint()? as usize;
                let mut seeded = Vec::with_capacity(n);
                for _ in 0..n {
                    seeded.push(self.name()?);
                }
                let n = self.varint()? as usize;
                let mut parked = Vec::with_capacity(n);
                for _ in 0..n {
                    let node = self.name()?;
                    let port = self.name()?;
                    parked.push(((node, port), self.value(0)?));
                }
                let cursor = self.varint()? as usize;
                let fired_in_pass = self.byte()? != 0;
                let n = self.varint()? as usize;
                let mut held = Vec::with_capacity(n);
                for _ in 0..n {
                    let token = self.varint()?;
                    let node = self.name()?;
                    let key = self.raw_text()?;
                    let k = self.varint()? as usize;
                    let mut marks = Vec::with_capacity(k);
                    for _ in 0..k {
                        marks.push(self.varint()?);
                    }
                    let drain = if self.byte()? == 0 {
                        None
                    } else {
                        let node = self.name()?;
                        let port = self.name()?;
                        Some((node, port, self.varint()? as usize))
                    };
                    held.push(HeldIn {
                        token,
                        node,
                        key,
                        marks,
                        drain,
                    });
                }
                Ok(Record::From(Snapshot {
                    seq,
                    values,
                    backlog,
                    consumed,
                    fired,
                    seeded,
                    parked,
                    cursor,
                    fired_in_pass,
                    held,
                }))
            }
            tag => Err(format!("a record starts with a kind, and this one starts with {tag}")),
        }
    }

    fn header(&mut self) -> Result<(), String> {
        if self.buf.is_empty() {
            return Ok(());
        }
        if self.buf.len() < 4 || &self.buf[..4] != MAGIC {
            return Err(
                "this is not a score journal: the bytes do not begin with `SCRJ`".to_string(),
            );
        }
        self.at = 4;
        let version = self.byte()?;
        if version != VERSION {
            return Err(format!(
                "this journal is version {version}, and this tool reads version {VERSION}"
            ));
        }
        let mut fp = [0u8; 8];
        for slot in fp.iter_mut() {
            *slot = self.byte()?;
        }
        self.graph = Some(u64::from_le_bytes(fp));
        let n = self.varint()?;
        for _ in 0..n {
            let k = self.name()?;
            let v = self.value(0)?;
            self.inputs.insert(k, v);
        }
        Ok(())
    }

    fn skip_header(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        self.header()?;
        out.extend_from_slice(&self.buf[..self.at]);
        Ok(())
    }
}

fn to_value(j: &Json) -> Option<Value> {
    Some(match j {
        Json::Int(i) => Value::Int(*i),
        Json::Bool(b) => Value::Bool(*b),
        Json::Str(s) => Value::Text(s.clone()),
        Json::Null => Value::Unit,
        Json::Arr(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(to_value(item)?);
            }
            Value::List(out)
        }
        Json::Obj(fields) => {
            if let (Some(Json::Str(tag)), Some(Json::Obj(payload))) =
                (fields.get("variant"), fields.get("fields"))
            {
                let mut out = BTreeMap::new();
                for (k, v) in payload {
                    out.insert(k.clone(), to_value(v)?);
                }
                return Some(Value::Variant {
                    tag: tag.clone(),
                    fields: out,
                });
            }
            let mut out = BTreeMap::new();
            for (k, v) in fields {
                out.insert(k.clone(), to_value(v)?);
            }
            Value::Record(out)
        }
    })
}

#[derive(Debug)]
enum Json {
    Int(i64),
    Bool(bool),
    Null,
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

/// A value nested deeper than this is refused rather than parsed. The scanner
/// recurses once per level, so without a bound a file someone edited — or a
/// hostile `--in` — would take the process down with a stack overflow instead
/// of coming back as a message.
const MAX_DEPTH: usize = 128;

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    depth: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self
            .b
            .get(self.i)
            .is_some_and(|c| (*c as char).is_ascii_whitespace())
        {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn expect(&mut self, c: u8) -> Result<(), String> {
        self.ws();
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected `{}` at byte {}", c as char, self.i))
        }
    }

    fn word(&mut self, w: &[u8]) -> Result<(), String> {
        if self.b[self.i..].starts_with(w) {
            self.i += w.len();
            Ok(())
        } else {
            Err("bad literal".to_string())
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        match self.peek() {
            Some(b'"') => Ok(Json::Str(self.string()?)),
            // Only the containers count as a level: a value at the bottom of
            // 128 of them is depth 128, not 129.
            Some(b'[') => self.nested(Parser::array),
            Some(b'{') => Ok(Json::Obj(self.nested(Parser::object)?)),
            Some(b't') => {
                self.word(b"true")?;
                Ok(Json::Bool(true))
            }
            Some(b'f') => {
                self.word(b"false")?;
                Ok(Json::Bool(false))
            }
            Some(b'n') => {
                self.word(b"null")?;
                Ok(Json::Null)
            }
            Some(c) if c == b'-' || c.is_ascii_digit() => self.int(),
            // A word that is not `true`, `false` or `null`: the caller maps this
            // to the sentence that shows how the text was meant to be written.
            Some(c) if c.is_ascii_alphabetic() => Err("bad literal".to_string()),
            // Anything else starts no value. Which character it is, is the whole
            // message: `{"a": }` used to reach `int()`, fail as `bad number`, and
            // come back as "this is not a value, write it as a text" — advice to
            // quote the record it had just failed to read.
            Some(c) => Err(format!(
                "`{}` starts no value: a value is `5`, `true`, `false`, `null`, a text in quotes, a list or a record",
                c as char
            )),
            None => Err("a value is missing: the text ends here".to_string()),
        }
    }

    fn array(&mut self) -> Result<Json, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            if self.peek() == Some(b']') {
                return Err("a list does not end with `,`: remove it".to_string());
            }
            if self.peek().is_none() {
                return Err("a list is not closed: `]` is missing".to_string());
            }
            items.push(self.value()?);
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                None => return Err("a list is not closed: `]` is missing".to_string()),
                Some(c) => {
                    return Err(format!(
                        "an item ends with `,` or `]`, and this one has `{}`",
                        c as char
                    ));
                }
            }
        }
    }

    fn int(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        std::str::from_utf8(&self.b[start..self.i])
            .ok()
            .and_then(|s| s.parse().ok())
            .map(Json::Int)
            .ok_or_else(|| "bad number".to_string())
    }

    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return Err(format!("the value nests deeper than {MAX_DEPTH} levels"));
        }
        let out = f(self);
        self.depth -= 1;
        out
    }

    /// The four hex digits of a `\u` escape, consumed.
    fn hex4(&mut self) -> Result<u32, String> {
        let hex = self.b.get(self.i..self.i + 4).ok_or("bad \\u escape")?;
        let n = u32::from_str_radix(std::str::from_utf8(hex).map_err(|_| "bad \\u escape")?, 16)
            .map_err(|_| "bad \\u escape")?;
        self.i += 4;
        Ok(n)
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = self.peek().ok_or("unterminated string")?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).map_err(|_| "bad utf-8".to_string()),
                b'\\' => {
                    let e = self.peek().ok_or("bad escape")?;
                    self.i += 1;
                    match e {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let n = self.hex4()?;
                            // JSON writes what UTF-16 cannot hold as a pair of
                            // escapes; a high surrogate alone is not a
                            // character, so it is read together with the low
                            // one that must follow it.
                            let code = if (0xd800..0xdc00).contains(&n) {
                                if self.peek() != Some(b'\\') {
                                    return Err("lone surrogate in a \\u escape".to_string());
                                }
                                self.i += 1;
                                if self.peek() != Some(b'u') {
                                    return Err("lone surrogate in a \\u escape".to_string());
                                }
                                self.i += 1;
                                let low = self.hex4()?;
                                if !(0xdc00..0xe000).contains(&low) {
                                    return Err("lone surrogate in a \\u escape".to_string());
                                }
                                0x1_0000 + ((n - 0xd800) << 10) + (low - 0xdc00)
                            } else if (0xdc00..0xe000).contains(&n) {
                                return Err("lone surrogate in a \\u escape".to_string());
                            } else {
                                n
                            };
                            let ch = char::from_u32(code).ok_or("bad codepoint")?;
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        other => {
                            return Err(format!(
                                "`\\{}` is not an escape; a string here has \\n \\t \\r \\\\ \\\" and \\u",
                                other as char
                            ));
                        }
                    }
                }
                other => out.push(other),
            }
        }
    }

    fn object(&mut self) -> Result<BTreeMap<String, Json>, String> {
        self.expect(b'{')?;
        let mut map = BTreeMap::new();
        self.ws();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(map);
        }
        loop {
            self.ws();
            match self.peek() {
                None => return Err("a record is not closed: `}` is missing".to_string()),
                Some(b'}') => {
                    return Err("a record does not end with `,`: remove it".to_string());
                }
                _ => {}
            }
            // A key written the way program text writes it — `--in x={a: 1}`.
            // The boundary reads JSON, and the whole difference is the quotes, so
            // the sentence says that instead of `expected `"` at byte 1`, which
            // points at a byte and not at the thing to change.
            if self
                .peek()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
            {
                return Err(
                    "a record here is `{\"name\": value}`: a key keeps its quotes at the boundary, where program text writes `{name: value}`"
                        .to_string(),
                );
            }
            let key = self.string()?;
            // `{"a" 1}` and `{"a" 1, "b": 2}` are one keystroke apart from what
            // works, and `expected `:` at byte 5` names a byte instead of the
            // missing `: <value>`.
            self.expect(b':')
                .map_err(|_| format!("`{key}` needs `: <value>` in a record"))?;
            let value = self.value()?;
            map.insert(key, value);
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(map);
                }
                None => return Err("a record is not closed: `}` is missing".to_string()),
                Some(c) => {
                    return Err(format!(
                        "a field ends with `,` or `}}`, and this one has `{}`",
                        c as char
                    ));
                }
            }
        }
    }
}

/// The same journal as JSON Lines: a header object, then one object per firing.
/// It is the form to read by eye or hand to `jq`; every field carries its own
/// name and no value is interned, so it costs about 3.5x the bytes. Written by
/// `score journal`, and read back by `read` when a file starts with `{`.
pub fn jsonl(graph: u64, inputs: &BTreeMap<String, Value>, records: &[Record]) -> String {
    let mut given = String::from("{");
    for (i, (k, v)) in inputs.iter().enumerate() {
        if i > 0 {
            given.push(',');
        }
        given.push_str(&json_string(k));
        given.push(':');
        given.push_str(&v.to_json());
    }
    given.push('}');
    let mut out = format!("{{\"version\":{VERSION},\"graph\":\"{graph:016x}\",\"in\":{given}}}\n");
    for r in records {
        match r {
            Record::Fired(e) => out.push_str(&format!(
                "{{\"kind\":\"fired\",\"seq\":{},\"frame\":{},\"node\":{},\"op\":{},\"port\":{},\"value\":{}}}\n",
                e.seq,
                e.frame,
                json_string(&e.node),
                json_string(&e.op),
                json_string(&e.port),
                e.value.to_json()
            )),
            // A state to start a segment from: counts, since the state itself is
            // for a run, not for reading. `score journal` is for the story.
            Record::From(f) => out.push_str(&format!(
                "{{\"kind\":\"from\",\"seq\":{},\"values\":{},\"queues\":{},\"waiting\":{}}}\n",
                f.seq,
                f.values.len(),
                f.backlog.len(),
                f.held.len()
            )),
            Record::Park(q) => {
                let marks: Vec<String> = q.marks.iter().map(|m| m.to_string()).collect();
                out.push_str(&format!(
                    "{{\"kind\":\"park\",\"seq\":{},\"frame\":{},\"node\":{},\"token\":{},\"key\":{},\"marks\":[{}]}}\n",
                    q.seq,
                    q.frame,
                    json_string(&q.node),
                    q.token,
                    json_string(&q.key),
                    marks.join(",")
                ));
            }
            Record::Answer(a) => out.push_str(&format!(
                "{{\"kind\":\"answer\",\"seq\":{},\"token\":{},\"value\":{}}}\n",
                a.seq,
                a.token,
                a.value.to_json()
            )),
            Record::Yield(y) => {
                let scope = match &y.scope {
                    Scope::Root => "\"root\"".to_string(),
                    Scope::In(path) => {
                        let steps: Vec<String> = path
                            .iter()
                            .map(|(n, at)| {
                                format!("{{\"node\":{},\"at\":{}}}", json_string(n), at)
                            })
                            .collect();
                        format!("[{}]", steps.join(","))
                    }
                };
                out.push_str(&format!(
                    "{{\"kind\":\"yield\",\"seq\":{},\"frame\":{},\"scope\":{},\"value\":{}}}\n",
                    y.seq,
                    y.frame,
                    scope,
                    y.value.to_json()
                ));
            }
        }
    }
    out
}

/// The JSON Lines reader. A line that was cut in the middle is refused by name,
/// the same way a cut record is: a shorter run is not the same run.
fn read_jsonl(bytes: &[u8]) -> Result<Journal, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("this journal is not UTF-8: {e}"))?;
    if !text.ends_with('\n') {
        return Err(
            "this journal stops in the middle of a line — the JSON Lines form is one object a line, and the last one was never finished".to_string(),
        );
    }
    let mut lines = text.lines();
    let head = lines.next().ok_or("this journal is empty")?;
    let head = line_value(head).map_err(|e| format!("the header: {e}"))?;
    let version = whole(&head, "version").map_err(|e| format!("the header: {e}"))?;
    if version != VERSION as usize {
        return Err(format!(
            "this journal is version {version}, and this tool reads version {VERSION}"
        ));
    }
    let graph = match head.get("graph") {
        Some(Value::Text(t)) => u64::from_str_radix(t, 16)
            .map_err(|_| format!("the header's `graph` is `{t}`, and a fingerprint is sixteen hex digits"))?,
        Some(_) => return Err("the header's `graph` is not a text".to_string()),
        None => return Err("the header has no `graph`".to_string()),
    };
    let inputs = match head.get("in") {
        Some(Value::Record(m)) => m.clone(),
        Some(_) => return Err("the header's `in` is not a record".to_string()),
        None => BTreeMap::new(),
    };
    let mut records = Vec::new();
    for (i, line) in lines.enumerate() {
        let at_record = i + 1;
        if line.trim().is_empty() {
            continue;
        }
        let r = line_value(line).map_err(|e| format!("record {at_record}: {e}"))?;
        let kind = named(&r, "kind").map_err(|e| format!("record {at_record}: {e}"))?;
        let record = match kind.as_str() {
            "fired" => Record::Fired(Entry {
                seq: whole(&r, "seq").map_err(|e| format!("record {at_record}: {e}"))?,
                frame: whole(&r, "frame").map_err(|e| format!("record {at_record}: {e}"))?,
                node: named(&r, "node").map_err(|e| format!("record {at_record}: {e}"))?,
                op: named(&r, "op").map_err(|e| format!("record {at_record}: {e}"))?,
                port: named(&r, "port").map_err(|e| format!("record {at_record}: {e}"))?,
                value: match r.get("value") {
                    Some(v) => v.clone(),
                    None => return Err(format!("record {at_record}: no `value`")),
                },
            }),
            "park" => {
                let marks = match r.get("marks") {
                    Some(Value::List(ms)) => ms
                        .iter()
                        .map(|m| match m {
                            Value::Int(i) if *i >= 0 => Ok(*i as u64),
                            _ => Err(format!("record {at_record}: a mark is a whole number")),
                        })
                        .collect::<Result<Vec<u64>, String>>()?,
                    Some(_) => return Err(format!("record {at_record}: `marks` is not a list")),
                    None => return Err(format!("record {at_record}: no `marks`")),
                };
                Record::Park(Park {
                    seq: whole(&r, "seq").map_err(|e| format!("record {at_record}: {e}"))?,
                    frame: whole(&r, "frame").map_err(|e| format!("record {at_record}: {e}"))?,
                    node: named(&r, "node").map_err(|e| format!("record {at_record}: {e}"))?,
                    token: whole(&r, "token").map_err(|e| format!("record {at_record}: {e}"))? as u64,
                    key: named(&r, "key").map_err(|e| format!("record {at_record}: {e}"))?,
                    marks,
                })
            }
            "answer" => Record::Answer(Answer {
                seq: whole(&r, "seq").map_err(|e| format!("record {at_record}: {e}"))?,
                token: whole(&r, "token").map_err(|e| format!("record {at_record}: {e}"))? as u64,
                value: match r.get("value") {
                    Some(v) => v.clone(),
                    None => return Err(format!("record {at_record}: no `value`")),
                },
            }),
            "yield" => {
                let scope = match r.get("scope") {
                    Some(Value::Text(t)) if t == "root" => Scope::Root,
                    Some(Value::List(path)) => {
                        let mut steps = Vec::with_capacity(path.len());
                        for step in path {
                            let Value::Record(m) = step else {
                                return Err(format!(
                                    "record {at_record}: a scope step is an object"
                                ));
                            };
                            steps.push((
                                named(m, "node").map_err(|e| format!("record {at_record}: {e}"))?,
                                whole(m, "at").map_err(|e| format!("record {at_record}: {e}"))?,
                            ));
                        }
                        Scope::In(steps)
                    }
                    Some(_) => {
                        return Err(format!(
                            "record {at_record}: `scope` is `\"root\"` or a list of steps"
                        ));
                    }
                    None => return Err(format!("record {at_record}: no `scope`")),
                };
                Record::Yield(Yield {
                    seq: whole(&r, "seq").map_err(|e| format!("record {at_record}: {e}"))?,
                    frame: whole(&r, "frame").map_err(|e| format!("record {at_record}: {e}"))?,
                    scope,
                    value: match r.get("value") {
                        Some(v) => v.clone(),
                        None => return Err(format!("record {at_record}: no `value`")),
                    },
                })
            }
            other => {
                return Err(format!(
                    "record {at_record}: `{other}` is not a kind; a record is `fired`, `park`, `answer` or `yield`"
                ));
            }
        };
        records.push(record);
    }
    Ok(Journal {
        graph: Some(graph),
        inputs,
        records,
    })
}

/// One JSON Lines record, read with the same reader a `--in` value goes through:
/// the objects in a journal are values, so there is one set of rules for both.
fn line_value(line: &str) -> Result<BTreeMap<String, Value>, String> {
    match value_text(line).map_err(|e| format!("not a value: {e}"))? {
        Value::Record(m) => Ok(m),
        _ => Err("a journal record is an object".to_string()),
    }
}

fn whole(m: &BTreeMap<String, Value>, k: &str) -> Result<usize, String> {
    match m.get(k) {
        Some(Value::Int(i)) if *i >= 0 => Ok(*i as usize),
        Some(_) => Err(format!("`{k}` is not a whole number")),
        None => Err(format!("no `{k}`")),
    }
}

fn named(m: &BTreeMap<String, Value>, k: &str) -> Result<String, String> {
    match m.get(k) {
        Some(Value::Text(t)) => Ok(t.clone()),
        Some(_) => Err(format!("`{k}` is not a text")),
        None => Err(format!("no `{k}`")),
    }
}

/// What a host does with the entries a run produces.
///
/// The engine hands each firing over and never touches storage: whether that is
/// a file, a log, or nothing at all is the host's decision. A host that keeps
/// nothing says so by doing nothing — [`Silent`] is that host, and it is what a
/// run without a journal uses.
pub trait Recorder {
    /// One header per run: the format version, the graph's fingerprint, and the
    /// values the entry was given. Called once, before the first entry, because
    /// an entry without a header is refused on the way back in.
    fn begin(&mut self, graph: u64, inputs: &BTreeMap<String, Value>) -> Result<(), String>;

    /// The entries of one phase, in firing order. Called as the run goes, so a
    /// run killed halfway leaves what it did; one call per phase is also the
    /// unit a backend flushes on.
    fn save(&mut self, records: &[Record]) -> Result<(), String>;

    /// Everything saved so far, or `None` when this recorder keeps nothing.
    fn load(&mut self) -> Result<Option<Journal>, String>;

    /// Everything from the newest snapshot at or before `seq`, to the end.
    ///
    /// The point of this method is to NOT read what a snapshot already covers: a backend
    /// that keeps segments should override it and skip the files before that one. The
    /// default reads everything and trims, which is right for one file and gives every
    /// implementation the same answer.
    fn load_from(&mut self, seq: usize) -> Result<Option<Journal>, String> {
        Ok(self.load()?.map(|j| j.from_seq(seq)))
    }
}

/// The file backend: the binary record this tool reads and writes.
/// How long a written batch may sit in the page cache before it is forced to
/// disk. A process that is killed loses nothing that reached the kernel — the
/// flush is enough for that — so this window is about the machine going down,
/// and it is a window on purpose: `sync_all` costs ~375µs on this disk, which
/// against a phase that fires a `lit` is most of the run. Fifty milliseconds
/// bounds both the loss and the price.
const SYNC_EVERY: std::time::Duration = std::time::Duration::from_millis(50);

/// How much a journal may grow past its last compaction before it is rewritten. The
/// rewrite keeps everything after the newest snapshot and drops the prefix the snapshot
/// supersedes; at a megabyte that is a read, a write and a rename, against a run that has
/// been going long enough to write a megabyte in the first place.
const COMPACT_AT: usize = 1 << 20;

pub struct File {
    path: std::path::PathBuf,
    out: Option<std::fs::File>,
    /// Bytes handed to the file since it was opened: what a segment is measured
    /// in.
    written: usize,
    /// When the file was last forced to disk, for `SYNC_EVERY`.
    since_sync: Option<std::time::Instant>,
    /// The interning table, kept across saves: a name is written once per run,
    /// not once per batch.
    state: Out,
    /// Bytes the file had at its last compaction, and how much growth triggers the
    /// next one. A journal only grows and a run that parks keeps growing it, but a
    /// snapshot makes everything before it unobservable — so that prefix can go.
    compacted: usize,
    compact_at: usize,
}

impl File {
    /// Open for writing. The path is truncated at once, so a path that cannot be
    /// written is found before anything runs.
    pub fn create(path: &str) -> Result<Self, String> {
        let out = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        Ok(File {
            path: std::path::PathBuf::from(path),
            out: Some(out),
            written: 0,
            since_sync: None,
            state: Out::new(),
            compacted: 0,
            compact_at: COMPACT_AT,
        })
    }

    /// Open for reading only. A `--resume` wants what is already on disk and
    /// nothing else: opening this way neither creates nor truncates, and saving
    /// through it is refused rather than silently dropped.
    pub fn read(path: &str) -> Self {
        File {
            path: std::path::PathBuf::from(path),
            out: None,
            written: 0,
            since_sync: None,
            state: Out::new(),
            compacted: 0,
            compact_at: COMPACT_AT,
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        use std::io::Write;
        let out = self
            .out
            .as_mut()
            .ok_or_else(|| "this recorder was opened for reading, so it has nothing to save".to_string())?;
        out.write_all(bytes)
            .and_then(|_| out.flush())
            .map_err(|e| e.to_string())?;
        self.written += bytes.len();
        if self.since_sync.is_none_or(|t| t.elapsed() >= SYNC_EVERY) {
            out.sync_all().map_err(|e| e.to_string())?;
            self.since_sync = Some(std::time::Instant::now());
        }
        Ok(())
    }

    /// Rewrite the file as the newest snapshot and what follows it. Atomic: the new file
    /// is written beside this one and renamed over it, so a process that dies here leaves
    /// the old journal whole rather than half a new one.
    ///
    /// Nothing to shed (no snapshot yet) costs a read and changes nothing.
    fn compact(&mut self) -> Result<(), String> {
        let bytes = std::fs::read(&self.path).map_err(|e| e.to_string())?;
        if bytes.is_empty() {
            return Ok(());
        }
        let whole = read(&bytes).map_err(|e| format!("bad journal {}: {e}", self.path.display()))?;
        let kept = whole.from_seq(usize::MAX);
        if kept.records.len() == whole.records.len() {
            // No snapshot: every record is still observable, so there is nothing to drop.
            self.compacted = self.written;
            return Ok(());
        }
        let mut state = Out::new();
        state.start(whole.graph.unwrap_or(0), &whole.inputs);
        for r in &kept.records {
            state.record(r);
        }
        let next = std::mem::take(&mut state.buf);
        let beside = self.path.with_extension("compacting");
        std::fs::write(&beside, &next).map_err(|e| e.to_string())?;
        std::fs::rename(&beside, &self.path).map_err(|e| e.to_string())?;

        // Carry the interning table the rewritten file ends with: a record appended after
        // this one must agree with it about what name 3 means.
        self.state = state;
        self.state.buf.clear();
        self.out = Some(
            std::fs::OpenOptions::new()
                .append(true)
                .open(&self.path)
                .map_err(|e| e.to_string())?,
        );
        self.written = next.len();
        self.compacted = next.len();
        Ok(())
    }

    /// Where the next compaction is due. A host that writes a lot sets this once; the
    /// default is [`COMPACT_AT`].
    pub fn compact_at(&mut self, bytes: usize) {
        self.compact_at = bytes;
    }

    /// Whatever the encoder has ready, on its way to the file in one write.
    fn drain(&mut self) -> Result<(), String> {
        let bytes = std::mem::take(&mut self.state.buf);
        self.write(&bytes)
    }
}

impl Recorder for File {
    fn begin(&mut self, graph: u64, inputs: &BTreeMap<String, Value>) -> Result<(), String> {
        self.state = Out::new();
        self.state.start(graph, inputs);
        self.drain()
    }

    fn save(&mut self, records: &[Record]) -> Result<(), String> {
        for r in records {
            self.state.record(r);
        }
        self.drain()?;
        if self.compact_at > 0 && self.written >= self.compacted + self.compact_at {
            self.compact()?;
        }
        Ok(())
    }

    fn load(&mut self) -> Result<Option<Journal>, String> {
        match std::fs::read(&self.path) {
            Ok(bytes) if bytes.is_empty() => Ok(None),
            Ok(bytes) => read(&bytes)
                .map(Some)
                .map_err(|e| format!("bad journal {}: {e}", self.path.display())),
            // A path that is not there is not "nothing saved yet": the file
            // backend writes a header before the first entry, so a run it kept
            // is never an absent file. `None` is for a file that exists and is
            // empty, which is what a store with nothing in it looks like.
            Err(e) => Err(format!("cannot read {}: {e}", self.path.display())),
        }
    }
}

/// A host that keeps nothing: saving is a no-op and there is nothing to load.
pub struct Silent;

/// A journal kept in segments. When the file in hand passes a size, the next one
/// begins with a snapshot of the run (`Record::From`), so every segment can be
/// resumed on its own — that is what makes rotation more than a byte limit
/// (ADR-0012 §5).
///
/// It is not a `Recorder`: cutting a segment takes the state, and only whoever
/// drives the run has that. The host writes a segment through it, asks whether
/// it is full, and hands over `Instance::snapshot()` when it is.
pub struct Segments {
    /// `<prefix>.1`, `<prefix>.2`, …
    prefix: String,
    limit: usize,
    count: usize,
    bytes: usize,
    file: File,
}

impl Segments {
    /// The first segment is written at once, so a path that cannot be written is
    /// found before anything runs.
    pub fn create(
        prefix: &str,
        limit: usize,
        graph: u64,
        inputs: &BTreeMap<String, Value>,
    ) -> Result<Self, String> {
        let mut file = File::create(&format!("{prefix}.1"))?;
        file.begin(graph, inputs)?;
        let mut seg = Segments {
            prefix: prefix.to_string(),
            limit,
            count: 1,
            bytes: 0,
            file,
        };
        seg.bytes = seg.file.written;
        Ok(seg)
    }

    /// One batch, as `Recorder::save` would have written it.
    pub fn save(&mut self, records: &[Record]) -> Result<(), String> {
        self.file.save(records)?;
        self.bytes = self.file.written;
        Ok(())
    }

    /// Whether the segment in hand has reached the size the caller asked for.
    pub fn full(&self) -> bool {
        self.bytes >= self.limit
    }

    /// Start the next segment from the state given: a header, then the snapshot,
    /// then whatever fires after it. The file in hand is finished (its last batch
    /// was flushed when it was written).
    pub fn next(&mut self, graph: u64, inputs: &BTreeMap<String, Value>, snap: Snapshot) -> Result<(), String> {
        self.count += 1;
        let mut file = File::create(&format!("{}.{}", self.prefix, self.count))?;
        file.begin(graph, inputs)?;
        file.save(&[Record::From(snap)])?;
        self.file = file;
        self.bytes = self.file.written;
        Ok(())
    }

    /// The segments written so far, oldest first.
    pub fn paths(&self) -> Vec<String> {
        (1..=self.count)
            .map(|i| format!("{}.{i}", self.prefix))
            .collect()
    }
}

impl Recorder for Silent {
    fn begin(&mut self, _graph: u64, _inputs: &BTreeMap<String, Value>) -> Result<(), String> {
        Ok(())
    }

    fn save(&mut self, _records: &[Record]) -> Result<(), String> {
        Ok(())
    }

    fn load(&mut self) -> Result<Option<Journal>, String> {
        Ok(None)
    }
}

/// The glue between the engine's sink and a recorder: every firing goes to the
/// recorder, and the first failure is kept rather than raised — a sink cannot
/// fail, so a write error must not vanish either.
pub struct Feed<'a> {
    pub recorder: &'a mut dyn Recorder,
    pub error: Option<String>,
}

impl<'a> Feed<'a> {
    pub fn new(recorder: &'a mut dyn Recorder) -> Self {
        Feed {
            recorder,
            error: None,
        }
    }

    /// One record, on its way to the recorder.
    pub fn record(&mut self, r: &Record) {
        if self.error.is_none()
            && let Err(e) = self.recorder.save(std::slice::from_ref(r))
        {
            self.error = Some(e);
        }
    }
}
