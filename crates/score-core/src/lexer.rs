//! Line-aware lexer: the parser groups tokens by line.

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(i64),
    /// A run of digits that is more than an `i64` holds. The sign in front of
    /// it decides whether the text reads: `-9223372036854775808` is the
    /// smallest integer and its magnitude has no positive twin.
    IntOutOfRange(String),
    Str(String),
    Arrow,
    Branch,
    CondOpen,
    CondClose,
    /// `[*]` in argument position: the default arm of a `match`.
    StarArm,
    /// `[` … `]` around a list written out: `lit(value: [1, 2])`.
    LBracket,
    RBracket,
    Lt,
    Gt,
    Le,
    Ge,
    Pipe,
    /// `|=` tests a sum's variant: `s |= Circle`.
    PipeEq,
    LParen,
    RParen,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Eq,
    EqEq,
    Ne,
    Bang,
    And,
    Or,
    Plus,
    Minus,
    Star,
    Slash,
    At,
    Const,
    Def,
    Input,
}

/// Where the name segment starting at `from` ends: letters, digits and `_`.
/// A dot is not part of a segment; it is the joiner between two of them.
fn segment_end(b: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
        i += 1;
    }
    i
}

/// A token as the reader wrote it, for a message that says what it found.
///
/// `Debug` is for tests and structs: a refusal that reads `got Some(Int(0))` is
/// talking about the program's own types to someone who wrote `0`.
pub fn spelled(tok: Option<&Tok>) -> String {
    let Some(tok) = tok else {
        return "the end of the line".to_string();
    };
    match tok {
        Tok::Ident(n) => format!("`{n}`"),
        Tok::Int(n) => format!("`{n}`"),
        Tok::IntOutOfRange(t) => format!("`{t}`"),
        Tok::Str(s) => format!("the text `{s}`"),
        Tok::Arrow => "`->`".to_string(),
        Tok::Branch => "`-->`".to_string(),
        Tok::CondOpen => "`-[`".to_string(),
        Tok::CondClose => "`]->`".to_string(),
        Tok::StarArm => "`[*]`".to_string(),
        Tok::LBracket => "`[`".to_string(),
        Tok::RBracket => "`]`".to_string(),
        Tok::Lt => "`<`".to_string(),
        Tok::Gt => "`>`".to_string(),
        Tok::Le => "`<=`".to_string(),
        Tok::Ge => "`>=`".to_string(),
        Tok::Pipe => "`|`".to_string(),
        Tok::PipeEq => "`|=`".to_string(),
        Tok::LParen => "`(`".to_string(),
        Tok::RParen => "`)`".to_string(),
        Tok::LBrace => "`{`".to_string(),
        Tok::RBrace => "`}`".to_string(),
        Tok::Comma => "`,`".to_string(),
        Tok::Colon => "`:`".to_string(),
        Tok::Eq => "`=`".to_string(),
        Tok::EqEq => "`==`".to_string(),
        Tok::Ne => "`!=`".to_string(),
        Tok::Bang => "`!`".to_string(),
        Tok::And => "`and`".to_string(),
        Tok::Or => "`or`".to_string(),
        Tok::Plus => "`+`".to_string(),
        Tok::Minus => "`-`".to_string(),
        Tok::Star => "`*`".to_string(),
        Tok::Slash => "`/`".to_string(),
        Tok::At => "`@`".to_string(),
        Tok::Const => "`const`".to_string(),
        Tok::Def => "`def`".to_string(),
        Tok::Input => "`input`".to_string(),
    }
}

