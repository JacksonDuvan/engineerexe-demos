//! Text helpers with the semantics of Python's standard library: percent-encoding, base64, repr and
//! number parsing.

/// ISO-8859-1 bytes as text: every byte is the character of that number.
pub fn from_latin1(bytes: &[u8]) -> String {
    if bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).to_string();
    }
    bytes.iter().map(|&byte| byte as char).collect()
}

/// The inverse of `from_latin1`, or `None` if a character doesn't fit in a byte.
pub fn to_latin1(text: &str, out: &mut Vec<u8>) -> bool {
    if text.is_ascii() {
        out.extend_from_slice(text.as_bytes());
        return true;
    }
    for character in text.chars() {
        let code = character as u32;
        if code > 0xff {
            return false;
        }
        out.push(code as u8);
    }
    true
}

pub fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

const UPPER_HEX: &[u8; 16] = b"0123456789ABCDEF";
const LOWER_HEX: &[u8; 16] = b"0123456789abcdef";

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(LOWER_HEX[(byte >> 4) as usize] as char);
        out.push(LOWER_HEX[(byte & 15) as usize] as char);
    }
    out
}

fn push_percent(out: &mut String, byte: u8) {
    out.push('%');
    out.push(UPPER_HEX[(byte >> 4) as usize] as char);
    out.push(UPPER_HEX[(byte & 15) as usize] as char);
}

/// `urllib.parse.quote`: letters, digits, `_.-~` and the bytes of `safe` stay.
pub fn quote(bytes: &[u8], safe: &str) -> String {
    let safe = safe.as_bytes();
    let mut out = String::with_capacity(bytes.len() + 8);
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || b"_.-~".contains(&byte) || (byte < 128 && safe.contains(&byte)) {
            out.push(byte as char);
        } else {
            push_percent(&mut out, byte);
        }
    }
    out
}

/// `quote_plus` as `urlencode` applies it: a space becomes `+`.
pub fn quote_plus(text: &str, safe: &str) -> String {
    let parts: Vec<String> = text.split(' ').map(|part| quote(part.as_bytes(), safe)).collect();
    parts.join("+")
}

/// Appends `bytes` as UTF-8. Bytes that aren't valid stay percent-encoded, as Werkzeug's error
/// handler for query strings leaves them.
pub fn push_decoded(out: &mut String, bytes: &[u8]) {
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(text) => {
                out.push_str(text);
                return;
            }
            Err(error) => {
                let valid = error.valid_up_to();
                out.push_str(&String::from_utf8_lossy(&rest[..valid]));
                let bad = error.error_len().unwrap_or(rest.len() - valid);
                for &byte in &rest[valid..valid + bad] {
                    push_percent(out, byte);
                }
                rest = &rest[valid + bad..];
            }
        }
    }
}

/// Decodes `%XX` escapes except those of the bytes that `keep` accepts, which stay as written.
pub fn unquote_except(text: &str, keep: impl Fn(u8) -> bool) -> String {
    if !text.contains('%') {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    // Runs of ASCII are decoded together, so an escaped sequence can't join with literal UTF-8.
    let mut run: Vec<u8> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let escape = match (byte, bytes.get(at + 1), bytes.get(at + 2)) {
            (b'%', Some(&high), Some(&low)) => match (hex_value(high), hex_value(low)) {
                (Some(high), Some(low)) => Some(high * 16 + low),
                _ => None,
            },
            _ => None,
        };
        match escape {
            Some(value) if keep(value) => {
                push_decoded(&mut out, &run);
                run.clear();
                out.push_str(&text[at..at + 3]);
                at += 3;
            }
            Some(value) => {
                run.push(value);
                at += 3;
            }
            None if byte < 128 => {
                run.push(byte);
                at += 1;
            }
            None => {
                push_decoded(&mut out, &run);
                run.clear();
                let mut end = at + 1;
                while end < bytes.len() && bytes[end] & 0xc0 == 0x80 {
                    end += 1;
                }
                out.push_str(&text[at..end]);
                at = end;
            }
        }
    }
    push_decoded(&mut out, &run);
    out
}

