//! Query strings, form bodies and headers with parameters, as Werkzeug reads them.

use crate::response::HttpError;
use crate::text::{
    from_latin1, partition, trim_blanks, unquote, unquote_bytes,
};
use std::collections::HashMap;

/// Werkzeug's `MultiDict`: each key once, in the order they came, with all its values.
#[derive(Default)]
pub struct MultiMap {
    pub groups: Vec<(String, Vec<String>)>,
}

impl MultiMap {
    pub fn new(pairs: Vec<(String, String)>) -> MultiMap {
        let mut places: HashMap<String, usize> = HashMap::new();
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for (key, value) in pairs {
            match places.get(&key) {
                Some(&place) => groups[place].1.push(value),
                None => {
                    places.insert(key.clone(), groups.len());
                    groups.push((key, vec![value]));
                }
            }
        }
        MultiMap { groups }
    }

    pub fn get_all(&self, key: &str) -> &[String] {
        self.groups.iter().find(|(name, _)| name == key).map_or(&[], |(_, values)| values.as_slice())
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.get_all(key).first().map(|value| value.as_str())
    }

    /// The first key that is this one in any case.
    pub fn get_any_case(&self, key: &str) -> Option<&str> {
        self.items().find(|(name, _)| name.to_lowercase() == key).map(|(_, value)| value)
    }

    /// Each key with its first value.
    pub fn items(&self) -> impl Iterator<Item = (&str, &str)> {
        self.groups.iter().filter_map(|(key, values)| Some((key.as_str(), values.first()?.as_str())))
    }

    pub fn all_items(&self) -> impl Iterator<Item = (&str, &str)> {
        self.groups
            .iter()
            .flat_map(|(key, values)| values.iter().map(move |value| (key.as_str(), value.as_str())))
    }
}

/// `parse_qsl(text, keep_blank_values=True)`.
pub fn parse_query(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|field| !field.is_empty())
        .map(|field| {
            let (key, _, value) = partition(field, '=');
            (unquote(&key.replace('+', " ")), unquote(&value.replace('+', " ")))
        })
        .collect()
}

pub fn is_token_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// Takes off the quotes around a value and the backslashes in it.
pub fn unquote_header_value(value: &str) -> String {
    if value.len() < 2 || !value.starts_with('"') || !value.ends_with('"') {
        return value.to_string();
    }
    let mut out = String::new();
    let mut characters = value[1..value.len() - 1].chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            out.push(characters.next().unwrap_or('\\'));
        } else {
            out.push(character);
        }
    }
    out
}

/// A value in the form `charset'language'text`, as its charset and text.
fn split_charset(value: &str) -> Option<(String, &str)> {
    let mut parts = value.splitn(3, '\'');
    let (charset, language, text) = (parts.next()?, parts.next()?, parts.next()?);
    let is_valid = [charset, language, text].iter().all(|part| part.bytes().all(is_token_char));
    if is_valid && !text.is_empty() { Some((charset.to_ascii_lowercase(), text)) } else { None }
}

fn decode_charset(charset: &str, text: &str) -> String {
    match charset {
        "ascii" | "us-ascii" | "utf-8" => {
            String::from_utf8_lossy(&unquote_bytes(text.as_bytes())).to_string()
        }
        "iso-8859-1" => from_latin1(&unquote_bytes(text.as_bytes())),
        _ => text.to_string(),
    }
}

/// A header such as `Digest username="x", realm="y"`, after its scheme. A key may lack a value.
pub fn parse_dict_header(value: &str) -> Vec<(String, Option<String>)> {
    let mut result: Vec<(String, Option<String>)> = Vec::new();
    let Some(items) = split_list(value) else { return result };
    for item in items {
        let item = unquote_header_value(trim_blanks(&item));
        let (key, has_value, value) = partition(&item, '=');
        let mut key = trim_blanks(key);
        if key.is_empty() {
            continue;
        }
        let mut value = trim_blanks(value).to_string();
        if has_value && key.ends_with('*') {
            key = &key[..key.len() - 1];
            if let Some((charset, text)) = split_charset(&value) {
                value = decode_charset(&charset, text);
            }
        }
        let value = if has_value { Some(unquote_header_value(&value)) } else { None };
        match result.iter_mut().find(|(name, _)| name == key) {
            Some(field) => field.1 = value,
            None => result.push((key.to_string(), value)),
        }
    }
    result
}

