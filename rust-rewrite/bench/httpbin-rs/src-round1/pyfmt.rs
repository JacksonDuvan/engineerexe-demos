//! Python number parsing and formatting: `int()`, `float()`, `repr(float)`,
//! `'%g'`, `'%0.2f'` and `repr(str)`.

/// Shortest round-trip digits and decimal exponent of a finite, non-zero
/// float: value = 0.d1d2d3... * 10^(exp+1) with `exp` the exponent of d1.
fn shortest_digits(f: f64) -> (String, i32) {
    let s = format!("{:e}", f.abs());
    let (mant, exp) = s.split_once('e').unwrap();
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    (digits, exp.parse().unwrap())
}

/// `repr(float)` for a finite float.
pub fn float_repr(f: f64) -> String {
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let sign = if f < 0.0 { "-" } else { "" };
    let (digits, exp) = shortest_digits(f);
    let n = digits.len() as i32;
    if (-4..16).contains(&exp) {
        let body = if exp >= 0 {
            if n > exp + 1 {
                format!("{}.{}", &digits[..(exp + 1) as usize], &digits[(exp + 1) as usize..])
            } else {
                format!("{}{}.0", digits, "0".repeat((exp + 1 - n) as usize))
            }
        } else {
            format!("0.{}{}", "0".repeat((-exp - 1) as usize), digits)
        };
        format!("{}{}", sign, body)
    } else {
        let mant = if n > 1 { format!("{}.{}", &digits[..1], &digits[1..]) } else { digits.clone() };
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{}{}e{}{:02}", sign, mant, esign, exp.abs())
    }
}

/// Round a non-negative decimal digit string (value = 0.DIGITS * 10^point)
/// to `keep` significant digits, half-even on the exact decimal expansion.
/// The digit strings come from exact expansions, so ties are real ties.
fn round_digits(digits: &[u8], keep: usize) -> (Vec<u8>, bool) {
    if digits.len() <= keep {
        let mut d = digits.to_vec();
        d.resize(keep, 0);
        return (d, false);
    }
    let mut d: Vec<u8> = digits[..keep].to_vec();
    let rest = &digits[keep..];
    let first = rest[0];
    let round_up = if first > 5 {
        true
    } else if first < 5 {
        false
    } else if rest[1..].iter().any(|&x| x != 0) {
        true
    } else {
        // exact tie: round half to even
        d.last().map(|x| x % 2 == 1).unwrap_or(false)
    };
    let mut carry = false;
    if round_up {
        let mut i = d.len();
        loop {
            if i == 0 {
                d.insert(0, 1);
                carry = true;
                break;
            }
            i -= 1;
            if d[i] == 9 {
                d[i] = 0;
            } else {
                d[i] += 1;
                break;
            }
        }
    }
    (d, carry)
}

/// Exact decimal expansion of |f|: (digits without leading zeros, exponent
/// of the first digit). f must be finite and non-zero.
fn exact_digits(f: f64) -> (Vec<u8>, i32) {
    // {:.1074e} is long enough for an exact expansion of any f64
    let s = format!("{:.1100e}", f.abs());
    let (mant, exp) = s.split_once('e').unwrap();
    let mut digits: Vec<u8> = mant.bytes().filter(|c| *c != b'.').map(|c| c - b'0').collect();
    while digits.len() > 1 && *digits.last().unwrap() == 0 {
        digits.pop();
    }
    (digits, exp.parse().unwrap())
}

/// `'%.{prec}f' % f`.
pub fn format_fixed(f: f64, prec: usize) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let sign = if f.is_sign_negative() { "-" } else { "" };
    if f == 0.0 {
        return if prec == 0 { format!("{}0", sign) } else { format!("{}0.{}", sign, "0".repeat(prec)) };
    }
    let (digits, exp) = exact_digits(f);
    // index i holds the digit of exponent `top - i`
    let top = exp.max(0);
    let mut all = vec![0u8; (top - exp) as usize];
    all.extend_from_slice(&digits);
    let keep = (top + 1) as usize + prec;
    let (mut d, carry) = round_digits(&all, keep);
    let mut int_len = (top + 1) as usize;
    if carry {
        int_len += 1;
    }
    d.truncate(int_len + prec);
    let mut int_part: String = d[..int_len].iter().map(|v| (b'0' + v) as char).collect();
    let trimmed = int_part.trim_start_matches('0').to_string();
    int_part = if trimmed.is_empty() { "0".into() } else { trimmed };
    if prec == 0 {
        return format!("{}{}", sign, int_part);
    }
    let frac: String = d[int_len..].iter().map(|v| (b'0' + v) as char).collect();
    format!("{}{}.{}", sign, int_part, frac)
}

/// `'%g' % f` (precision 6).
pub fn format_g(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let neg = f.is_sign_negative();
    let sign = if neg { "-" } else { "" };
    if f == 0.0 {
        return format!("{}0", sign);
    }
    let (digits, exp) = exact_digits(f);
    let (d, carry) = round_digits(&digits, 6);
    let exp = if carry { exp + 1 } else { exp };
    let mut d: Vec<u8> = d[..6].to_vec();
    while d.len() > 1 && *d.last().unwrap() == 0 {
        d.pop();
    }
    let ds: String = d.iter().map(|v| (b'0' + v) as char).collect();
    if exp < -4 || exp >= 6 {
        let mant = if ds.len() > 1 { format!("{}.{}", &ds[..1], &ds[1..]) } else { ds };
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{}{}e{}{:02}", sign, mant, esign, exp.abs())
    } else if exp >= 0 {
        let e = exp as usize;
        if ds.len() > e + 1 {
            format!("{}{}.{}", sign, &ds[..e + 1], &ds[e + 1..])
        } else {
            format!("{}{}{}", sign, ds, "0".repeat(e + 1 - ds.len()))
        }
    } else {
        format!("{}0.{}{}", sign, "0".repeat((-exp - 1) as usize), ds)
    }
}

