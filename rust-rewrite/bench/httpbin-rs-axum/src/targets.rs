//! Decides whether /redirect-to may send a client to a target: internal
//! addresses and hosts, other schemes and malformed targets are refused.
//! `split_url` follows Python's `urllib.parse.urlsplit`, which httpbin uses.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const BLOCKED_HOST_SUFFIXES: &[&str] = &[
    "localhost", "internal", "local", "localdomain", "nip.io", "sslip.io", "xip.io",
    "localtest.me", "lvh.me",
];
const BLOCKED_HOST_NAMES: &[&str] = &["metadata", "instance-data"];

const INTERNAL_V4: &[(u32, u32)] = &[
    (0x7f00_0000, 8), (0x0a00_0000, 8), (0xac10_0000, 12), (0xc0a8_0000, 16),
    (0xa9fe_0000, 16), (0xe000_0000, 4), (0x0000_0000, 8), (0x6440_0000, 10),
    (0xc000_0000, 24), (0xc612_0000, 15), (0xf000_0000, 4),
];
const INTERNAL_V6: &[(u128, u32)] = &[
    (1, 128),
    (0, 128),
    (0xfc00 << 112, 7),
    (0xfe80 << 112, 10),
    (0xff00 << 112, 8),
    (0xfec0 << 112, 10),
    ((0x0064 << 112) | (0xff9b << 96) | (0x0001 << 80), 48),
];
const EMBEDDED_V4: &[(u128, u32)] = &[((0x0064 << 112) | (0xff9b << 96), 96), (0, 96)];

/// The parts of `urlsplit` httpbin reads.
pub struct SplitUrl {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

fn is_scheme_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "+-.".contains(c)
}

/// The `^([A-Za-z][A-Za-z0-9+.-]*):` scheme of a target, if any.
fn scheme_prefix(target: &str) -> Option<&str> {
    let i = target.find(':')?;
    let scheme = &target[..i];
    let first = scheme.chars().next()?;
    (first.is_ascii_alphabetic() && scheme.chars().all(is_scheme_char)).then_some(scheme)
}

/// `urllib.parse.urlsplit`, or None where it raises ValueError.
pub fn split_url(url: &str) -> Option<SplitUrl> {
    let url = url.trim_start_matches(|c: char| c <= ' ');
    let url: String = url.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let mut rest = url.as_str();
    let mut scheme = String::new();
    if let Some(s) = scheme_prefix(rest) {
        scheme = s.to_ascii_lowercase();
        rest = &rest[s.len() + 1..];
    }
    let mut netloc = String::new();
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        netloc = after[..end].to_string();
        rest = &after[end..];
        let open = netloc.contains('[');
        let close = netloc.contains(']');
        if open != close {
            return None;
        }
        if open && !bracketed_netloc_ok(&netloc) {
            return None;
        }
    }
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    Some(SplitUrl {
        scheme,
        netloc,
        path: path.to_string(),
        query: query.to_string(),
        fragment: fragment.to_string(),
    })
}

fn bracketed_netloc_ok(netloc: &str) -> bool {
    let host_and_port = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let Some((before, bracketed)) = host_and_port.split_once('[') else {
        return true;
    };
    if !before.is_empty() {
        return false;
    }
    let (host, port) = bracketed.split_once(']').unwrap_or((bracketed, ""));
    if !port.is_empty() && !port.starts_with(':') {
        return false;
    }
    if host.starts_with('v') {
        return regex_ipvfuture(host);
    }
    let address = host.split('%').next().unwrap_or("");
    address.parse::<Ipv6Addr>().is_ok()
}

fn regex_ipvfuture(host: &str) -> bool {
    let Some(rest) = host.strip_prefix('v') else { return false };
    let Some((hex, tail)) = rest.split_once('.') else { return false };
    !hex.is_empty()
        && hex.chars().all(|c| c.is_ascii_hexdigit())
        && !tail.is_empty()
        && tail.chars().all(|c| c.is_ascii_alphanumeric() || "-._~!$&'()*+,;=:".contains(c))
}