/// Splits at commas outside quotes, or gives nothing if a quote isn't closed.
fn split_list(value: &str) -> Option<Vec<String>> {
    let mut items = vec![String::new()];
    let (mut is_quoted, mut is_escaped) = (false, false);
    for character in value.chars() {
        if character == ',' && !is_quoted {
            items.push(String::new());
            continue;
        }
        if is_escaped {
            is_escaped = false;
        } else if is_quoted && character == '\\' {
            is_escaped = true;
        } else if character == '"' {
            is_quoted = !is_quoted;
        }
        if let Some(item) = items.last_mut() {
            item.push(character);
        }
    }
    if is_quoted {
        return None;
    }
    Some(items.into_iter().filter(|item| !trim_blanks(item).is_empty()).collect())
}

/// `parse_options_header`: a value and its parameters, as in `form-data; name="x"`.
pub fn parse_options(header: &str) -> (String, HashMap<String, String>) {
    let (value, _, rest) = partition(header, ';');
    let (value, rest) = (trim_blanks(value).to_string(), trim_blanks(rest));
    let mut options: HashMap<String, String> = HashMap::new();
    if value.is_empty() || rest.is_empty() {
        return (value, options);
    }
    let bytes = rest.as_bytes();
    let run = |from: usize| bytes[from..].iter().take_while(|&&byte| is_token_char(byte)).count();
    let mut parts: Vec<(String, &str)> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let key_end = at + run(at);
        if key_end > at && bytes.get(key_end) == Some(&b'=') {
            let key = rest[at..key_end].to_ascii_lowercase();
            at = key_end + 1;
            let length = run(at);
            if length > 0 {
                parts.push((key, &rest[at..at + length]));
            } else if bytes.get(at) == Some(&b'"') {
                let Some(end) = quoted_end(bytes, at) else { break };
                parts.push((key, &rest[at..end]));
                at = end;
            }
        }
        let Some(next) = bytes[at..].iter().position(|&byte| byte == b';') else { break };
        at += next + 1;
        while let Some(b' ' | b'\t') = bytes.get(at) {
            at += 1;
        }
    }

    // A long value may come in numbered pieces: `name*0`, `name*1*`.
    let mut pieces: Vec<(String, String, String)> = Vec::new();
    for (key, value) in parts {
        let (key, has_charset) = match key.strip_suffix('*') {
            Some(key) => (key.to_string(), true),
            None => (key, false),
        };
        let (key, is_piece) = match key.rsplit_once('*') {
            Some((name, number)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
                (name.to_string(), true)
            }
            _ => (key, false),
        };
        let mut charset = String::new();
        let value = if has_charset {
            let mut text = value;
            if let Some((own, after)) = split_charset(value) {
                charset = own;
                text = after;
            }
            if charset.is_empty() && is_piece {
                if let Some((_, _, first)) = pieces.iter().find(|(name, _, _)| *name == key) {
                    charset = first.clone();
                }
            }
            decode_charset(&charset, text)
        } else {
            unquote_header_value(value).replace("%22", "\"")
        };
        let place = pieces.iter().position(|(name, _, _)| *name == key);
        if !is_piece {
            if let Some(place) = place {
                pieces.remove(place);
            }
            options.insert(key, value);
            continue;
        }
        options.remove(&key);
        match place {
            Some(place) => {
                pieces[place].1.push_str(&value);
                if !charset.is_empty() {
                    pieces[place].2 = charset;
                }
            }
            None => pieces.push((key, value, charset)),
        }
    }
    for (key, value, _) in pieces {
        options.insert(key, value);
    }
    (value, options)
}

/// The place after the quote that closes the one at `start`.
fn quoted_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start + 1;
    loop {
        match (bytes.get(at)?, bytes.get(at + 1)) {
            (b'\\', Some(b'\\' | b'"')) => at += 2,
            (b'"', _) => return Some(at + 1),
            _ => at += 1,
        }
    }
}

