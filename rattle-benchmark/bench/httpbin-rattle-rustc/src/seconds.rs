//! Lengths of time as `/delay` takes them: decimal or hexadecimal numbers.

use crate::json::quoted;
use crate::text::{hex_value, parse_float, partition};

/// The seconds that `text` stands for, or what is wrong with it.
pub fn parse_seconds(text: &str) -> Result<f64, String> {
    let (sign, unsigned) = match text.as_bytes().first() {
        Some(b'-') => (-1.0, &text[1..]),
        Some(b'+') => (1.0, &text[1..]),
        _ => (1.0, text),
    };
    if ["inf", "infinity"].contains(&unsigned.to_ascii_lowercase().as_str()) {
        return Ok(sign * f64::INFINITY);
    }
    let value = parse_decimal(unsigned).or_else(|| parse_hexadecimal(unsigned));
    match value {
        None => Err(format!("parsing {}: invalid syntax", quoted(text))),
        Some(value) if value.is_infinite() => {
            Err(format!("parsing {}: value out of range", quoted(text)))
        }
        Some(value) => Ok(sign * value),
    }
}

fn parse_decimal(text: &str) -> Option<f64> {
    let is_number = text.bytes().all(|byte| byte.is_ascii_digit() || b"._eE+-".contains(&byte));
    let starts_well =
        text.bytes().next().map_or(false, |byte| byte.is_ascii_digit() || byte == b'.');
    if is_number && starts_well { parse_float(text) } else { None }
}

/// Digits with single underscores between them, or after a prefix if `may_lead`.
fn digits(text: &str, may_lead: bool) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut was_digit = may_lead;
    for byte in text.bytes() {
        if byte == b'_' {
            if !was_digit {
                return None;
            }
            was_digit = false;
        } else {
            out.push(hex_value(byte)?);
            was_digit = true;
        }
    }
    if was_digit || text.is_empty() { Some(out) } else { None }
}

/// A number such as `0x1.8p3`, whose exponent is a power of two.
fn parse_hexadecimal(text: &str) -> Option<f64> {
    let body = text.strip_prefix("0x").or(text.strip_prefix("0X"))?;
    let (mantissa, exponent) = body.split_once(|c: char| c == 'p' || c == 'P')?;
    let (whole, _, fraction) = partition(mantissa, '.');
    let (whole, fraction) = (digits(whole, true)?, digits(fraction, false)?);
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    let power = exponent.strip_prefix('-').or(exponent.strip_prefix('+')).unwrap_or(exponent);
    let power_digits = digits(power, false).filter(|digits| !digits.is_empty())?;
    if power_digits.iter().any(|&digit| digit > 9) {
        return None;
    }
    let size = power_digits.iter().fold(0i64, |sum, &digit| (sum * 10 + digit as i64).min(1 << 40));
    let mut power = if exponent.starts_with('-') { -size } else { size };

    // Fifteen digits fit in 60 bits. A bit at the end stands for anything that is left over.
    let mut value = 0u64;
    let mut count = 0;
    let mut has_more = false;
    for (at, &digit) in whole.iter().chain(fraction.iter()).enumerate() {
        if count < 15 {
            value = value * 16 + digit as u64;
            count += (value > 0) as usize;
            power -= if at >= whole.len() { 4 } else { 0 };
        } else {
            has_more |= digit > 0;
            power += if at < whole.len() { 4 } else { 0 };
        }
    }
    if value == 0 {
        return Some(0.0);
    }
    value = value << 1 | has_more as u64;
    power -= 1;
    // Two steps, so that neither factor is out of range before the product is.
    let first = power.clamp(-1000, 1000);
    let second = (power - first).clamp(-1000, 1000);
    Some(value as f64 * 2f64.powi(first as i32) * 2f64.powi(second as i32))
}