/// `%XX` escapes as raw bytes, as the server gives the path to the application.
pub fn unquote_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            if let (Some(&high), Some(&low)) = (bytes.get(at + 1), bytes.get(at + 2)) {
                if let (Some(high), Some(low)) = (hex_value(high), hex_value(low)) {
                    out.push(high * 16 + low);
                    at += 3;
                    continue;
                }
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    out
}

pub fn unquote(text: &str) -> String {
    unquote_except(text, |_| false)
}

/// MarkupSafe's `escape`, which is also what httpbin's `escape_html` does.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&#39;"),
            '"' => out.push_str("&#34;"),
            other => out.push(other),
        }
    }
    out
}

/// `html.escape`, which spells quotes otherwise.
pub fn escape_html_stdlib(text: &str) -> String {
    escape_html(text).replace("&#39;", "&#x27;").replace("&#34;", "&quot;")
}

/// `repr(text)`. Only control characters and the unprintable part of Latin-1 are escaped.
pub fn python_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for character in text.chars() {
        let code = character as u32;
        match character {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if character == quote => {
                out.push('\\');
                out.push(quote);
            }
            _ if code < 0x20 || (0x7f..=0xa0).contains(&code) || code == 0xad => {
                out.push_str(&format!("\\x{:02x}", code));
            }
            _ => out.push(character),
        }
    }
    out.push(quote);
    out
}