/// Characters Python's `str.strip()` removes (Unicode whitespace).
pub fn is_py_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\x1f' | '\u{85}')
        || (c as u32 > 0x7f && c.is_whitespace())
}

pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// Digits with single underscores between them, as `int()` and `float()`
/// accept. Returns the digits without underscores.
fn underscored_digits(s: &str, radix: u32) -> Option<String> {
    if s.is_empty() || s.starts_with('_') || s.ends_with('_') || s.contains("__") {
        return None;
    }
    let out: String = s.chars().filter(|c| *c != '_').collect();
    if out.chars().all(|c| c.is_digit(radix)) && !out.is_empty() {
        Some(out)
    } else {
        None
    }
}

/// A Python int kept as its normalised decimal text plus a saturated value.
#[derive(Clone, Debug)]
pub struct PyInt {
    pub text: String,
    pub value: i128,
}

impl PyInt {
    pub fn from_i128(v: i128) -> PyInt {
        PyInt { text: v.to_string(), value: v }
    }
}

/// `int(text)` for a str: optional surrounding whitespace, sign, decimal
/// digits with single underscores. Only ASCII digits are accepted (see
/// PORT_NOTES.md).
pub fn py_int(text: &str) -> Option<PyInt> {
    let t = py_strip(text);
    let (neg, rest) = if let Some(r) = t.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = t.strip_prefix('+') {
        (false, r)
    } else {
        (false, t)
    };
    let digits = underscored_digits(rest, 10)?;
    if digits.len() > 4300 {
        return None;
    }
    let trimmed = digits.trim_start_matches('0');
    let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
    let mut value: i128 = 0;
    for c in trimmed.chars() {
        value = value.saturating_mul(10).saturating_add(c.to_digit(10).unwrap() as i128);
    }
    let (text, value) = if trimmed == "0" {
        ("0".to_string(), 0)
    } else if neg {
        (format!("-{}", trimmed), -value)
    } else {
        (trimmed.to_string(), value)
    };
    Some(PyInt { text, value })
}

/// `float(text)` for a str.
pub fn py_float(text: &str) -> Option<f64> {
    let t = py_strip(text);
    let (neg, rest) = if let Some(r) = t.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = t.strip_prefix('+') {
        (false, r)
    } else {
        (false, t)
    };
    let lower = rest.to_ascii_lowercase();
    let v = if lower == "inf" || lower == "infinity" {
        f64::INFINITY
    } else if lower == "nan" {
        f64::NAN
    } else {
        // digits with optional fraction and exponent, underscores between digits
        let re = regex::Regex::new(
            r"^(?:[0-9](?:_?[0-9])*(?:\.(?:[0-9](?:_?[0-9])*)?)?|\.[0-9](?:_?[0-9])*)(?:[eE][+-]?[0-9](?:_?[0-9])*)?$",
        )
        .unwrap();
        if !rest.is_ascii() || !re.is_match(rest) {
            return None;
        }
        rest.replace('_', "").parse::<f64>().ok()?
    };
    Some(if neg { -v } else { v })
}

/// Python's `round(x)` to an integer (half to even); None for inf/nan.
pub fn py_round(x: f64) -> Option<f64> {
    if !x.is_finite() {
        return None;
    }
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        let t = x.trunc();
        // pick the even neighbour
        if (t / 2.0).fract() == 0.0 {
            return Some(t);
        }
        return Some(t + x.signum());
    }
    Some(r)
}

fn is_printable(c: char) -> bool {
    // Approximation of str.isprintable(): not a control, format, separator
    // (other than ASCII space) or unassigned character.
    if c == ' ' {
        return true;
    }
    if c.is_control() || c.is_whitespace() {
        return false;
    }
    let u = c as u32;
    !matches!(u, 0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0xE000..=0xF8FF
        | 0xF0000..=0x10FFFF)
}

/// `repr(str)`.
pub fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) < 0x7f => out.push(c),
            c if is_printable(c) => out.push(c),
            c if (c as u32) <= 0xff => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) <= 0xffff => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    out.push(quote);
    out
}

/// `repr(bytes)`.
pub fn py_bytes_repr(b: &[u8]) -> String {
    let quote = if b.contains(&b'\'') && !b.contains(&b'"') { '"' } else { '\'' };
    let mut out = String::from("b");
    out.push(quote);
    for &c in b {
        match c {
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            c if c as char == quote => {
                out.push('\\');
                out.push(c as char);
            }
            0x20..=0x7e => out.push(c as char),
            c => out.push_str(&format!("\\x{:02x}", c)),
        }
    }
    out.push(quote);
    out
}

/// Python's `str.title()` for ASCII-ish header names.
pub fn py_title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_cased = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            if prev_cased {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            prev_cased = true;
        } else {
            out.push(c);
            prev_cased = false;
        }
    }
    out
}
