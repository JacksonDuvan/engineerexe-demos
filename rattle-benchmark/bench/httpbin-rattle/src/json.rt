//! A JSON value, and the parser and the two layouts of Python's `json` module.

use crate::text::{Integer, float_repr, hex_value};

/// Text is UTF-8, but may also hold lone surrogates in three bytes, which Python's strings can.
#[derive(Clone)]
pub enum Json {
    Null,
    Bool(bool),
    /// A number, already spelled as Python prints it.
    Number(String),
    Text(Vec<u8>),
    List(Vec<Json>),
    Object(Vec<(Vec<u8>, Json)>),
}

/// Python gives up on deeper values with a `RecursionError`.
const DEPTH_LIMIT: usize = 960;

pub enum ParseError {
    Invalid,
    TooDeep,
}

pub fn text(value: &str) -> Json {
    Json::Text(value.as_bytes().to_vec())
}

pub fn object(fields: Vec<(&str, Json)>) -> Json {
    Json::Object(fields.into_iter().map(|(key, value)| (key.as_bytes().to_vec(), value)).collect())
}

/// `{"key": "value"}`, and a list for a key that has several values.
pub fn grouped(groups: &[(String, Vec<String>)]) -> Json {
    Json::Object(
        groups
            .iter()
            .map(|(key, values)| {
                let value = match values.as_slice() {
                    [only] => text(only),
                    many => Json::List(many.iter().map(|value| text(value)).collect()),
                };
                (key.as_bytes().to_vec(), value)
            })
            .collect(),
    )
}

impl Json {
    /// `json.dumps(self, indent=2, sort_keys=True)`, as Flask's `jsonify` is set up here.
    pub fn pretty(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(512);
        self.write_indented(&mut out, 0, true);
        out
    }

    /// `json.dumps(self, indent=2)`.
    pub fn pretty_unsorted(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_indented(&mut out, 0, false);
        out
    }

    /// `json.dumps(self)`.
    pub fn write_line(&self, out: &mut Vec<u8>) {
        match self {
            Json::List(items) => {
                out.push(b'[');
                for (at, item) in items.iter().enumerate() {
                    if at > 0 {
                        out.extend_from_slice(b", ");
                    }
                    item.write_line(out);
                }
                out.push(b']');
            }
            Json::Object(fields) => {
                out.push(b'{');
                for (at, (key, value)) in fields.iter().enumerate() {
                    if at > 0 {
                        out.extend_from_slice(b", ");
                    }
                    write_text(key, out);
                    out.extend_from_slice(b": ");
                    value.write_line(out);
                }
                out.push(b'}');
            }
            other => other.write_scalar(out),
        }
    }

    fn write_scalar(&self, out: &mut Vec<u8>) {
        match self {
            Json::Null => out.extend_from_slice(b"null"),
            Json::Bool(true) => out.extend_from_slice(b"true"),
            Json::Bool(false) => out.extend_from_slice(b"false"),
            Json::Number(digits) => out.extend_from_slice(digits.as_bytes()),
            Json::Text(value) => write_text(value, out),
            Json::List(_) | Json::Object(_) => {}
        }
    }

    fn write_indented(&self, out: &mut Vec<u8>, level: usize, is_sorted: bool) {
        match self {
            Json::List(items) if items.is_empty() => out.extend_from_slice(b"[]"),
            Json::Object(fields) if fields.is_empty() => out.extend_from_slice(b"{}"),
            Json::List(items) => {
                out.push(b'[');
                for (at, item) in items.iter().enumerate() {
                    if at > 0 {
                        out.push(b',');
                    }
                    new_line(out, level + 1);
                    item.write_indented(out, level + 1, is_sorted);
                }
                new_line(out, level);
                out.push(b']');
            }
            Json::Object(fields) => {
                let mut order: Vec<&(Vec<u8>, Json)> = fields.iter().collect();
                if is_sorted {
                    // UTF-8 sorts by bytes as it does by characters.
                    order.sort_by(|a, b| a.0.cmp(&b.0));
                }
                out.push(b'{');
                for (at, field) in order.into_iter().enumerate() {
                    if at > 0 {
                        out.push(b',');
                    }
                    new_line(out, level + 1);
                    write_text(&field.0, out);
                    out.extend_from_slice(b": ");
                    field.1.write_indented(out, level + 1, is_sorted);
                }
                new_line(out, level);
                out.push(b'}');
            }
            other => other.write_scalar(out),
        }
    }
}

fn new_line(out: &mut Vec<u8>, level: usize) {
    out.push(b'\n');
    for _ in 0..level {
        out.extend_from_slice(b"  ");
    }
}

