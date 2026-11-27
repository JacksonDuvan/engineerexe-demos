//! A JSON value model that behaves like Python's `json` module as Flask uses
//! it: `json.loads` (C scanner semantics) and `json.dumps` with
//! `ensure_ascii=True`, optionally `sort_keys=True` and `indent=2`.
//!
//! Strings are kept as UTF-16 code units so that lone surrogates coming from
//! `\udXXX` escapes in a request body survive the round trip, as they do in
//! Python.

use crate::pyfmt::float_repr;

#[derive(Clone, Debug)]
pub enum Json {
    Null,
    Bool(bool),
    /// Normalised decimal text of a Python int.
    Int(String),
    Float(f64),
    Str(Vec<u16>),
    List(Vec<Json>),
    /// Insertion-ordered dict.
    Obj(Vec<(Vec<u16>, Json)>),
}

pub fn u16s(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Json {
    pub fn s(s: &str) -> Json {
        Json::Str(u16s(s))
    }
    pub fn int(i: i128) -> Json {
        Json::Int(i.to_string())
    }
    pub fn obj() -> Json {
        Json::Obj(Vec::new())
    }
    /// dict.__setitem__: replace in place or append.
    pub fn set(&mut self, key: &str, value: Json) {
        self.set_u16(u16s(key), value)
    }
    pub fn set_u16(&mut self, key: Vec<u16>, value: Json) {
        if let Json::Obj(items) = self {
            for item in items.iter_mut() {
                if item.0 == key {
                    item.1 = value;
                    return;
                }
            }
            items.push((key, value));
        }
    }
    pub fn get(&self, key: &str) -> Option<&Json> {
        let k = u16s(key);
        if let Json::Obj(items) = self {
            items.iter().find(|(ik, _)| *ik == k).map(|(_, v)| v)
        } else {
            None
        }
    }
}

/// Iterate code points the way Python sees a str: a valid surrogate pair is
/// one code point, a lone surrogate is its own code point.
fn code_points(s: &[u16]) -> Vec<u32> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let c = s[i] as u32;
        if (0xD800..0xDC00).contains(&c) && i + 1 < s.len() {
            let d = s[i + 1] as u32;
            if (0xDC00..0xE000).contains(&d) {
                out.push(0x10000 + ((c - 0xD800) << 10) + (d - 0xDC00));
                i += 2;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn cmp_py_str(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    code_points(a).cmp(&code_points(b))
}

/// Python's `json.encoder.py_encode_basestring_ascii`.
pub fn encode_str_ascii(s: &[u16], out: &mut String) {
    out.push('"');
    for &u in s {
        match u {
            0x22 => out.push_str("\\\""),
            0x5C => out.push_str("\\\\"),
            0x0A => out.push_str("\\n"),
            0x0D => out.push_str("\\r"),
            0x09 => out.push_str("\\t"),
            0x08 => out.push_str("\\b"),
            0x0C => out.push_str("\\f"),
            0x20..=0x7E => out.push(u as u8 as char),
            _ => out.push_str(&format!("\\u{:04x}", u)),
        }
    }
    out.push('"');
}

pub fn dumps_str(s: &str) -> String {
    let mut out = String::new();
    encode_str_ascii(&u16s(s), &mut out);
    out
}

fn float_json(f: f64) -> String {
    if f.is_nan() {
        "NaN".into()
    } else if f.is_infinite() {
        if f > 0.0 { "Infinity".into() } else { "-Infinity".into() }
    } else {
        float_repr(f)
    }
}

/// `json.dumps(value, sort_keys=sort, indent=indent)`; with `indent=None`
/// the separators are `", "` and `": "`.
pub fn dumps(value: &Json, sort: bool, indent: Option<usize>) -> String {
    let mut out = String::new();
    write_value(value, sort, indent, 0, &mut out);
    out
}

fn newline_indent(indent: usize, level: usize, out: &mut String) {
    out.push('\n');
    for _ in 0..indent * level {
        out.push(' ');
    }
}

fn write_value(v: &Json, sort: bool, indent: Option<usize>, level: usize, out: &mut String) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(s) => out.push_str(s),
        Json::Float(f) => out.push_str(&float_json(*f)),
        Json::Str(s) => encode_str_ascii(s, out),
        Json::List(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    if indent.is_none() {
                        out.push(' ');
                    }
                }
                if let Some(n) = indent {
                    newline_indent(n, level + 1, out);
                }
                write_value(item, sort, indent, level + 1, out);
            }
            if let Some(n) = indent {
                newline_indent(n, level, out);
            }
            out.push(']');
        }
        Json::Obj(items) => {
            if items.is_empty() {
                out.push_str("{}");
                return;
            }
            let mut refs: Vec<&(Vec<u16>, Json)> = items.iter().collect();
            if sort {
                refs.sort_by(|a, b| cmp_py_str(&a.0, &b.0));
            }
            out.push('{');
            for (i, (k, item)) in refs.iter().map(|p| (&p.0, &p.1)).enumerate() {
                if i > 0 {
                    out.push(',');
                    if indent.is_none() {
                        out.push(' ');
                    }
                }
                if let Some(n) = indent {
                    newline_indent(n, level + 1, out);
                }
                encode_str_ascii(k, out);
                out.push_str(": ");
                write_value(item, sort, indent, level + 1, out);
            }
            if let Some(n) = indent {
                newline_indent(n, level, out);
            }
            out.push('}');
        }
    }
}

