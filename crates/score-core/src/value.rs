//! Values and the small type algebra for the first slice: Int / Text / Bool / Unit.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Text(String),
    Bool(bool),
    Unit,
    List(Vec<Value>),
    Record(BTreeMap<String, Value>),
    /// A tagged value: the variant name is the identity, the fields its payload.
    Variant {
        tag: String,
        fields: BTreeMap<String, Value>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Int,
    Text,
    Bool,
    Unit,
    /// A list together with what it holds; `List<Any>` is an unknown element.
    List(Box<Ty>),
    Record,
    /// A value whose shape is known only when it arrives: what a record built
    /// at run time hands out of `get`, and what a method the graph does not
    /// describe carries. It is a type, not a shrug — a port that wants an
    /// `Int` still says so, and the run answers `Dyn` where it must.
    Dyn,
    /// A type the program declared with `enum` or `struct`.
    Named(String),
    /// A type a def leaves open: `def head<T>(xs: List<T>) -> (out: T)`. It is
    /// bound at the call site from the arguments — one node, local — and a
    /// variable no argument binds is the dynamic type. It is not inference: the
    /// answer for a node is still a lookup, of what its def promises under the
    /// types it was handed.
    Var(String),
    /// An unnamed sum: a port that takes either of these. The tag is the
    /// value's own kind, not a name the program writes, so this is not a way
    /// to declare a sum — `enum` is. It exists so one operator can answer for
    /// several shapes instead of every shape getting its own name (`len` of a
    /// text and `count` of a list are one question).
    Union(Vec<Ty>),
}

impl Ty {
    /// A union in canonical order, so the same set written two ways is one
    /// type; a single member is not a union at all.
    pub fn union(members: Vec<Ty>) -> Ty {
        let mut members = members;
        members.sort_by_key(|t| t.name());
        members.dedup();
        if members.len() == 1 {
            members.pop().expect("one member")
        } else {
            Ty::Union(members)
        }
    }

    pub fn name(&self) -> String {
        match self {
            Ty::Int => "Int".to_string(),
            Ty::Text => "Text".to_string(),
            Ty::Bool => "Bool".to_string(),
            Ty::Unit => "Unit".to_string(),
            Ty::List(t) => format!("List<{}>", t.name()),
            Ty::Record => "Record".to_string(),
            Ty::Dyn => "Dyn".to_string(),
            Ty::Named(n) => n.clone(),
            Ty::Var(name) => name.clone(),
            Ty::Union(ts) => ts.iter().map(|t| t.name()).collect::<Vec<_>>().join(" | "),
        }
    }
}

pub fn type_of(v: &Value) -> Ty {
    match v {
        Value::Int(_) => Ty::Int,
        Value::Text(_) => Ty::Text,
        Value::Bool(_) => Ty::Bool,
        Value::Unit => Ty::Unit,
        // A list knows what is in it, so `[1, 2]` is a `List<Int>` and not a
        // `List<Any>`: a port that wants texts can then refuse it while the
        // program is read. An empty list says nothing, which is what `Dyn` is.
        Value::List(items) => Ty::List(Box::new(match items.split_first() {
            None => Ty::Dyn,
            Some((first, rest)) => {
                let mut members = vec![type_of(first)];
                for v in rest {
                    members.push(type_of(v));
                }
                Ty::union(members)
            }
        })),
        Value::Record(_) => Ty::Record,
        Value::Variant { .. } => Ty::Dyn,
    }
}