pub struct UploadedFile {
    pub name: String,
    pub content_type: Option<String>,
    pub content: Vec<u8>,
}

#[derive(Default)]
pub struct Form {
    pub fields: Vec<(String, String)>,
    pub files: Vec<UploadedFile>,
}

const CHUNK_SIZE: usize = 64 * 1024;
const MEMORY_LIMIT: usize = 500_000;
const PART_LIMIT: usize = 1000;

const TOO_LARGE: HttpError = HttpError(413);

/// What the decoder expects next.
#[derive(PartialEq)]
enum State {
    Preamble,
    Headers,
    Content,
    End,
}

/// Decodes a multipart body. The body is taken in chunks, because the limit on memory is on what a
/// chunk leaves undecoded. A malformed body gives an empty form, and the count of bytes that were
/// read until that was clear.
pub fn parse_multipart(body: &[u8], boundary: &str) -> Result<(Form, usize), HttpError> {
    let mut decoder = Decoder {
        delimiter: format!("--{}", boundary).into_bytes(),
        buffer: Vec::new(),
        state: State::Preamble,
        form: Form::default(),
        part: None,
        parts: 0,
    };
    let mut read = 0;
    for chunk in body.chunks(CHUNK_SIZE) {
        if decoder.buffer.len() + chunk.len() > MEMORY_LIMIT {
            return Err(TOO_LARGE);
        }
        decoder.buffer.extend_from_slice(chunk);
        read += chunk.len();
        if !decoder.advance()? {
            return Ok((Form::default(), read));
        }
    }
    let form = if decoder.state == State::End { decoder.form } else { Form::default() };
    Ok((form, read))
}

struct Part {
    name: String,
    is_file: bool,
    content_type: Option<String>,
    content: Vec<u8>,
}

struct Decoder {
    delimiter: Vec<u8>,
    buffer: Vec<u8>,
    state: State,
    form: Form,
    part: Option<Part>,
    parts: usize,
}

/// A line with the boundary: where it starts and ends, and whether it is the last one.
struct Delimiter {
    start: usize,
    end: usize,
    is_last: bool,
}

/// The length of the line break at `at`, or 0.
fn line_break(bytes: &[u8], at: usize) -> usize {
    match (bytes.get(at), bytes.get(at + 1)) {
        (Some(b'\r'), Some(b'\n')) => 2,
        (Some(b'\r' | b'\n'), _) => 1,
        _ => 0,
    }
}

impl Decoder {
    fn find_delimiter(&self, needs_break: bool) -> Option<Delimiter> {
        let buffer = &self.buffer;
        let mut from = 0;
        loop {
            let at = from + find(&buffer[from..], &self.delimiter)?;
            from = at + 1;
            let before = match (at.checked_sub(2).map(|i| buffer[i]), at.checked_sub(1).map(|i| buffer[i])) {
                (Some(b'\r'), Some(b'\n')) => 2,
                (_, Some(b'\r' | b'\n')) => 1,
                _ => 0,
            };
            if needs_break && before == 0 {
                continue;
            }
            let mut end = at + self.delimiter.len();
            let is_last = buffer[end..].starts_with(b"--");
            if is_last {
                end += 2;
            }
            while let Some(b' ' | b'\t' | 0x0b | 0x0c) = buffer.get(end) {
                end += 1;
            }
            let after = line_break(buffer, end);
            if is_last || after > 0 {
                return Some(Delimiter { start: at - before, end: end + after, is_last });
            }
        }
    }