/// `str.title()` for a header name: a letter is a capital unless it follows a letter.
pub fn title_case(name: &str) -> String {
    let mut after_letter = false;
    name.chars()
        .map(|character| {
            let shown =
                if after_letter { character.to_ascii_lowercase() } else { character.to_ascii_uppercase() };
            after_letter = character.is_ascii_alphabetic();
            shown
        })
        .collect()
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() / 3 * 4 + 4);
    for chunk in bytes.chunks(3) {
        let word = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for place in 0..4 {
            if place <= chunk.len() {
                out.push(BASE64[(word >> (18 - 6 * place) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// `binascii.a2b_base64`. A lenient decode skips what isn't in the alphabet and stops at the padding.
pub fn base64_decode(bytes: &[u8], is_strict: bool) -> Option<Vec<u8>> {
    if is_strict {
        let padding = bytes.iter().rev().take_while(|&&byte| byte == b'=').count();
        if bytes.len() % 4 != 0 || padding > 2 {
            return None;
        }
        if !bytes[..bytes.len() - padding].iter().all(|&byte| base64_value(byte).is_some()) {
            return None;
        }
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3 + 3);
    let mut place = 0;
    let mut pads = 0;
    let mut left = 0u8;
    for &byte in bytes {
        if byte == b'=' {
            pads += 1;
            if place >= 2 && place + pads >= 4 {
                return Some(out);
            }
            continue;
        }
        let Some(value) = base64_value(byte) else { continue };
        pads = 0;
        match place {
            0 => left = value,
            1 => {
                out.push(left << 2 | value >> 4);
                left = value & 15;
            }
            2 => {
                out.push(left << 4 | value >> 2);
                left = value & 3;
            }
            _ => out.push(left << 6 | value),
        }
        place = (place + 1) % 4;
    }
    if place == 0 { Some(out) } else { None }
}

/// Splits on `separator`, except inside quoted strings.
pub fn split_outside_quotes(text: &str, separator: u8) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let (mut start, mut at, mut is_quoted) = (0, 0, false);
    while at < bytes.len() {
        if is_quoted && bytes[at] == b'\\' {
            // The next character is skipped whole, so that `start` stays on a boundary.
            at += 1;
            while at + 1 < bytes.len() && bytes[at + 1] & 0xc0 == 0x80 {
                at += 1;
            }
        } else if bytes[at] == b'"' {
            is_quoted = !is_quoted;
        } else if bytes[at] == separator && !is_quoted {
            parts.push(&text[start..at]);
            start = at + 1;
        }
        at += 1;
    }
    parts.push(&text[start..]);
    parts
}

/// `text.partition(separator)` without the separator, and whether it was there.
pub fn partition(text: &str, separator: char) -> (&str, bool, &str) {
    match text.split_once(separator) {
        Some((before, after)) => (before, true, after),
        None => (text, false, ""),
    }
}

pub fn trim_blanks(text: &str) -> &str {
    text.trim_matches(|c: char| c == ' ' || c == '\t')
}

/// The digits of a Python number without its underscores, which have to sit between digits.
fn drop_underscores(text: &str) -> Option<String> {
    if !text.contains('_') {
        return Some(text.to_string());
    }
    let bytes = text.as_bytes();
    for (at, &byte) in bytes.iter().enumerate() {
        if byte == b'_' {
            let before = at > 0 && bytes[at - 1].is_ascii_digit();
            let after = at + 1 < bytes.len() && bytes[at + 1].is_ascii_digit();
            if !before || !after {
                return None;
            }
        }
    }
    Some(text.replace("_", ""))
}

/// An integer of any size, as its sign and its digits without leading zeros.
#[derive(Clone, PartialEq, Debug)]
pub struct Integer {
    pub is_negative: bool,
    pub digits: String,
}

impl Integer {
    /// `int(text)`: blanks around it, a sign and underscores are allowed.
    pub fn parse(text: &str) -> Option<Integer> {
        let text = text.trim();
        let (is_negative, digits) = match text.as_bytes().first() {
            Some(b'-') => (true, &text[1..]),
            Some(b'+') => (false, &text[1..]),
            _ => (false, text),
        };
        let digits = drop_underscores(digits)?;
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let digits = digits.trim_start_matches('0');
        if digits.is_empty() {
            return Some(Integer { is_negative: false, digits: "0".to_string() });
        }
        Some(Integer { is_negative, digits: digits.to_string() })
    }

    /// The value, or the nearest `i64` to it.
    pub fn clamped(&self) -> i64 {
        let limit = if self.is_negative { i64::MIN } else { i64::MAX };
        self.to_string().parse::<i64>().unwrap_or(limit)
    }

    pub fn to_string(&self) -> String {
        if self.is_negative { format!("-{}", self.digits) } else { self.digits.clone() }
    }

    /// One less than a positive number.
    pub fn decremented(&self) -> String {
        let mut digits = self.digits.clone().into_bytes();
        for digit in digits.iter_mut().rev() {
            if *digit == b'0' {
                *digit = b'9';
            } else {
                *digit -= 1;
                break;
            }
        }
        let text = String::from_utf8_lossy(&digits).to_string();
        let trimmed = text.trim_start_matches('0');
        if trimmed.is_empty() { "0".to_string() } else { trimmed.to_string() }
    }

    /// The magnitude in base 2^32, lowest word first.
    pub fn words(&self) -> Vec<u32> {
        let mut words: Vec<u32> = vec![0];
        for digit in self.digits.bytes() {
            let mut carry = (digit - b'0') as u64;
            for word in words.iter_mut() {
                let value = *word as u64 * 10 + carry;
                *word = value as u32;
                carry = value >> 32;
            }
            if carry > 0 {
                words.push(carry as u32);
            }
        }
        words
    }
}

/// `float(text)`.
pub fn parse_float(text: &str) -> Option<f64> {
    let text = text.trim();
    let unsigned = text.strip_prefix('-').or(text.strip_prefix('+')).unwrap_or(text);
    let word = unsigned.to_ascii_lowercase();
    if word == "inf" || word == "infinity" {
        return Some(if text.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if word == "nan" {
        return Some(f64::NAN);
    }
    if !unsigned.bytes().next().map_or(false, |byte| byte.is_ascii_digit() || byte == b'.') {
        return None;
    }
    drop_underscores(text)?.parse::<f64>().ok()
}

/// `repr(value)`: the shortest digits, with an exponent below 1e-4 and from 1e16.
pub fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let scientific = format!("{:e}", value);
    let (digits, _, exponent) = partition(&scientific, 'e');
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if value != 0.0 && (exponent < -4 || exponent >= 16) {
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{}e{}{:02}", digits, sign, exponent.abs());
    }
    format!("{:?}", value)
}

/// `'%g' % value`.
pub fn general_format(value: f64) -> String {
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    let trim = |text: String| -> String {
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            text
        }
    };
    let scientific = format!("{:.5e}", value);
    let (digits, _, exponent) = partition(&scientific, 'e');
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if exponent < -4 || exponent >= 6 {
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{}e{}{:02}", trim(digits.to_string()), sign, exponent.abs());
    }
    trim(format!("{:.*}", (5 - exponent) as usize, value))
}