pub fn lex(src: &str) -> Result<Vec<(usize, Tok)>, String> {
    let b = src.as_bytes();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut out = Vec::new();

    while i < b.len() {
        // A byte read as a `char` makes every multi-byte sequence look like a
        // Latin-1 letter, which sent non-ASCII text down the identifier arm and
        // out as `bad identifier` with no line. Decode the character.
        let c = if b[i] < 0x80 {
            b[i] as char
        } else {
            std::str::from_utf8(&b[i..])
                .ok()
                .and_then(|s| s.chars().next())
                .ok_or_else(|| format!("line {line}: bad utf-8"))?
        };
        match c {
            '\n' => {
                line += 1;
                i += 1;
            }
            ' ' | '\t' | '\r' => i += 1,
            '#' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            '"' => {
                let start = line;
                i += 1;
                let mut s = String::new();
                loop {
                    if i >= b.len() {
                        return Err(format!("line {start}: unterminated string"));
                    }
                    match b[i] as char {
                        '"' => {
                            i += 1;
                            break;
                        }
                        '\\' => {
                            i += 1;
                            if i >= b.len() {
                                return Err(format!("line {start}: unterminated escape"));
                            }
                            match b[i] as char {
                                'n' => s.push('\n'),
                                't' => s.push('\t'),
                                '\\' => s.push('\\'),
                                '"' => s.push('"'),
                                other => {
                                    return Err(format!("line {start}: unknown escape \\{other}"));
                                }
                            }
                            i += 1;
                        }
                        ch => {
                            if ch.is_ascii() {
                                s.push(ch);
                                i += 1;
                            } else {
                                let rest = std::str::from_utf8(&b[i..])
                                    .map_err(|_| format!("line {start}: bad utf-8"))?;
                                let c = rest.chars().next().expect("non-empty");
                                s.push(c);
                                i += c.len_utf8();
                            }
                        }
                    }
                }
                out.push((start, Tok::Str(s)));
            }
            '0'..='9' => {
                let start = i;
                while i < b.len() && (b[i] as char).is_ascii_digit() {
                    i += 1;
                }
                let text = &src[start..i];
                match text.parse::<i64>() {
                    Ok(n) => out.push((line, Tok::Int(n))),
                    // The digits alone do not fit, and a `-` in front of them
                    // might still make a value: the parser joins the sign.
                    Err(_) => out.push((line, Tok::IntOutOfRange(text.to_string()))),
                }
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                i = segment_end(b, i);
                // A method's name may be namespaced: `rand.int` is one name, so a
                // table can declare `http.*` and a program can write `rand.int`
                // and be answered by it. Only a dot between two name segments
                // joins; anywhere else it is still the mistake the arm below
                // explains, because a dot never means "read a field".
                while i + 1 < b.len()
                    && b[i] == b'.'
                    && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'_')
                {
                    i = segment_end(b, i + 1);
                }
                // The run is ASCII by construction: both ends are one byte.
                let text = &src[start..i];
                let tok = match text {
                    "const" => Tok::Const,
                    "def" => Tok::Def,
                    "input" => Tok::Input,
                    other => Tok::Ident(other.to_string()),
                };
                out.push((line, tok));
            }
            '-' => {
                if src[i..].starts_with("-->") {
                    out.push((line, Tok::Branch));
                    i += 3;
                } else if src[i..].starts_with("->") {
                    out.push((line, Tok::Arrow));
                    i += 2;
                } else if src[i..].starts_with("-[") {
                    out.push((line, Tok::CondOpen));
                    i += 2;
                } else {
                    out.push((line, Tok::Minus));
                    i += 1;
                }
            }
            '[' => {
                // `-[…]->` starts at the `-`; a bare `[*]` is the default arm
                // of a `match`; any other `[` opens a list written out.
                if src[i..].starts_with("[*]") {
                    out.push((line, Tok::StarArm));
                    i += 3;
                } else {
                    out.push((line, Tok::LBracket));
                    i += 1;
                }
            }
            ']' => {
                if src[i..].starts_with("]->") {
                    out.push((line, Tok::CondClose));
                    i += 3;
                } else {
                    out.push((line, Tok::RBracket));
                    i += 1;
                }
            }
            '<' => {
                if src[i..].starts_with("<=") {
                    out.push((line, Tok::Le));
                    i += 2;
                } else {
                    out.push((line, Tok::Lt));
                    i += 1;
                }
            }
            '>' => {
                if src[i..].starts_with(">=") {
                    out.push((line, Tok::Ge));
                    i += 2;
                } else {
                    out.push((line, Tok::Gt));
                    i += 1;
                }
            }
            '|' => {
                if src[i..].starts_with("|=") {
                    out.push((line, Tok::PipeEq));
                    i += 2;
                } else if src[i..].starts_with("||") {
                    out.push((line, Tok::Or));
                    i += 2;
                } else {
                    out.push((line, Tok::Pipe));
                    i += 1;
                }
            }
            '&' => {
                if src[i..].starts_with("&&") {
                    out.push((line, Tok::And));
                    i += 2;
                } else {
                    return Err(format!("line {line}: expected `&&`"));
                }
            }
            '=' => {
                if src[i..].starts_with("==") {
                    out.push((line, Tok::EqEq));
                    i += 2;
                } else {
                    out.push((line, Tok::Eq));
                    i += 1;
                }
            }
            '!' => {
                if src[i..].starts_with("!=") {
                    out.push((line, Tok::Ne));
                    i += 2;
                } else {
                    out.push((line, Tok::Bang));
                    i += 1;
                }
            }
            '(' => {
                out.push((line, Tok::LParen));
                i += 1;
            }
            ')' => {
                out.push((line, Tok::RParen));
                i += 1;
            }
            '{' => {
                out.push((line, Tok::LBrace));
                i += 1;
            }
            '}' => {
                out.push((line, Tok::RBrace));
                i += 1;
            }
            ',' => {
                out.push((line, Tok::Comma));
                i += 1;
            }
            ':' => {
                out.push((line, Tok::Colon));
                i += 1;
            }
            '@' => {
                out.push((line, Tok::At));
                i += 1;
            }
            '+' => {
                out.push((line, Tok::Plus));
                i += 1;
            }
            '*' => {
                out.push((line, Tok::Star));
                i += 1;
            }
            '/' => {
                out.push((line, Tok::Slash));
                i += 1;
            }
            // A dot is the mistake of someone who has read the error messages:
            // those name values by path (`purchase.buyer.name`), while the source
            // reads a field with `get` and a condition names a port bare.
            '.' => {
                return Err(format!(
                    "line {line}: a dot joins two parts of a name (`rand.int`), and never reads a field: read one with `get(r: ..., key: \"...\")`, and a condition names the ports of the node it leaves (`out > 1`)"
                ));
            }
            other if !other.is_ascii() => {
                return Err(format!(
                    "line {line}: `{other}` cannot be part of a name: names are ASCII letters, digits and `_`"
                ));
            }
            other => return Err(format!("line {line}: unexpected character `{other}`")),
        }
    }
    Ok(out)
}
