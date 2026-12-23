//! URLs as `urllib.parse` takes them apart, and Werkzeug's two spellings of them.

use crate::text::{quote, unquote_except};
use std::net::Ipv6Addr;

#[derive(Clone, Debug)]
pub struct SplitUrl {
    pub scheme: String,
    pub host: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

/// `urlsplit`. `None` is its `ValueError`.
pub fn split(url: &str) -> Option<SplitUrl> {
    let cleaned: String = url
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !['\t', '\r', '\n'].contains(c))
        .collect();
    let mut rest = cleaned.as_str();
    let mut scheme = String::new();
    if let Some((before, after)) = rest.split_once(':') {
        let is_scheme = before.as_bytes().first().map_or(false, |byte| byte.is_ascii_alphabetic())
            && before.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte));
        if is_scheme {
            scheme = before.to_ascii_lowercase();
            rest = after;
        }
    }
    let mut host = "";
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(|c: char| "/?#".contains(c)).unwrap_or(after.len());
        (host, rest) = after.split_at(end);
        if host.contains('[') != host.contains(']') {
            return None;
        }
        if let Some((_, bracketed)) = host.split_once('[') {
            check_bracketed(bracketed.split(']').next().unwrap_or(""))?;
        }
    }
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    Some(SplitUrl {
        scheme,
        host: host.to_string(),
        path: path.to_string(),
        query: query.to_string(),
        fragment: fragment.to_string(),
    })
}

fn check_bracketed(host: &str) -> Option<()> {
    if let Some(future) = host.strip_prefix('v') {
        let (version, address) = future.split_once('.')?;
        let is_valid = !version.is_empty()
            && version.bytes().all(|byte| byte.is_ascii_hexdigit())
            && !address.is_empty();
        return if is_valid { Some(()) } else { None };
    }
    parse_ipv6(host).map(|_| ())
}

/// An IPv6 address, which may have a zone.
pub fn parse_ipv6(host: &str) -> Option<Ipv6Addr> {
    let address = match host.split_once('%') {
        Some((_, zone)) if zone.is_empty() || zone.contains('%') => return None,
        Some((address, _)) => address,
        None => host,
    };
    address.parse().ok()
}

impl SplitUrl {
    /// What follows the user and password.
    fn host_and_port(&self) -> &str {
        self.host.rsplit_once('@').map_or(self.host.as_str(), |(_, host)| host)
    }

    pub fn hostname(&self) -> String {
        let host = self.host_and_port();
        match host.split_once('[') {
            Some((_, bracketed)) => bracketed.split(']').next().unwrap_or("").to_lowercase(),
            None => host.split(':').next().unwrap_or("").to_lowercase(),
        }
    }

    /// `None` is a port that isn't a number up to 65535.
    pub fn port(&self) -> Option<Option<u16>> {
        let host = self.host_and_port();
        let after = host.split_once('[').map_or(host, |(_, bracketed)| {
            bracketed.split_once(']').map_or("", |(_, after)| after)
        });
        let digits = after.split_once(':').map_or("", |(_, port)| port);
        if digits.is_empty() {
            return Some(None);
        }
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok().map(Some)
    }

    fn unsplit(&self) -> String {
        let mut url = String::new();
        if !self.scheme.is_empty() {
            url.push_str(&self.scheme);
            url.push(':');
        }
        if !self.host.is_empty() {
            url.push_str("//");
            url.push_str(&self.host);
            if !self.path.is_empty() && !self.path.starts_with('/') {
                url.push('/');
            }
        } else {
            let has_authority = ["http", "https", "ftp", "file", "ws", "wss"].contains(&self.scheme.as_str());
            if self.path.starts_with("//")
                || has_authority && (self.path.is_empty() || self.path.starts_with('/'))
            {
                url.push_str("//");
            }
        }
        url.push_str(&self.path);
        if !self.query.is_empty() {
            url.push('?');
            url.push_str(&self.query);
        }
        if !self.fragment.is_empty() {
            url.push('#');
            url.push_str(&self.fragment);
        }
        url
    }
}

