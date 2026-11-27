//! Small helpers that reproduce Python and Werkzeug behaviour httpbin relies
//! on: JSON as `json.dumps` writes it, `int()`/`float()` parsing, `%g`,
//! `str.title()` and URL quoting.

use serde_json::Value;

/// Serialises like Python's `json.dumps(..., ensure_ascii=True)`. With
/// `indent` it matches `indent=2` (separators "," and ": "), otherwise the
/// default separators ", " and ": ". `sort` matches `sort_keys=True`.
pub fn py_json(value: &Value, indent: bool, sort: bool) -> String {
    let mut out = String::new();
    write_value(value, &mut out, 0, indent, sort);
    out
}

fn write_value(value: &Value, out: &mut String, level: usize, indent: bool, sort: bool) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => out.push_str(&json_quote(s)),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                separator(out, i, level + 1, indent);
                write_value(item, out, level + 1, indent, sort);
            }
            close(out, level, indent);
            out.push(']');
        }
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            if sort {
                entries.sort_by(|a, b| a.0.cmp(b.0));
            }
            out.push('{');
            for (i, (key, item)) in entries.into_iter().enumerate() {
                separator(out, i, level + 1, indent);
                out.push_str(&json_quote(key));
                out.push_str(": ");
                write_value(item, out, level + 1, indent, sort);
            }
            close(out, level, indent);
            out.push('}');
        }
    }
}

fn separator(out: &mut String, index: usize, level: usize, indent: bool) {
    if index > 0 {
        out.push_str(if indent { "," } else { ", " });
    }
    if indent {
        out.push('\n');
        out.push_str(&"  ".repeat(level));
    }
}

fn close(out: &mut String, level: usize, indent: bool) {
    if indent {
        out.push('\n');
        out.push_str(&"  ".repeat(level));
    }
}

/// A JSON string literal with every non-ASCII character escaped.
pub fn json_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Python's `int(text)` for decimal strings: surrounding whitespace, a sign
/// and single underscores between digits are allowed.
pub fn py_int(text: &str) -> Option<i128> {
    let t = text.trim();
    let (negative, digits) = match t.as_bytes().first() {
        Some(b'+') => (false, &t[1..]),
        Some(b'-') => (true, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty() || !underscores_between_digits(digits) {
        return None;
    }
    if !digits.chars().all(|c| c.is_ascii_digit() || c == '_') {
        return None;
    }
    let value: i128 = digits.replace('_', "").parse().ok()?;
    Some(if negative { -value } else { value })
}

/// Python's `float(text)`: whitespace, underscores between digits, inf and
/// nan in any case.
pub fn py_float(text: &str) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() || !underscores_between_digits(t) {
        return None;
    }
    let cleaned = t.replace('_', "");
    let unsigned = cleaned.trim_start_matches(['+', '-']);
    let lower = unsigned.to_ascii_lowercase();
    if cleaned.len() - unsigned.len() > 1 {
        return None;
    }
    if lower == "inf" || lower == "infinity" || lower == "nan" {
        let v = if lower == "nan" { f64::NAN } else { f64::INFINITY };
        return Some(if cleaned.starts_with('-') { -v } else { v });
    }
    if !lower.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '+' | '-')) {
        return None;
    }
    cleaned.parse().ok()
}

fn underscores_between_digits(s: &str) -> bool {
    let b = s.as_bytes();
    b.iter().enumerate().all(|(i, &c)| {
        c != b'_' || (i > 0 && i + 1 < b.len() && b[i - 1].is_ascii_digit() && b[i + 1].is_ascii_digit())
    })
}

/// Python's `"%g" % value`.
pub fn py_g(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    if !value.is_finite() {
        return if value.is_nan() { "nan".into() } else if value > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let sci = format!("{:.5e}", value);
    let (mantissa, exp) = sci.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    if (-4..6).contains(&exp) {
        let decimals = (5 - exp).max(0) as usize;
        strip_zeros(&format!("{:.*}", decimals, value))
    } else {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{}e{}{:02}", strip_zeros(mantissa), sign, exp.abs())
    }
}

fn strip_zeros(s: &str) -> String {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s.to_string()
    }
}

/// Python's `str.title()`: a cased character after an uncased one is upper
/// case, every other one lower case.
pub fn title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut previous_cased = false;
    for c in s.chars() {
        if previous_cased {
            out.extend(c.to_lowercase());
        } else {
            out.extend(c.to_uppercase());
        }
        previous_cased = c.is_alphabetic();
    }
    out
}

/// The five HTML-special characters escaped, as httpbin.org does.
pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('\'', "&#39;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&#34;")
}

/// Markup escaping as Jinja and Werkzeug's `escape` do it.
pub fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&#34;")
        .replace('\'', "&#39;")
}

/// `urllib.parse.quote(text, safe)`: UTF-8 bytes outside the unreserved set
/// and `safe` are percent-encoded.
pub fn quote(text: &str, safe: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for &b in text.as_bytes() {
        let c = b as char;
        if b.is_ascii_alphanumeric() || "_.-~".contains(c) || (b.is_ascii() && safe.contains(c)) {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Werkzeug's partial unquoting in `uri_to_iri`: escapes that decode to
/// valid UTF-8 are decoded, except those for controls, space, `%` and the
/// characters in `keep`; invalid bytes stay quoted.
pub fn unquote_iri(text: &str, keep: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut run: Vec<u8> = Vec::new();
    let mut i = 0;
    let flush = |run: &mut Vec<u8>, out: &mut String| {
        let mut rest: &[u8] = run;
        while !rest.is_empty() {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    break;
                }
                Err(e) => {
                    let (good, bad) = rest.split_at(e.valid_up_to());
                    out.push_str(std::str::from_utf8(good).unwrap());
                    let n = e.error_len().unwrap_or(bad.len());
                    for b in &bad[..n] {
                        out.push_str(&format!("%{:02X}", b));
                    }
                    rest = &bad[n..];
                }
            }
        }
        run.clear();
    };
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            if let Ok(b) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                let unsafe_byte = b <= 0x20 || b == 0x25 || b == 0x7f || (b.is_ascii() && keep.contains(b as char));
                if !unsafe_byte {
                    run.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        flush(&mut run, &mut out);
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut run, &mut out);
    out
}

/// Bytes decoded as Latin-1, as a WSGI server presents header values.
pub fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// Python's `repr()` of a str.
pub fn py_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || (0x7f..=0xa0).contains(&(c as u32)) || c == '\u{ad}' => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c if c.is_control() || (c.is_whitespace() && c != ' ') => {
                let n = c as u32;
                if n <= 0xffff {
                    out.push_str(&format!("\\u{:04x}", n));
                } else {
                    out.push_str(&format!("\\U{:08x}", n));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}