/// `SplitResult.hostname`: lower-cased, without brackets, port or userinfo.
pub fn hostname(netloc: &str) -> String {
    let host = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = if let Some((_, rest)) = host.split_once('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    host.to_lowercase()
}

/// Whether a target parses as a URL by the rules Go applies.
fn is_url(target: &str) -> bool {
    let Some(parts) = split_url(target) else { return false };
    let bytes = target.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'%'
            && !(i + 2 < bytes.len() && bytes[i + 1].is_ascii_hexdigit() && bytes[i + 2].is_ascii_hexdigit())
        {
            return false;
        }
    }
    let after_at = parts.netloc.rsplit_once('@').map_or(parts.netloc.as_str(), |(_, h)| h);
    let after_bracket = after_at.rsplit_once(']').map_or(after_at, |(_, p)| p);
    let port = after_bracket.split_once(':').map_or("", |(_, p)| p);
    if !port.is_empty() && !port.chars().all(char::is_numeric) {
        return false;
    }
    scheme_prefix(target).is_some() || !target.split('/').next().unwrap_or("").contains(':')
}

/// Why a target must not be used as a redirect target, or None.
pub fn unsafe_redirect_target(target: &str) -> Option<&'static str> {
    if target.chars().any(|c| c < ' ' || c == '\x7f' || c == '\\' || c == ' ') {
        return Some("redirect target contains a control character, space or backslash");
    }
    if !is_url(target) {
        return Some("invalid redirect target");
    }
    let prefix = scheme_prefix(target);
    let scheme = prefix.map(str::to_ascii_lowercase).unwrap_or_default();
    if !matches!(scheme.as_str(), "" | "http" | "https") {
        return Some("only http and https redirect targets are allowed");
    }
    let rest = match prefix {
        Some(p) => &target[p.len() + 1..],
        None => target,
    };
    if !scheme.is_empty() && !rest.starts_with('/') {
        return Some("redirect target must use //host form");
    }
    let parts = split_url(target)?;
    let netloc = if rest.starts_with("//") { parts.netloc.as_str() } else { "" };
    let host_and_port = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    if host_and_port.is_empty() && (!scheme.is_empty() || target.starts_with("//")) {
        return Some("redirect target has a scheme or // but no host");
    }
    if host_and_port.chars().any(|c| c > '~' || c == '%') {
        return Some("redirect target host must be plain ASCII (use punycode)");
    }
    let mut host = if host_and_port.is_empty() { String::new() } else { hostname(&parts.netloc) };
    if host.ends_with('.') {
        host.pop();
    }
    if host.is_empty() {
        return None;
    }
    if internal_host_name(&host) {
        return Some("redirect target is an internal host name");
    }
    if parse_host_address(&host).is_some_and(internal_address) {
        return Some("redirect target is an internal address");
    }
    None
}

pub fn parse_allowed_domains(value: &str) -> BTreeSet<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_string)
        .collect()
}

/// With an allowlist, an absolute target's host must be on it. Every target
/// must be absolute or root-relative.
pub fn redirect_allowed(target: &str, allowed: &BTreeSet<String>) -> bool {
    let Some(parts) = split_url(target) else { return false };
    let host = parts.netloc.rsplit_once('@').map_or(parts.netloc.as_str(), |(_, h)| h);
    let host = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    if !allowed.is_empty() && !host.is_empty() {
        return allowed.contains(host);
    }
    !parts.scheme.is_empty() || parts.path.starts_with('/')
}

pub fn forbidden_redirect_message(allowed: &BTreeSet<String>) -> String {
    if allowed.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = allowed.iter().map(|d| format!("- {}", d)).collect();
    format!(
        "Forbidden redirect URL. Please be careful with this link.\n\nAllowed redirect destinations:\n{}",
        lines.join("\n")
    )
}

fn internal_host_name(host: &str) -> bool {
    BLOCKED_HOST_NAMES.contains(&host)
        || BLOCKED_HOST_SUFFIXES
            .iter()
            .any(|s| host == *s || host.ends_with(&format!(".{}", s)))
}