/// `iri_to_uri`, which a `Location` goes through. `None` is an exception.
pub fn iri_to_uri(url: &str) -> Option<String> {
    let parts = split(url)?;
    let mut host = ascii_host(&parts.hostname())?;
    if host.contains(':') {
        host = format!("[{}]", host);
    }
    if let Some(port) = parts.port()? {
        host.push_str(&format!(":{}", port));
    }
    if let Some((account, _)) = parts.host.rsplit_once('@') {
        let safe = "%!$&'()*+,;=";
        let quoted: Vec<String> =
            account.splitn(2, ':').map(|part| quote(part.as_bytes(), safe)).collect();
        host = format!("{}@{}", quoted.join(":"), host);
    }
    let encoded = SplitUrl {
        scheme: parts.scheme.clone(),
        host,
        path: quote(parts.path.as_bytes(), "%!$&'()*+,/:;=@"),
        query: quote(parts.query.as_bytes(), "%!$&'()*+,/:;=?@"),
        fragment: quote(parts.fragment.as_bytes(), "%!#$&'()*+,/:;=?@"),
    };
    Some(encoded.unsplit())
}

/// The `idna` codec. Only its rules for the length of the labels apply to plain ASCII. Other labels
/// are lowercased and put in Punycode, without the rest of Nameprep.
pub fn ascii_host(host: &str) -> Option<String> {
    let mut labels = Vec::new();
    for label in host.split('.') {
        let encoded =
            if label.is_ascii() { label.to_string() } else { format!("xn--{}", punycode(label)?) };
        if encoded.len() > 63 {
            return None;
        }
        labels.push(encoded);
    }
    let has_empty = labels.iter().rev().skip(1).any(|label| label.is_empty());
    if has_empty { None } else { Some(labels.join(".")) }
}

/// RFC 3492.
fn punycode(label: &str) -> Option<String> {
    let points: Vec<u32> = label.to_lowercase().chars().map(|c| c as u32).collect();
    let mut out: String = label.to_lowercase().chars().filter(|c| c.is_ascii()).collect();
    let basic = out.len() as u32;
    let mut done = basic;
    if basic > 0 {
        out.push('-');
    }
    let (mut point, mut delta, mut bias) = (128u32, 0u32, 72u32);
    while (done as usize) < points.len() {
        let next = points.iter().copied().filter(|&other| other >= point).min()?;
        delta = delta.checked_add((next - point).checked_mul(done + 1)?)?;
        point = next;
        for &other in &points {
            if other < point {
                delta = delta.checked_add(1)?;
            }
            if other != point {
                continue;
            }
            let mut rest = delta;
            let mut place = 36;
            loop {
                let threshold = if place <= bias { 1 } else { (place - bias).min(26) };
                if rest < threshold {
                    break;
                }
                let base = 36 - threshold;
                out.push(punycode_digit(threshold + (rest - threshold) % base));
                rest = (rest - threshold) / base;
                place += 36;
            }
            out.push(punycode_digit(rest));
            // The bias adapts to the size of the last delta.
            let mut scaled = if done == basic { delta / 700 } else { delta / 2 };
            scaled += scaled / (done + 1);
            bias = 0;
            while scaled > 455 {
                scaled /= 35;
                bias += 36;
            }
            bias += 36 * scaled / (scaled + 38);
            delta = 0;
            done += 1;
        }
        delta += 1;
        point += 1;
    }
    Some(out)
}

fn punycode_digit(value: u32) -> char {
    (if value < 26 { b'a' + value as u8 } else { b'0' + (value - 26) as u8 }) as char
}

/// `uri_to_iri` for a path: what can be shown is decoded, but not what would change its meaning.
pub fn shown_path(path: &str) -> String {
    unquote_except(path, |byte| byte <= b' ' || byte == 0x7f || b"%/?#".contains(&byte))
}

/// The same for a query.
pub fn shown_query(query: &str) -> String {
    unquote_except(query, |byte| byte <= b' ' || byte == 0x7f || b"%&=+#".contains(&byte))
}