/// Why `json.loads` failed: a `ValueError` (which httpbin turns into
/// `json: null`) or a `RecursionError` (which Flask turns into a 500).
#[derive(Debug, PartialEq)]
pub enum LoadError {
    Value,
    Recursion,
}

/// Deepest nesting `json.loads` handles before RecursionError inside a
/// Flask request (measured against the original, see PORT_NOTES.md).
pub const MAX_DEPTH: usize = 9986;

/// Deepest container nesting `jsonify` (indent=2, the pure-Python encoder)
/// writes before RecursionError (measured against the original).
pub const MAX_DUMP_DEPTH: usize = 970;

pub fn depth(v: &Json) -> usize {
    match v {
        Json::List(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        Json::Obj(items) => 1 + items.iter().map(|(_, v)| depth(v)).max().unwrap_or(0),
        _ => 0,
    }
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
}

/// `json.loads(text)` for an already UTF-8 decoded `text`.
pub fn loads(text: &str) -> Result<Json, LoadError> {
    let chars: Vec<char> = text.chars().collect();
    let mut p = Parser { s: &chars, i: 0 };
    p.ws();
    let v = p.value(0)?;
    p.ws();
    if p.i != chars.len() {
        return Err(LoadError::Value);
    }
    Ok(v)
}

impl<'a> Parser<'a> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], ' ' | '\t' | '\n' | '\r') {
            self.i += 1;
        }
    }
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn starts(&self, lit: &str) -> bool {
        let mut j = self.i;
        for c in lit.chars() {
            if self.s.get(j) != Some(&c) {
                return false;
            }
            j += 1;
        }
        true
    }
    fn value(&mut self, depth: usize) -> Result<Json, LoadError> {
        let c = self.peek().ok_or(LoadError::Value)?;
        match c {
            '"' => {
                self.i += 1;
                Ok(Json::Str(self.string()?))
            }
            '{' => {
                if depth + 1 > MAX_DEPTH {
                    return Err(LoadError::Recursion);
                }
                self.i += 1;
                self.object(depth + 1)
            }
            '[' => {
                if depth + 1 > MAX_DEPTH {
                    return Err(LoadError::Recursion);
                }
                self.i += 1;
                self.array(depth + 1)
            }
            'n' if self.starts("null") => {
                self.i += 4;
                Ok(Json::Null)
            }
            't' if self.starts("true") => {
                self.i += 4;
                Ok(Json::Bool(true))
            }
            'f' if self.starts("false") => {
                self.i += 5;
                Ok(Json::Bool(false))
            }
            'N' if self.starts("NaN") => {
                self.i += 3;
                Ok(Json::Float(f64::NAN))
            }
            'I' if self.starts("Infinity") => {
                self.i += 8;
                Ok(Json::Float(f64::INFINITY))
            }
            '-' if self.starts("-Infinity") => {
                self.i += 9;
                Ok(Json::Float(f64::NEG_INFINITY))
            }
            '-' | '0'..='9' => self.number(),
            _ => Err(LoadError::Value),
        }
    }
    fn number(&mut self) -> Result<Json, LoadError> {
        let start = self.i;
        if self.peek() == Some('-') {
            self.i += 1;
        }
        match self.peek() {
            Some('0') => self.i += 1,
            Some('1'..='9') => {
                while matches!(self.peek(), Some('0'..='9')) {
                    self.i += 1;
                }
            }
            _ => return Err(LoadError::Value),
        }
        let mut is_float = false;
        if self.peek() == Some('.') && matches!(self.s.get(self.i + 1), Some('0'..='9')) {
            is_float = true;
            self.i += 1;
            while matches!(self.peek(), Some('0'..='9')) {
                self.i += 1;
            }
        }
        if matches!(self.peek(), Some('e') | Some('E')) {
            let save = self.i;
            self.i += 1;
            if matches!(self.peek(), Some('+') | Some('-')) {
                self.i += 1;
            }
            if matches!(self.peek(), Some('0'..='9')) {
                is_float = true;
                while matches!(self.peek(), Some('0'..='9')) {
                    self.i += 1;
                }
            } else {
                self.i = save;
            }
        }
        let text: String = self.s[start..self.i].iter().collect();
        if is_float {
            Ok(Json::Float(text.parse::<f64>().map_err(|_| LoadError::Value)?))
        } else {
            let neg = text.starts_with('-');
            let digits = text.trim_start_matches('-');
            // int() refuses more than 4300 digits (sys.int_info.str_digits_check_threshold)
            if digits.len() > 4300 {
                return Err(LoadError::Value);
            }
            if digits == "0" {
                Ok(Json::Int("0".into()))
            } else if neg {
                Ok(Json::Int(format!("-{}", digits)))
            } else {
                Ok(Json::Int(digits.to_string()))
            }
        }
    }
    fn hex4(&mut self) -> Result<u16, LoadError> {
        if self.i + 4 > self.s.len() {
            return Err(LoadError::Value);
        }
        let mut v: u16 = 0;
        for k in 0..4 {
            let d = self.s[self.i + k].to_digit(16).ok_or(LoadError::Value)?;
            v = v * 16 + d as u16;
        }
        self.i += 4;
        Ok(v)
    }
    fn string(&mut self) -> Result<Vec<u16>, LoadError> {
        let mut out: Vec<u16> = Vec::new();
        loop {
            let c = self.peek().ok_or(LoadError::Value)?;
            self.i += 1;
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let e = self.peek().ok_or(LoadError::Value)?;
                    self.i += 1;
                    match e {
                        '"' => out.push(0x22),
                        '\\' => out.push(0x5C),
                        '/' => out.push(0x2F),
                        'b' => out.push(0x08),
                        'f' => out.push(0x0C),
                        'n' => out.push(0x0A),
                        'r' => out.push(0x0D),
                        't' => out.push(0x09),
                        'u' => {
                            let u = self.hex4()?;
                            if (0xD800..0xDC00).contains(&u)
                                && self.peek() == Some('\\')
                                && self.s.get(self.i + 1) == Some(&'u')
                            {
                                let save = self.i;
                                self.i += 2;
                                match self.hex4() {
                                    Ok(u2) if (0xDC00..0xE000).contains(&u2) => {
                                        out.push(u);
                                        out.push(u2);
                                    }
                                    Ok(_) => {
                                        self.i = save;
                                        out.push(u);
                                    }
                                    Err(e) => return Err(e),
                                }
                            } else {
                                out.push(u);
                            }
                        }
                        _ => return Err(LoadError::Value),
                    }
                }
                c if (c as u32) < 0x20 => return Err(LoadError::Value),
                c => {
                    let mut buf = [0u16; 2];
                    out.extend_from_slice(c.encode_utf16(&mut buf));
                }
            }
        }
    }
    fn object(&mut self, depth: usize) -> Result<Json, LoadError> {
        let mut obj = Json::obj();
        self.ws();
        if self.peek() == Some('}') {
            self.i += 1;
            return Ok(obj);
        }
        loop {
            if self.peek() != Some('"') {
                return Err(LoadError::Value);
            }
            self.i += 1;
            let key = self.string()?;
            self.ws();
            if self.peek() != Some(':') {
                return Err(LoadError::Value);
            }
            self.i += 1;
            self.ws();
            let v = self.value(depth)?;
            obj.set_u16(key, v);
            self.ws();
            match self.peek() {
                Some('}') => {
                    self.i += 1;
                    return Ok(obj);
                }
                Some(',') => {
                    self.i += 1;
                    self.ws();
                }
                _ => return Err(LoadError::Value),
            }
        }
    }
    fn array(&mut self, depth: usize) -> Result<Json, LoadError> {
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(']') {
            self.i += 1;
            return Ok(Json::List(items));
        }
        loop {
            items.push(self.value(depth)?);
            self.ws();
            match self.peek() {
                Some(']') => {
                    self.i += 1;
                    return Ok(Json::List(items));
                }
                Some(',') => {
                    self.i += 1;
                    self.ws();
                }
                _ => return Err(LoadError::Value),
            }
        }
    }
}