pub fn accepts(declared: &Ty, actual: &Ty) -> bool {
    if declared == actual {
        return true;
    }
    match (declared, actual) {
        // A value whose shape arrives at run time is not refused by a port:
        // nothing static can say what is in it. The check is left to the run,
        // which names the node, the line, and what it actually found. A record
        // is not this: a record is an object, and an object is not an Int.
        (Ty::Dyn, _) | (_, Ty::Dyn) => true,
        // A union takes what any of its members takes; a union arriving where
        // one type is wanted is refused unless that type takes every member.
        // Nothing here narrows: only `cat` narrows, and it does so in the
        // checker because both of its sides have to agree.
        (Ty::Union(members), _) => members.iter().any(|m| accepts(m, actual)),
        (_, Ty::Union(members)) => members.iter().all(|m| accepts(declared, m)),
        // A type a def left open takes whatever the call site bound it to;
        // `bind_vars` is where a def's promise meets its arguments, and a
        // variable nothing binds is `Dyn` by the time it is checked here.
        (Ty::Var(_), _) | (_, Ty::Var(_)) => true,
        (Ty::List(d), Ty::List(a)) => accepts(d, a),
        _ => declared == actual,
    }
}

impl Value {
    /// The wire form used by the run journal: one JSON value, no schema.
    pub fn to_json(&self) -> String {
        match self {
            Value::Int(i) => i.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Text(s) => json_string(s),
            Value::Unit => "null".to_string(),
            Value::List(items) => {
                let mut out = String::from("[");
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&v.to_json());
                }
                out.push(']');
                out
            }
            Value::Record(fields) => {
                let mut out = String::from("{");
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&json_string(k));
                    out.push(':');
                    out.push_str(&v.to_json());
                }
                out.push('}');
                out
            }
            Value::Variant { tag, fields } => {
                let mut inner = String::from("{");
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        inner.push(',');
                    }
                    inner.push_str(&json_string(k));
                    inner.push(':');
                    inner.push_str(&v.to_json());
                }
                inner.push('}');
                format!("{{\"variant\":{},\"fields\":{inner}}}", json_string(tag))
            }
        }
    }
}

pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Read a value out of JSON text.
///
/// This is the door a host that is not Rust uses: it builds the request as JSON,
/// gets a value back as JSON, and never has to know score's representation. The
/// reading is strict on purpose — a shape the language has no value for is
/// refused by name, not rounded into one:
///
/// - a float is refused: score has integers only, and `1.5` becoming `1` would
///   be the reader inventing an answer;
/// - a JSON object is a `Record`, because a bound step's fields are named, not
///   tagged (a tagged value is written `{"variant": …, "fields": …}` and read
///   back as a `Variant`);
/// - trailing text after the value is an error, not ignored.
pub fn from_json(text: &str) -> Result<Value, String> {
    let mut p = Json {
        s: text.as_bytes(),
        i: 0,
        text,
    };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("json: trailing text at byte {}", p.i));
    }
    Ok(v)
}

struct Json<'a> {
    s: &'a [u8],
    i: usize,
    text: &'a str,
}

