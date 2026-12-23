//! Media types: which one a client prefers, and which ones a caller may ask for.

use crate::forms::is_token_char;
use crate::text::{parse_float, partition, split_outside_quotes, trim_blanks};

/// Types that a browser would run or render as a page.
const RENDERABLE: [&str; 21] = [
    "text/html",
    "application/xhtml+xml",
    "image/svg+xml",
    "text/xml",
    "application/xml",
    "application/javascript",
    "application/x-javascript",
    "application/ecmascript",
    "application/x-ecmascript",
    "text/javascript",
    "text/ecmascript",
    "text/x-ecmascript",
    "text/x-javascript",
    "text/jscript",
    "text/livescript",
    "text/javascript1.0",
    "text/javascript1.1",
    "text/javascript1.2",
    "text/javascript1.3",
    "text/javascript1.4",
    "text/javascript1.5",
];

fn bare_type(content_type: &str) -> String {
    partition(content_type, ';').0.trim().to_lowercase()
}

/// The first length of `text` that is made of token characters.
fn token_length(text: &str) -> usize {
    text.bytes().take_while(|&byte| is_token_char(byte)).count()
}

/// One `; name=value`: its name, and the text after it.
fn media_parameter(text: &str) -> Option<(&str, &str)> {
    let text = trim_start(trim_start(text).strip_prefix(';')?);
    let (name, rest) = text.split_at(token_length(text));
    let rest = trim_start(trim_start(rest).strip_prefix('=')?);
    if name.is_empty() {
        return None;
    }
    let length = token_length(rest);
    if length > 0 {
        return Some((name, &rest[length..]));
    }
    let quoted = rest.strip_prefix('"')?;
    let mut is_escaped = false;
    for (at, character) in quoted.char_indices() {
        if is_escaped {
            is_escaped = false;
        } else if character == '\\' {
            is_escaped = true;
        } else if character == '"' {
            return Some((name, &quoted[at + 1..]));
        }
    }
    None
}

fn trim_start(text: &str) -> &str {
    text.trim_start_matches(|c: char| c == ' ' || c == '\t')
}

fn is_media_type(value: &str) -> bool {
    let (media_type, _, _) = partition(value, ';');
    let mut rest = &value[media_type.len()..];
    let (kind, _, subtype) = partition(media_type.trim(), '/');
    if kind.is_empty() || subtype.is_empty() || !kind.bytes().chain(subtype.bytes()).all(is_token_char) {
        return false;
    }
    let mut seen: Vec<String> = Vec::new();
    while !trim_blanks(rest).is_empty() {
        let Some((name, after)) = media_parameter(rest) else { return rest.trim() == ";" };
        let name = name.to_ascii_lowercase();
        if seen.contains(&name) {
            return false;
        }
        seen.push(name);
        rest = after;
    }
    true
}

/// Why `/response-headers` won't answer with these values of `Content-Type`.
pub fn content_type_refusal(values: &[&str]) -> Option<&'static str> {
    let value = match values {
        [] => return None,
        [value] => value,
        _ => return Some("only one Content-Type is allowed"),
    };
    if value.chars().any(|c| c < ' ' && c != '\t' || c >= '\x7f') || !is_media_type(value) {
        return Some("the Content-Type is not a valid media type");
    }
    let media_type = bare_type(value);
    if RENDERABLE.contains(&media_type.as_str()) || media_type.ends_with("+xml") {
        return Some("this Content-Type is not allowed");
    }
    None
}

/// Whether a browser only shows such a body as text or saves it.
pub fn is_inert(content_type: &str) -> bool {
    ["text/plain", "application/json", "application/octet-stream"]
        .contains(&bare_type(content_type).as_str())
}

/// The `q` of an entry in `Accept`, as the original's `accept_quality` reads it.
fn quality(parameters: &[&str]) -> f64 {
    for parameter in parameters {
        let (name, _, value) = partition(parameter, '=');
        if name.trim().to_lowercase() == "q" {
            return parse_float(value).filter(|q| (0.0..=1.0).contains(q)).unwrap_or(0.0);
        }
    }
    1.0
}

/// Whether `Accept` ranks JSON above plain text.
pub fn prefers_json(accept: &str) -> bool {
    // The best quality and its place, for each of the two.
    let mut json: Option<(f64, usize)> = None;
    let mut text: Option<(f64, usize)> = None;
    for (place, entry) in split_outside_quotes(accept, b',').into_iter().enumerate() {
        let parts = split_outside_quotes(entry, b';');
        let q = quality(&parts[1..]);
        let best = match parts[0].trim().to_lowercase().as_str() {
            "application/json" => &mut json,
            "text/plain" => &mut text,
            _ => continue,
        };
        if best.map_or(true, |(other, _)| q > other) {
            *best = Some((q, place));
        }
    }
    match (json, text) {
        (Some((json_q, json_place)), Some((text_q, text_place))) => {
            json_q > 0.0 && (json_q > text_q || json_q == text_q && json_place < text_place)
        }
        (Some((q, _)), None) => q > 0.0,
        _ => false,
    }
}

/// Whether `Accept` has a `*/*` that isn't ruled out by its quality.
pub fn accepts_any_type(accept: &str) -> bool {
    split_outside_quotes(accept, b',').into_iter().any(|entry| {
        let parts = split_outside_quotes(entry, b';');
        if parts[0].trim() != "*/*" {
            return false;
        }
        let mut quality = 1.0;
        for parameter in &parts[1..] {
            let (name, has_value, value) = partition(parameter, '=');
            if name.trim().to_lowercase() == "q" {
                let q = if has_value { parse_float(value) } else { None };
                quality = q.filter(|&q| q <= 1.0).unwrap_or(0.0);
            }
        }
        quality > 0.0
    })
}
