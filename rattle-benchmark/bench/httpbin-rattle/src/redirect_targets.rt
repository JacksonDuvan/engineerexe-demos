//! Which targets `/redirect-to` accepts: public hosts over HTTP, and paths.

use crate::text::hex_value;
use crate::urls::{parse_ipv6, split};

const BLOCKED_NAMES: [&str; 2] = ["metadata", "instance-data"];
const BLOCKED_SUFFIXES: [&str; 9] = [
    "localhost",
    "internal",
    "local",
    "localdomain",
    "nip.io",
    "sslip.io",
    "xip.io",
    "localtest.me",
    "lvh.me",
];

/// Networks that aren't on the public internet, as an address and the length of its prefix.
const INTERNAL_V4: [([u8; 4], u32); 11] = [
    ([127, 0, 0, 0], 8),
    ([10, 0, 0, 0], 8),
    ([172, 16, 0, 0], 12),
    ([192, 168, 0, 0], 16),
    ([169, 254, 0, 0], 16),
    ([224, 0, 0, 0], 4),
    ([0, 0, 0, 0], 8),
    ([100, 64, 0, 0], 10),
    ([192, 0, 0, 0], 24),
    ([198, 18, 0, 0], 15),
    ([240, 0, 0, 0], 4),
];
const INTERNAL_V6: [(u128, u32); 5] = [
    (0xfc00 << 112, 7),
    (0xfe80 << 112, 10),
    (0xff00 << 112, 8),
    (0xfec0 << 112, 10),
    (0x64_ff9b_0001 << 80, 48),
];
/// IPv6 networks whose last four bytes are an IPv4 address.
const EMBEDDED_V4: [u128; 3] = [0xffff << 32, 0x64_ff9b << 96, 0];

/// The scheme before the first colon, if it has the form of one, and the text after it.
fn split_scheme(target: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = target.split_once(':')?;
    let is_scheme = scheme.as_bytes().first().map_or(false, |byte| byte.is_ascii_alphabetic())
        && scheme.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+.-".contains(&byte));
    if is_scheme { Some((scheme, rest)) } else { None }
}

fn has_bad_escape(target: &str) -> bool {
    let bytes = target.as_bytes();
    (0..bytes.len()).any(|at| {
        let is_digit = |place: usize| bytes.get(place).map_or(false, |&byte| hex_value(byte).is_some());
        bytes[at] == b'%' && !(is_digit(at + 1) && is_digit(at + 2))
    })
}

fn after_last(text: &str, separator: char) -> &str {
    text.rsplit_once(separator).map_or(text, |(_, after)| after)
}

/// Why the target is refused, if it is.
pub fn unsafe_target(target: &str) -> Option<&'static str> {
    if target.chars().any(|c| c < ' ' || "\x7f\\ ".contains(c)) {
        return Some("redirect target contains a control character, space or backslash");
    }
    const INVALID: Option<&str> = Some("invalid redirect target");
    let Some(parts) = split(target) else { return INVALID };
    let host_and_port = after_last(&parts.host, '@');
    let port = after_last(host_and_port, ']').split_once(':').map_or("", |(_, port)| port);
    let scheme_and_rest = split_scheme(target);
    let has_colon_first = target.split('/').next().unwrap_or("").contains(':');
    if has_bad_escape(target)
        || !port.bytes().all(|byte| byte.is_ascii_digit())
        || scheme_and_rest.is_none() && has_colon_first
    {
        return INVALID;
    }
    let (scheme, rest) = scheme_and_rest.unwrap_or(("", target));
    if !["", "http", "https"].contains(&scheme.to_ascii_lowercase().as_str()) {
        return Some("only http and https redirect targets are allowed");
    }
    if !scheme.is_empty() && !rest.starts_with('/') {
        return Some("redirect target must use //host form");
    }
    let host_and_port = if rest.starts_with("//") { host_and_port } else { "" };
    if host_and_port.is_empty() {
        let needs_host = !scheme.is_empty() || target.starts_with("//");
        return if needs_host { Some("redirect target has a scheme or // but no host") } else { None };
    }
    if host_and_port.chars().any(|c| c > '~' || c == '%') {
        return Some("redirect target host must be plain ASCII (use punycode)");
    }
    let host = parts.hostname();
    let host = host.strip_suffix('.').unwrap_or(&host);
    if host.is_empty() {
        return None;
    }
    if is_internal_name(host) {
        return Some("redirect target is an internal host name");
    }
    if is_internal_address(host) {
        return Some("redirect target is an internal address");
    }
    None
}

