//! The run journal: one JSON object per firing, and the reader that turns it
//! back into a seed for a resumed run.

use std::collections::BTreeMap;

use crate::exec::Entry;
use crate::value::{Value, json_string};

pub fn write(graph: u64, entries: &[Entry]) -> String {
    write_with(graph, &BTreeMap::new(), entries)
}

/// A journal is the record of a run, and a run's entry is part of what
/// happened: without it a resume could not be the same run, it would be a
/// different one wearing the journal. So the entry goes in the header.
pub fn write_with(graph: u64, inputs: &BTreeMap<String, Value>, entries: &[Entry]) -> String {
    let mut out = header(graph, inputs);
    for e in entries {
        out.push_str(&line(e));
    }
    out
}

/// The first line: which program this is a run of, and what it was given at its
/// entry. Written before the run starts when the journal is kept up to date as
/// it goes — a crash halfway leaves a journal whose entries can still be replayed.
pub fn header(graph: u64, inputs: &BTreeMap<String, Value>) -> String {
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
    format!("{{\"version\":3,\"graph\":\"{graph:016x}\",\"in\":{given}}}\n")
}

/// One firing, as a line. A journal is line-oriented so a run can hand each
/// entry over as it happens and a reader still gets a prefix of it: a line cut
/// in half by a crash is reported as a bad journal rather than read as a
/// different run.
pub fn line(e: &Entry) -> String {
    format!(
        "{{\"seq\":{},\"node\":{},\"op\":{},\"port\":{},\"value\":{}}}\n",
        e.seq,
        json_string(&e.node),
        json_string(&e.op),
        json_string(&e.port),
        e.value.to_json()
    )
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

pub struct Journal {
    /// The fingerprint of the graph the entries were produced by, when the
    /// file carries a header.
    pub graph: Option<u64>,
    /// What the run was given at its entry. Empty for a program with no entry
    /// and for a journal written before the header carried it.
    pub inputs: BTreeMap<String, Value>,
    pub entries: Vec<Entry>,
}

/// The format this tool writes. The one before it is still read: its header
/// carried no `in`, which reads as a run that was given nothing at the entry.
/// Anything else is refused rather than replayed field by field as if the
/// format had not moved.
pub const VERSION: i64 = 3;
pub const OLDEST: i64 = 2;

pub fn read(src: &str) -> Result<Journal, String> {
    match read_lines(src) {
        Ok(j) => Ok(j),
        // A journal is one line per firing and every line ends with one, so a
        // last line that does not is a file that was cut. Saying the JSON string
        // was unterminated describes the reader's parser; the reader's problem is
        // that the file stops in the middle of a firing.
        Err(e) if !src.is_empty() && !src.ends_with('\n') => {
            let last = src.lines().count();
            if e.starts_with(&format!("line {last}: ")) {
                Err(format!(
                    "line {last}: this journal stops in the middle of its last line — a line is one firing, and the rest of that one was never written"
                ))
            } else {
                Err(e)
            }
        }
        Err(e) => Err(e),
    }
}

fn read_lines(src: &str) -> Result<Journal, String> {
    let mut graph = None;
    let mut inputs: BTreeMap<String, Value> = BTreeMap::new();
    let mut entries = Vec::new();
    for (n, line) in src.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut p = Parser {
            b: line.as_bytes(),
            i: 0,
            depth: 0,
        };
        let obj = p.object().map_err(|e| format!("line {}: {e}", n + 1))?;
        if let Some(version) = obj.get("version") {
            // A version this tool does not read is not a journal it can replay:
            // the entries would be read as if the format had not moved.
            match version {
                Json::Int(v) if *v == VERSION || *v == OLDEST => {}
                Json::Int(v) => {
                    return Err(format!(
                        "line {}: this journal is version {v}, and this tool reads versions {OLDEST} and {VERSION}",
                        n + 1
                    ));
                }
                _ => return Err(format!("line {}: bad `version`", n + 1)),
            }
            if graph.is_some() {
                return Err(format!(
                    "line {}: a journal has one header, and this is a second one",
                    n + 1
                ));
            }
            match obj.get("graph") {
                Some(Json::Str(hex)) => {
                    graph = Some(
                        u64::from_str_radix(hex, 16)
                            .map_err(|_| format!("line {}: bad `graph`", n + 1))?,
                    );
                }
                None => return Err(format!("line {}: header without `graph`", n + 1)),
                Some(_) => return Err(format!("line {}: bad `graph`", n + 1)),
            }
            match obj.get("in") {
                Some(Json::Obj(fields)) => {
                    for (k, v) in fields {
                        inputs.insert(
                            k.clone(),
                            to_value(v)
                                .ok_or_else(|| format!("line {}: bad entry value", n + 1))?,
                        );
                    }
                }
                None => {}
                Some(_) => return Err(format!("line {}: bad `in`", n + 1)),
            }
            continue;
        }
        let seq = match obj.get("seq") {
            Some(Json::Int(i)) if *i >= 0 => *i as usize,
            _ if graph.is_none() => {
                return Err(format!(
                    "line {}: the first line of a journal is its header, and this one does not say `version`",
                    n + 1
                ));
            }
            _ => return Err(format!("line {}: missing `seq`", n + 1)),
        };
        let node = text(&obj, "node", n)?;
        let op = text(&obj, "op", n)?;
        let port = text(&obj, "port", n)?;
        let value = match obj.get("value") {
            Some(j) => to_value(j).ok_or_else(|| format!("line {}: bad value", n + 1))?,
            None => return Err(format!("line {}: missing `value`", n + 1)),
        };
        entries.push(Entry {
            seq,
            node,
            op,
            port,
            value,
        });
    }
    // Entries without a header would be replayed without the fingerprint check,
    // which is the one thing that says the journal belongs to this program. An
    // empty file is not a journal either, but nothing was asked of it.
    if graph.is_none() && !entries.is_empty() {
        return Err(
            "this journal has no header: its first line is an object saying `version` and `graph`"
                .to_string(),
        );
    }
    Ok(Journal {
        graph,
        inputs,
        entries,
    })
}

fn text(obj: &BTreeMap<String, Json>, key: &str, line: usize) -> Result<String, String> {
    match obj.get(key) {
        Some(Json::Str(s)) => Ok(s.clone()),
        _ => Err(format!("line {}: missing `{key}`", line + 1)),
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