/// An IP literal in every form clients accept, including inet_aton
/// shorthand (decimal, hex, octal, fewer than four parts).
fn parse_host_address(host: &str) -> Option<IpAddr> {
    if let Ok(v4) = host.parse::<Ipv4Addr>() {
        return Some(IpAddr::V4(v4));
    }
    if let Ok(v6) = host.split('%').next().unwrap_or("").parse::<Ipv6Addr>() {
        if host.contains(':') {
            return Some(IpAddr::V6(v6));
        }
    }
    parse_loose_ipv4(host).map(IpAddr::V4)
}

fn parse_loose_ipv4(host: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() > 4 {
        return None;
    }
    let mut values = Vec::with_capacity(parts.len());
    for part in parts {
        let part = if part.eq_ignore_ascii_case("0x") { "0" } else { part };
        values.push(parse_c_number(part)?);
    }
    let last = values.len() - 1;
    let mut number: u32 = 0;
    for (i, &value) in values[..last].iter().enumerate() {
        if value > 0xff {
            return None;
        }
        number |= value << (24 - 8 * i);
    }
    let limit: u64 = 1u64 << (32 - 8 * last);
    if values[last] as u64 >= limit {
        return None;
    }
    Some(Ipv4Addr::from(number | values[last]))
}

/// An unsigned 32-bit number as C and Go read one: 0x, 0o and 0b prefixes,
/// a leading 0 for octal, underscores between digits.
fn parse_c_number(text: &str) -> Option<u32> {
    if text.is_empty() || !underscores_ok(text) {
        return None;
    }
    let mut digits = text;
    let mut base = 10;
    if let Some(after) = text.strip_prefix('0') {
        let prefix = after.chars().next().map(|c| c.to_ascii_lowercase());
        match prefix {
            Some(p @ ('b' | 'o' | 'x')) if text.len() >= 3 => {
                digits = &text[2..];
                base = match p { 'b' => 2, 'o' => 8, _ => 16 };
            }
            _ => {
                digits = after;
                base = 8;
            }
        }
    }
    let digits = digits.replace('_', "");
    if digits.is_empty() {
        return Some(0);
    }
    let allowed = &"0123456789abcdef"[..base as usize];
    if !digits.to_ascii_lowercase().chars().all(|c| allowed.contains(c)) {
        return None;
    }
    let value = u64::from_str_radix(&digits, base).ok()?;
    u32::try_from(value).ok()
}

fn underscores_ok(text: &str) -> bool {
    if !text.contains('_') {
        return true;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut saw = '^';
    let mut i = 0;
    let mut is_hex = false;
    if chars.len() >= 2 && chars[0] == '0' && "box".contains(chars[1].to_ascii_lowercase()) {
        i = 2;
        saw = '0';
        is_hex = chars[1].to_ascii_lowercase() == 'x';
    }
    for &c in &chars[i..] {
        if c.is_ascii_digit() || (is_hex && "abcdef".contains(c.to_ascii_lowercase())) {
            saw = '0';
        } else if c == '_' {
            if saw != '0' {
                return false;
            }
            saw = '_';
        } else if saw == '_' {
            return false;
        } else {
            saw = '!';
        }
    }
    saw != '_'
}

fn in_v4(addr: u32, (network, prefix): (u32, u32)) -> bool {
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    addr & mask == network
}

fn in_v6(addr: u128, (network, prefix): (u128, u32)) -> bool {
    let mask = if prefix == 0 { 0 } else { u128::MAX << (128 - prefix) };
    addr & mask == network
}

fn internal_address(address: IpAddr) -> bool {
    let address = match address {
        IpAddr::V6(v6) => {
            let bits = u128::from(v6);
            if bits >> 32 == 0xffff {
                IpAddr::V4(Ipv4Addr::from(bits as u32))
            } else if EMBEDDED_V4.iter().any(|&n| in_v6(bits, n)) {
                IpAddr::V4(Ipv4Addr::from(bits as u32))
            } else {
                IpAddr::V6(v6)
            }
        }
        v4 => v4,
    };
    match address {
        IpAddr::V4(v4) => INTERNAL_V4.iter().any(|&n| in_v4(u32::from(v4), n)),
        IpAddr::V6(v6) => INTERNAL_V6.iter().any(|&n| in_v6(u128::from(v6), n)),
    }
}