impl Json<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        match self.s.get(self.i) {
            Some(b'n') => self.literal("null", Value::Unit),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'"') => Ok(Value::Text(self.string()?)),
            Some(b'[') => self.list(),
            Some(b'{') => self.object(),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(c) => Err(format!(
                "json: expected a value at byte {}, found `{}`",
                self.i, *c as char
            )),
            None => Err("json: nothing to read".to_string()),
        }
    }

    fn literal(&mut self, word: &str, v: Value) -> Result<Value, String> {
        if self.text[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(v)
        } else {
            Err(format!("json: expected `{word}` at byte {}", self.i))
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.i;
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        let digits = self.i;
        while matches!(self.s.get(self.i), Some(b'0'..=b'9')) {
            self.i += 1;
        }
        if self.i == digits {
            return Err(format!("json: expected a number at byte {start}"));
        }
        if matches!(self.s.get(self.i), Some(b'.' | b'e' | b'E')) {
            let written: String = self.text[start..]
                .chars()
                .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '.' | 'e' | 'E' | '+'))
                .collect();
            return Err(format!(
                "json: `{written}` is not an integer, and score has integers only"
            ));
        }
        self.text[start..self.i]
            .parse::<i64>()
            .map(Value::Int)
            .map_err(|e| {
                format!(
                    "json: `{}` is not a 64-bit integer: {e}",
                    &self.text[start..self.i]
                )
            })
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // the opening quote
        let mut out = String::new();
        loop {
            match self.s.get(self.i) {
                None => return Err("json: a string is not closed".to_string()),
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.i += 1;
                    let esc = self
                        .s
                        .get(self.i)
                        .copied()
                        .ok_or_else(|| "json: a string ends in a backslash".to_string())?;
                    self.i += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            // A surrogate pair is two escapes, and a lone
                            // surrogate is not a character at all.
                            if (0xD800..0xDC00).contains(&hi) {
                                if !self.text[self.i..].starts_with("\\u") {
                                    return Err(
                                        "json: a high surrogate with no low one".to_string()
                                    );
                                }
                                self.i += 2;
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return Err("json: a high surrogate followed by a non-low one"
                                        .to_string());
                                }
                                let c = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                                out.push(
                                    char::from_u32(c)
                                        .ok_or_else(|| "json: not a character".to_string())?,
                                );
                            } else {
                                out.push(
                                    char::from_u32(hi)
                                        .ok_or_else(|| "json: not a character".to_string())?,
                                );
                            }
                        }
                        c => {
                            return Err(format!("json: `\\{}` is not an escape", c as char));
                        }
                    }
                }
                Some(_) => {
                    let rest = &self.text[self.i..];
                    let c = rest.chars().next().expect("one char");
                    self.i += c.len_utf8();
                    out.push(c);
                }
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let four = self
            .s
            .get(self.i..self.i + 4)
            .ok_or_else(|| "json: `\\u` needs four hex digits".to_string())?;
        let s = std::str::from_utf8(four).map_err(|_| "json: bad escape".to_string())?;
        let v = u32::from_str_radix(s, 16)
            .map_err(|_| format!("json: `{s}` is not four hex digits"))?;
        self.i += 4;
        Ok(v)
    }

    fn list(&mut self) -> Result<Value, String> {
        self.i += 1;
        let mut items = Vec::new();
        self.ws();
        if self.s.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(Value::List(items));
        }
        loop {
            self.ws();
            items.push(self.value()?);
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Value::List(items));
                }
                _ => return Err(format!("json: a list ends at byte {} without `]`", self.i)),
            }
        }
    }

    fn object(&mut self) -> Result<Value, String> {
        self.i += 1;
        let mut fields: BTreeMap<String, Value> = BTreeMap::new();
        self.ws();
        if self.s.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(Value::Record(fields));
        }
        loop {
            self.ws();
            if self.s.get(self.i) != Some(&b'"') {
                return Err(format!("json: expected a field name at byte {}", self.i));
            }
            let k = self.string()?;
            self.ws();
            if self.s.get(self.i) != Some(&b':') {
                return Err(format!("json: expected `:` after `{k}`"));
            }
            self.i += 1;
            self.ws();
            fields.insert(k, self.value()?);
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    // A tagged value comes back the way it went out: the two
                    // keys `to_json` writes for a variant are the two keys read.
                    let tagged = match (fields.get("variant"), fields.get("fields")) {
                        (Some(Value::Text(tag)), Some(Value::Record(f))) => Some(Value::Variant {
                            tag: tag.clone(),
                            fields: f.clone(),
                        }),
                        _ => None,
                    };
                    return Ok(tagged.unwrap_or(Value::Record(fields)));
                }
                _ => {
                    return Err(format!(
                        "json: an object ends at byte {} without `}}`",
                        self.i
                    ));
                }
            }
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(i) => write!(f, "{i}"),
            Value::Text(s) => write!(f, "{s}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Unit => write!(f, "unit"),
            Value::List(items) => {
                write!(f, "[")?;
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{v}")?;
                }
                write!(f, "]")
            }
            Value::Record(fields) => {
                write!(f, "{{")?;
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{k}: {v}")?;
                }
                write!(f, "}}")
            }
            Value::Variant { tag, fields } => {
                write!(f, "{tag}")?;
                if !fields.is_empty() {
                    write!(f, " {{")?;
                    for (i, (k, v)) in fields.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{k}: {v}")?;
                    }
                    write!(f, "}}")?;
                }
                Ok(())
            }
        }
    }
}