fn push_escape(out: &mut Vec<u8>, unit: u32) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    out.extend_from_slice(b"\\u");
    for shift in [12, 8, 4, 0] {
        out.push(DIGITS[(unit >> shift & 15) as usize]);
    }
}

/// A string in quotes, with everything outside ASCII escaped.
pub fn write_text(value: &[u8], out: &mut Vec<u8>) {
    out.push(b'"');
    let mut at = 0;
    while at < value.len() {
        let byte = value[at];
        if byte < 128 {
            match byte {
                b'"' => out.extend_from_slice(b"\\\""),
                b'\\' => out.extend_from_slice(b"\\\\"),
                b'\n' => out.extend_from_slice(b"\\n"),
                b'\r' => out.extend_from_slice(b"\\r"),
                b'\t' => out.extend_from_slice(b"\\t"),
                0x08 => out.extend_from_slice(b"\\b"),
                0x0c => out.extend_from_slice(b"\\f"),
                0..=0x1f | 0x7f => push_escape(out, byte as u32),
                _ => out.push(byte),
            }
            at += 1;
            continue;
        }
        let (len, first) = match byte {
            0xf0..=0xff => (4, byte as u32 & 7),
            0xe0..=0xef => (3, byte as u32 & 15),
            _ => (2, byte as u32 & 31),
        };
        let mut code = first;
        for next in 1..len {
            code = code << 6 | *value.get(at + next).unwrap_or(&0) as u32 & 63;
        }
        if code >= 0x10000 {
            push_escape(out, 0xd800 + ((code - 0x10000) >> 10));
            push_escape(out, 0xdc00 + (code & 0x3ff));
        } else {
            push_escape(out, code);
        }
        at += len;
    }
    out.push(b'"');
}

/// `json.dumps(value)` of a string, as text.
pub fn quoted(value: &str) -> String {
    let mut out = Vec::new();
    write_text(value.as_bytes(), &mut out);
    String::from_utf8_lossy(&out).to_string()
}