/// Whether the target's host is one of the allowed ones. Without a list, any host will do.
pub fn is_allowed(target: &str, allowed: &[String]) -> bool {
    let Some(parts) = split(target) else { return false };
    let host = after_last(&parts.host, '@');
    let host = match host.strip_prefix('[') {
        Some(address) => address.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    if !allowed.is_empty() && !host.is_empty() {
        return allowed.iter().any(|domain| domain == host);
    }
    !parts.scheme.is_empty() || parts.path.starts_with('/')
}

pub fn forbidden_message(allowed: &[String]) -> String {
    if allowed.is_empty() {
        return String::new();
    }
    let mut lines: Vec<String> = allowed.iter().map(|domain| format!("- {}", domain)).collect();
    lines.sort();
    format!(
        "Forbidden redirect URL. Please be careful with this link.\n\nAllowed redirect destinations:\n{}",
        lines.join("\n")
    )
}

/// The domains in the setting `ALLOWED_REDIRECT_DOMAINS`, which commas separate.
pub fn parse_allowed_domains(value: &str) -> Vec<String> {
    let mut domains: Vec<String> = value
        .split(',')
        .map(|domain| domain.trim().to_string())
        .filter(|domain| !domain.is_empty())
        .collect();
    domains.sort();
    domains.dedup();
    domains
}

fn is_internal_name(host: &str) -> bool {
    BLOCKED_NAMES.contains(&host)
        || BLOCKED_SUFFIXES.iter().any(|suffix| {
            host.strip_suffix(suffix).map_or(false, |before| before.is_empty() || before.ends_with('.'))
        })
}

fn is_internal_address(host: &str) -> bool {
    if let Some(address) = parse_ipv6(host) {
        let number = u128::from(address);
        let is_in = |network: u128, length: u32| number >> (128 - length) == network >> (128 - length);
        if EMBEDDED_V4.iter().any(|&network| is_in(network, 96)) {
            // Such an address counts as the IPv4 one, even `::1`.
            return is_internal_v4(number as u32);
        }
        return INTERNAL_V6.iter().any(|&(network, length)| is_in(network, length));
    }
    parse_loose_ipv4(host).map_or(false, is_internal_v4)
}

fn is_internal_v4(number: u32) -> bool {
    INTERNAL_V4.iter().any(|&(network, length)| {
        number >> (32 - length) == u32::from_be_bytes(network) >> (32 - length)
    })
}

/// IPv4 as C's `inet_aton` takes it: fewer than four parts, and octal or hexadecimal ones.
fn parse_loose_ipv4(host: &str) -> Option<u32> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() > 4 {
        return None;
    }
    let last = parts.len() - 1;
    let mut number = 0u64;
    for (at, part) in parts.iter().enumerate() {
        let value = parse_c_number(if part.eq_ignore_ascii_case("0x") { "0" } else { part })?;
        let shift = if at < last { 24 - 8 * at } else { 0 };
        let limit = if at < last { 256 } else { 1u64 << (32 - 8 * last) };
        if value >= limit {
            return None;
        }
        number |= value << shift;
    }
    Some(number as u32)
}

fn parse_c_number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.is_ascii() || !has_good_underscores(text) {
        return None;
    }
    let (digits, base) = match text.as_bytes() {
        [b'0', kind @ (b'b' | b'B' | b'o' | b'O' | b'x' | b'X'), _, ..] => {
            let base = match kind.to_ascii_lowercase() {
                b'b' => 2,
                b'o' => 8,
                _ => 16,
            };
            (&text[2..], base)
        }
        [b'0', ..] => (&text[1..], 8),
        _ => (text, 10),
    };
    let mut value = 0u64;
    for byte in digits.bytes().filter(|&byte| byte != b'_') {
        let digit = hex_value(byte).filter(|&digit| (digit as u64) < base)?;
        value = value * base + digit as u64;
        if value > u32::MAX as u64 {
            return None;
        }
    }
    Some(value)
}

/// Underscores may only separate digits, or follow a prefix such as `0x`.
fn has_good_underscores(text: &str) -> bool {
    if !text.contains('_') {
        return true;
    }
    let bytes = text.as_bytes();
    let has_prefix = bytes[0] == b'0' && bytes.len() >= 2 && b"boxBOX".contains(&bytes[1]);
    let is_hex = has_prefix && bytes[1].eq_ignore_ascii_case(&b'x');
    // What came before: the start, a digit, an underscore or something else.
    let mut last = if has_prefix { '0' } else { '^' };
    for &byte in &bytes[if has_prefix { 2 } else { 0 }..] {
        last = if byte.is_ascii_digit() || is_hex && byte.is_ascii_hexdigit() {
            '0'
        } else if byte == b'_' {
            if last != '0' {
                return false;
            }
            '_'
        } else if last == '_' {
            return false;
        } else {
            '!'
        };
    }
    last != '_'
}