    /// Decodes as far as the buffer goes. `false` means that the body is malformed.
    fn advance(&mut self) -> Result<bool, HttpError> {
        loop {
            match self.state {
                State::Preamble => {
                    let Some(found) = self.find_delimiter(false) else { return Ok(true) };
                    self.buffer.drain(..found.end);
                    self.state = if found.is_last { State::End } else { State::Headers };
                }
                State::Headers => {
                    let blank = [&b"\r\n\r\n"[..], b"\r\r", b"\n\n"]
                        .into_iter()
                        .filter_map(|blank| Some((find(&self.buffer, blank)?, blank.len())))
                        .min();
                    let Some((start, length)) = blank else { return Ok(true) };
                    let Some(part) = parse_part(&self.buffer[..start]) else { return Ok(false) };
                    self.part = Some(part);
                    self.parts += 1;
                    if self.parts > PART_LIMIT {
                        return Err(TOO_LARGE);
                    }
                    self.state = State::Content;
                    // The second line break may already be the one before the boundary.
                    self.buffer.drain(..start + length / 2);
                    if self.find_delimiter(true).map_or(true, |found| found.start > 0) {
                        let size = line_break(&self.buffer, 0);
                        self.buffer.drain(..size);
                    }
                }
                State::Content => {
                    let found = self.find_delimiter(true);
                    let end = found.as_ref().map_or_else(|| self.settled_end(), |found| found.start);
                    let Some(part) = &mut self.part else { return Ok(false) };
                    part.content.extend_from_slice(&self.buffer[..end]);
                    if !part.is_file && part.content.len() > MEMORY_LIMIT {
                        return Err(TOO_LARGE);
                    }
                    let Some(found) = found else {
                        self.buffer.drain(..end);
                        return Ok(true);
                    };
                    self.buffer.drain(..found.end);
                    self.state = if found.is_last { State::End } else { State::Headers };
                    if let Some(part) = self.part.take() {
                        self.finish(part);
                    }
                }
                State::End => return Ok(true),
            }
        }
    }

    /// How much of the buffer can't be the start of a line with the boundary.
    fn settled_end(&self) -> usize {
        let length = self.buffer.len();
        let last_start = length as i64 - self.delimiter.len() as i64 - 2;
        let last = |wanted: u8| {
            self.buffer
                .iter()
                .rposition(|&byte| byte == wanted)
                .filter(|&at| at as i64 >= last_start)
                .unwrap_or(length)
        };
        last(b'\n').min(last(b'\r'))
    }

    fn finish(&mut self, part: Part) {
        if part.is_file {
            let Part { name, content_type, content, .. } = part;
            self.form.files.push(UploadedFile { name, content_type, content });
            return;
        }
        let charset = part
            .content_type
            .as_deref()
            .and_then(|header| parse_options(header).1.get("charset").map(|name| name.to_lowercase()));
        let value = match charset.as_deref() {
            Some("iso-8859-1") => from_latin1(&part.content),
            Some("ascii" | "us-ascii") => part
                .content
                .iter()
                .map(|&byte| if byte < 128 { byte as char } else { '\u{fffd}' })
                .collect(),
            _ => String::from_utf8_lossy(&part.content).to_string(),
        };
        self.form.fields.push((part.name, value));
    }
}

fn find(bytes: &[u8], wanted: &[u8]) -> Option<usize> {
    let first = *wanted.first()?;
    let mut from = 0;
    loop {
        let at = from + bytes[from..].iter().position(|&byte| byte == first)?;
        if bytes[at..].starts_with(wanted) {
            return Some(at);
        }
        from = at + 1;
    }
}

fn parse_part(head: &[u8]) -> Option<Part> {
    let text = std::str::from_utf8(head).ok()?;
    // A line that starts with a blank goes on with the one before.
    let mut lines: Vec<String> = Vec::new();
    for line in text.replace("\r\n", "\n").split(|c: char| c == '\n' || c == '\r') {
        match lines.last_mut() {
            Some(last) if line.starts_with(' ') || line.starts_with('\t') => {
                last.push(' ');
                last.push_str(&line[1..]);
            }
            _ => lines.push(line.to_string()),
        }
    }
    let header = |wanted: &str| {
        lines.iter().find_map(|line| {
            let (name, _, value) = partition(trim_blanks(line), ':');
            let is_wanted = trim_blanks(name).eq_ignore_ascii_case(wanted);
            if is_wanted { Some(trim_blanks(value).to_string()) } else { None }
        })
    };
    let (_, options) = parse_options(&header("content-disposition")?);
    Some(Part {
        // A part without a name has the key `None` in Python, which JSON spells so.
        name: options.get("name").cloned().unwrap_or_else(|| "null".to_string()),
        is_file: options.contains_key("filename"),
        content_type: header("content-type"),
        content: Vec::new(),
    })
}