/// `json.loads`.
pub fn parse(text: &str) -> Result<Json, ParseError> {
    let mut parser = Parser { bytes: text.as_bytes(), at: 0 };
    parser.skip_blanks();
    let value = parser.value(0)?;
    parser.skip_blanks();
    if parser.at < parser.bytes.len() { Err(ParseError::Invalid) } else { Ok(value) }
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Parser<'a> {
    fn skip_blanks(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.at) {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn eat(&mut self, word: &str) -> bool {
        let is_next = self.bytes[self.at..].starts_with(word.as_bytes());
        if is_next {
            self.at += word.len();
        }
        is_next
    }

    fn value(&mut self, depth: usize) -> Result<Json, ParseError> {
        if depth > DEPTH_LIMIT {
            return Err(ParseError::TooDeep);
        }
        match self.peek() {
            Some(b'"') => Ok(Json::Text(self.string()?)),
            Some(b'{') => self.object(depth),
            Some(b'[') => self.list(depth),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => {
                let words = [
                    ("null", Json::Null),
                    ("true", Json::Bool(true)),
                    ("false", Json::Bool(false)),
                    ("NaN", Json::Number("NaN".to_string())),
                    ("Infinity", Json::Number("Infinity".to_string())),
                ];
                for (word, value) in words {
                    if self.eat(word) {
                        return Ok(value);
                    }
                }
                Err(ParseError::Invalid)
            }
        }
    }

    fn number(&mut self) -> Result<Json, ParseError> {
        if self.eat("-Infinity") {
            return Ok(Json::Number("-Infinity".to_string()));
        }
        let start = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        if self.peek() == Some(b'0') {
            self.at += 1;
        } else if self.skip_digits() == 0 {
            return Err(ParseError::Invalid);
        }
        let integer_end = self.at;
        if self.peek() == Some(b'.') {
            self.at += 1;
            if self.skip_digits() == 0 {
                self.at = integer_end;
            }
        }
        let fraction_end = self.at;
        if let Some(b'e' | b'E') = self.peek() {
            self.at += 1;
            if let Some(b'+' | b'-') = self.peek() {
                self.at += 1;
            }
            if self.skip_digits() == 0 {
                self.at = fraction_end;
            }
        }
        let spelled = String::from_utf8_lossy(&self.bytes[start..self.at]).to_string();
        if self.at == integer_end {
            // Python refuses to read integers of more than 4300 digits.
            if spelled.trim_start_matches('-').len() > 4300 {
                return Err(ParseError::Invalid);
            }
            let integer = Integer::parse(&spelled).ok_or(ParseError::Invalid)?;
            return Ok(Json::Number(integer.to_string()));
        }
        let value: f64 = spelled.parse().map_err(|_| ParseError::Invalid)?;
        Ok(Json::Number(float_repr(value)))
    }

    fn skip_digits(&mut self) -> usize {
        let start = self.at;
        while let Some(b'0'..=b'9') = self.peek() {
            self.at += 1;
        }
        self.at - start
    }

    fn list(&mut self, depth: usize) -> Result<Json, ParseError> {
        self.at += 1;
        let mut items = Vec::new();
        self.skip_blanks();
        if self.eat("]") {
            return Ok(Json::List(items));
        }
        loop {
            self.skip_blanks();
            items.push(self.value(depth + 1)?);
            self.skip_blanks();
            if self.eat("]") {
                return Ok(Json::List(items));
            }
            if !self.eat(",") {
                return Err(ParseError::Invalid);
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, ParseError> {
        self.at += 1;
        let mut fields: Vec<(Vec<u8>, Json)> = Vec::new();
        self.skip_blanks();
        if self.eat("}") {
            return Ok(Json::Object(fields));
        }
        loop {
            self.skip_blanks();
            if self.peek() != Some(b'"') {
                return Err(ParseError::Invalid);
            }
            let key = self.string()?;
            self.skip_blanks();
            if !self.eat(":") {
                return Err(ParseError::Invalid);
            }
            self.skip_blanks();
            let value = self.value(depth + 1)?;
            fields.push((key, value));
            self.skip_blanks();
            if self.eat("}") {
                return Ok(Json::Object(keep_last(fields)));
            }
            if !self.eat(",") {
                return Err(ParseError::Invalid);
            }
        }
    }

    fn unit(&mut self) -> Result<u32, ParseError> {
        let digits = self.bytes.get(self.at..self.at + 4).ok_or(ParseError::Invalid)?;
        let mut unit = 0;
        for &digit in digits {
            unit = unit << 4 | hex_value(digit).ok_or(ParseError::Invalid)? as u32;
        }
        self.at += 4;
        Ok(unit)
    }

    fn string(&mut self) -> Result<Vec<u8>, ParseError> {
        self.at += 1;
        let mut out = Vec::new();
        loop {
            let start = self.at;
            while let Some(0x20..=0x21 | 0x23..=0x5b | 0x5d..=0xff) = self.peek() {
                self.at += 1;
            }
            out.extend_from_slice(&self.bytes[start..self.at]);
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => {}
                _ => return Err(ParseError::Invalid),
            }
            let kind = *self.bytes.get(self.at + 1).ok_or(ParseError::Invalid)?;
            self.at += 2;
            match kind {
                b'"' | b'\\' | b'/' => out.push(kind),
                b'b' => out.push(8),
                b'f' => out.push(12),
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'u' => {
                    let mut code = self.unit()?;
                    if (0xd800..0xdc00).contains(&code) && self.bytes[self.at..].starts_with(b"\\u") {
                        let back = self.at;
                        self.at += 2;
                        let low = self.unit()?;
                        if (0xdc00..0xe000).contains(&low) {
                            code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                        } else {
                            self.at = back;
                        }
                    }
                    push_code(&mut out, code);
                }
                _ => return Err(ParseError::Invalid),
            }
        }
    }
}

/// A repeated key keeps its last value.
fn keep_last(fields: Vec<(Vec<u8>, Json)>) -> Vec<(Vec<u8>, Json)> {
    let mut order: Vec<usize> = (0..fields.len()).collect();
    order.sort_by(|&a, &b| fields[a].0.cmp(&fields[b].0).then(a.cmp(&b)));
    let mut is_kept = vec![true; fields.len()];
    for pair in order.windows(2) {
        if fields[pair[0]].0 == fields[pair[1]].0 {
            is_kept[pair[0]] = false;
        }
    }
    fields.into_iter().zip(is_kept).filter(|(_, kept)| *kept).map(|(field, _)| field).collect()
}

fn push_code(out: &mut Vec<u8>, code: u32) {
    let tail = |shift: u32| (0x80 | code >> shift & 63) as u8;
    if code < 0x80 {
        out.push(code as u8);
    } else if code < 0x800 {
        out.extend_from_slice(&[(0xc0 | code >> 6) as u8, tail(0)]);
    } else if code < 0x10000 {
        out.extend_from_slice(&[(0xe0 | code >> 12) as u8, tail(6), tail(0)]);
    } else {
        out.extend_from_slice(&[(0xf0 | code >> 18) as u8, tail(12), tail(6), tail(0)]);
    }
}
