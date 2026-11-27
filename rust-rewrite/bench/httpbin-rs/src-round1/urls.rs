//! Ports of `urllib.parse` (Python 3.12) and `werkzeug.urls` functions.

pub fn hexval(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// `urllib.parse.quote(s, safe)` for a str (encoded as UTF-8).
pub fn quote(s: &str, safe: &str) -> String {
    quote_bytes(s.as_bytes(), safe)
}

pub fn quote_bytes(b: &[u8], safe: &str) -> String {
    let mut out = String::with_capacity(b.len());
    for &c in b {
        let ch = c as char;
        if c.is_ascii_alphanumeric() || b"_.-~".contains(&c) || (c < 0x80 && safe.contains(ch)) {
            out.push(ch);
        } else {
            out.push_str(&format!("%{:02X}", c));
        }
    }
    out
}

/// `urllib.parse.unquote_to_bytes`.
pub fn unquote_to_bytes(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' && i + 2 < s.len() {
            if let (Some(a), Some(b)) = (hexval(s[i + 1]), hexval(s[i + 2])) {
                out.push(a * 16 + b);
                i += 3;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// Decode UTF-8, re-quoting every invalid byte as `%XX` (Werkzeug's
/// "werkzeug.url_quote" error handler).
pub fn decode_url_quote(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len());
    let mut rest = b;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                out.push_str(s);
                break;
            }
            Err(e) => {
                let good = e.valid_up_to();
                out.push_str(std::str::from_utf8(&rest[..good]).unwrap());
                let bad_len = e.error_len().unwrap_or(rest.len() - good);
                for &c in &rest[good..good + bad_len] {
                    out.push_str(&format!("%{:02X}", c));
                }
                rest = &rest[good + bad_len..];
            }
        }
    }
    out
}

/// Decode UTF-8 with "replace" (U+FFFD per maximal invalid subpart).
pub fn decode_replace(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// `urllib.parse.unquote(s, 'utf-8', errors)` where errors is
/// "werkzeug.url_quote" (`quote_errors = true`) or "replace".
pub fn unquote(s: &str, quote_errors: bool) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let bytes = unquote_to_bytes(s.as_bytes());
    if quote_errors {
        decode_url_quote(&bytes)
    } else {
        decode_replace(&bytes)
    }
}

/// `unquote(s, encoding)` for the charsets `parse_options_header` accepts.
pub fn unquote_charset(s: &str, encoding: &str) -> String {
    let bytes = unquote_to_bytes(s.as_bytes());
    match encoding {
        "utf-8" => decode_replace(&bytes),
        "iso-8859-1" => bytes.iter().map(|&b| b as char).collect(),
        _ => bytes.iter().map(|&b| if b < 0x80 { b as char } else { '\u{FFFD}' }).collect(),
    }
}

/// `urllib.parse.parse_qsl(qs, keep_blank_values=True,
/// errors="werkzeug.url_quote")`.
pub fn parse_qsl(qs: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in qs.split('&') {
        if part.is_empty() {
            continue;
        }
        let (name, value) = match part.split_once('=') {
            Some((n, v)) => (n, v),
            None => (part, ""),
        };
        let name = unquote(&name.replace('+', " "), true);
        let value = unquote(&value.replace('+', " "), true);
        out.push((name, value));
    }
    out
}

const UNSAFE_BYTES_TO_REMOVE: [char; 3] = ['\t', '\r', '\n'];

#[derive(Clone, Debug, Default)]
pub struct SplitResult {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

fn is_scheme_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.'
}

/// `ipaddress.ip_address(text)` acceptance (IPv4 dotted quad without leading
/// zeros, or IPv6 incl. an embedded IPv4 tail and a %scope).
pub fn parse_ip(text: &str) -> Option<std::net::IpAddr> {
    if let Some(v4) = parse_ipv4_strict(text) {
        return Some(std::net::IpAddr::V4(v4));
    }
    let addr = text.split('%').next().unwrap_or("");
    if text.contains('%') {
        let scope = &text[addr.len() + 1..];
        if scope.is_empty() || scope.contains('%') {
            return None;
        }
    }
    addr.parse::<std::net::Ipv6Addr>().ok().map(std::net::IpAddr::V6)
}

pub fn parse_ipv4_strict(text: &str) -> Option<std::net::Ipv4Addr> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut octets = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        if p.len() > 1 && p.starts_with('0') {
            return None;
        }
        let v: u32 = p.parse().ok()?;
        if v > 255 {
            return None;
        }
        octets[i] = v as u8;
    }
    Some(std::net::Ipv4Addr::from(octets))
}

fn check_bracketed_host(host: &str) -> Result<(), ()> {
    if host.starts_with('v') {
        let re = regex::Regex::new(r"(?s)\Av[a-fA-F0-9]+\..+\z").unwrap();
        if !re.is_match(host) {
            return Err(());
        }
        return Ok(());
    }
    match parse_ip(host) {
        Some(std::net::IpAddr::V6(_)) => Ok(()),
        _ => Err(()),
    }
}

fn check_netloc(netloc: &str) -> Result<(), ()> {
    use unicode_normalization::UnicodeNormalization;
    if netloc.is_empty() || netloc.is_ascii() {
        return Ok(());
    }
    let n: String = netloc.replace('@', "").replace(':', "").replace('#', "").replace('?', "");
    let netloc2: String = n.nfkc().collect();
    if n == netloc2 {
        return Ok(());
    }
    for c in ['/', '?', '#', '@', ':'] {
        if netloc2.contains(c) {
            return Err(());
        }
    }
    Ok(())
}

/// `urllib.parse.urlsplit(url)`; Err is a ValueError.
pub fn urlsplit(url: &str) -> Result<SplitResult, ()> {
    let mut url: String = url.trim_start_matches(|c: char| (c as u32) <= 0x20).to_string();
    for b in UNSAFE_BYTES_TO_REMOVE {
        url = url.replace(b, "");
    }
    let mut r = SplitResult::default();
    if let Some(i) = url.find(':') {
        let first = url.chars().next().unwrap();
        if i > 0 && first.is_ascii_alphabetic() && url[..i].chars().all(is_scheme_char) {
            r.scheme = url[..i].to_ascii_lowercase();
            url = url[i + 1..].to_string();
        }
    }
    if url.starts_with("//") {
        let mut delim = url.len();
        for c in ['/', '?', '#'] {
            if let Some(w) = url[2..].find(c) {
                delim = delim.min(w + 2);
            }
        }
        r.netloc = url[2..delim].to_string();
        url = url[delim..].to_string();
        let has_open = r.netloc.contains('[');
        let has_close = r.netloc.contains(']');
        if has_open != has_close {
            return Err(());
        }
        if has_open && has_close {
            let after = r.netloc.split_once('[').unwrap().1;
            let bracketed = after.split_once(']').map(|p| p.0).unwrap_or(after);
            check_bracketed_host(bracketed)?;
        }
    }
    if let Some((u, f)) = url.split_once('#') {
        r.fragment = f.to_string();
        url = u.to_string();
    }
    if let Some((u, q)) = url.split_once('?') {
        r.query = q.to_string();
        url = u.to_string();
    }
    check_netloc(&r.netloc)?;
    r.path = url;
    Ok(r)
}

impl SplitResult {
    fn hostinfo(&self) -> (String, Option<String>) {
        let hostinfo = match self.netloc.rfind('@') {
            Some(i) => &self.netloc[i + 1..],
            None => &self.netloc[..],
        };
        let (hostname, port) = if let Some((_, bracketed)) = hostinfo.split_once('[') {
            let (h, rest) = match bracketed.split_once(']') {
                Some((h, r)) => (h, r),
                None => (bracketed, ""),
            };
            let port = match rest.split_once(':') {
                Some((_, p)) => p,
                None => "",
            };
            (h.to_string(), port.to_string())
        } else {
            match hostinfo.split_once(':') {
                Some((h, p)) => (h.to_string(), p.to_string()),
                None => (hostinfo.to_string(), String::new()),
            }
        };
        (hostname, if port.is_empty() { None } else { Some(port) })
    }

    pub fn hostname(&self) -> Option<String> {
        let (h, _) = self.hostinfo();
        if h.is_empty() {
            return None;
        }
        match h.split_once('%') {
            Some((a, z)) => Some(format!("{}%{}", a.to_lowercase(), z)),
            None => Some(h.to_lowercase()),
        }
    }

    /// `.port`; Err is a ValueError.
    pub fn port(&self) -> Result<Option<u32>, ()> {
        match self.hostinfo().1 {
            None => Ok(None),
            Some(p) => {
                if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) {
                    let trimmed = p.trim_start_matches('0');
                    if trimmed.len() > 5 {
                        return Err(());
                    }
                    let v: u32 = if trimmed.is_empty() { 0 } else { trimmed.parse().unwrap() };
                    if v > 65535 {
                        return Err(());
                    }
                    Ok(Some(v))
                } else {
                    Err(())
                }
            }
        }
    }

    pub fn userinfo(&self) -> (Option<String>, Option<String>) {
        match self.netloc.rfind('@') {
            Some(i) => {
                let userinfo = &self.netloc[..i];
                match userinfo.split_once(':') {
                    Some((u, p)) => (Some(u.to_string()), Some(p.to_string())),
                    None => (Some(userinfo.to_string()), None),
                }
            }
            None => (None, None),
        }
    }
}

const USES_NETLOC: &[&str] = &[
    "", "ftp", "http", "gopher", "nntp", "telnet", "imap", "wais", "file", "mms", "https", "shttp",
    "snews", "prospero", "rtsp", "rtsps", "rtspu", "rsync", "svn", "svn+ssh", "sftp", "nfs", "git",
    "git+ssh", "ws", "wss", "itms-services",
];

/// `urllib.parse.urlunsplit`.
pub fn urlunsplit(scheme: &str, netloc: &str, path: &str, query: &str, fragment: &str) -> String {
    let mut url = path.to_string();
    if !netloc.is_empty() {
        if !url.is_empty() && !url.starts_with('/') {
            url = format!("/{}", url);
        }
        url = format!("//{}{}", netloc, url);
    } else if url.starts_with("//") {
        url = format!("//{}", url);
    } else if !scheme.is_empty() && USES_NETLOC.contains(&scheme) && (url.is_empty() || url.starts_with('/')) {
        url = format!("//{}", url);
    }
    if !scheme.is_empty() {
        url = format!("{}:{}", scheme, url);
    }
    if !query.is_empty() {
        url = format!("{}?{}", url, query);
    }
    if !fragment.is_empty() {
        url = format!("{}#{}", url, fragment);
    }
    url
}

/// Werkzeug `_make_unquote_part`: unquote everything except the escapes of
/// the given characters.
fn unquote_part(value: &str, keep: &[u8]) -> String {
    // Split on runs of %XX escapes for characters in `keep`.
    let b = value.as_bytes();
    let mut out = String::new();
    let mut seg_start = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hexval(b[i + 1]), hexval(b[i + 2])) {
                let v = h * 16 + l;
                if keep.contains(&v) {
                    out.push_str(&unquote(&value[seg_start..i], true));
                    out.push_str(&value[i..i + 3]);
                    i += 3;
                    seg_start = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.push_str(&unquote(&value[seg_start..], true));
    out
}

fn always_unsafe() -> Vec<u8> {
    let mut v: Vec<u8> = (0u8..0x21).collect();
    v.push(0x25);
    v.push(0x7f);
    v
}

/// Python's "idna" codec decode of an ASCII domain, falling back per label.
/// Simplified: punycode labels are decoded, and the round-trip check only
/// compares lower-cased ASCII (no full nameprep), see PORT_NOTES.md.
pub fn decode_idna(domain: &str) -> String {
    if !domain.is_ascii() {
        return domain.to_string();
    }
    let labels: Vec<&str> = domain.split('.').collect();
    let decoded: Vec<String> = labels
        .iter()
        .map(|l| {
            if l.len() >= 4 && l[..4].eq_ignore_ascii_case("xn--") {
                match punycode_decode(&l[4..]) {
                    Some(u) if !u.is_ascii() && punycode_encode(&u.to_lowercase()).map(|e| format!("xn--{}", e)) == Some(l.to_ascii_lowercase()) => u,
                    _ => l.to_string(),
                }
            } else {
                l.to_string()
            }
        })
        .collect();
    decoded.join(".")
}

const BASE: u32 = 36;
const TMIN: u32 = 1;
const TMAX: u32 = 26;
const SKEW: u32 = 38;
const DAMP: u32 = 700;
const INITIAL_BIAS: u32 = 72;
const INITIAL_N: u32 = 128;

fn adapt(mut delta: u32, numpoints: u32, first: bool) -> u32 {
    delta = if first { delta / DAMP } else { delta / 2 };
    delta += delta / numpoints;
    let mut k = 0;
    while delta > ((BASE - TMIN) * TMAX) / 2 {
        delta /= BASE - TMIN;
        k += BASE;
    }
    k + (((BASE - TMIN + 1) * delta) / (delta + SKEW))
}

pub fn punycode_decode(input: &str) -> Option<String> {
    let (basic, rest) = match input.rfind('-') {
        Some(i) => (&input[..i], &input[i + 1..]),
        None => ("", input),
    };
    let mut output: Vec<char> = basic.chars().collect();
    if !basic.is_ascii() {
        return None;
    }
    let mut n = INITIAL_N;
    let mut i: u32 = 0;
    let mut bias = INITIAL_BIAS;
    let bytes: Vec<u8> = rest.bytes().collect();
    let mut pos = 0;
    while pos < bytes.len() {
        let oldi = i;
        let mut w: u32 = 1;
        let mut k = BASE;
        loop {
            let c = *bytes.get(pos)?;
            pos += 1;
            let digit = match c {
                b'a'..=b'z' => c - b'a',
                b'A'..=b'Z' => c - b'A',
                b'0'..=b'9' => c - b'0' + 26,
                _ => return None,
            } as u32;
            i = i.checked_add(digit.checked_mul(w)?)?;
            let t = if k <= bias { TMIN } else if k >= bias + TMAX { TMAX } else { k - bias };
            if digit < t {
                break;
            }
            w = w.checked_mul(BASE - t)?;
            k += BASE;
        }
        let len = output.len() as u32 + 1;
        bias = adapt(i - oldi, len, oldi == 0);
        n = n.checked_add(i / len)?;
        i %= len;
        output.insert(i as usize, char::from_u32(n)?);
        i += 1;
    }
    Some(output.into_iter().collect())
}

pub fn punycode_encode(input: &str) -> Option<String> {
    let chars: Vec<u32> = input.chars().map(|c| c as u32).collect();
    let mut output: String = chars.iter().filter(|&&c| c < 0x80).map(|&c| c as u8 as char).collect();
    let b = output.len() as u32;
    let mut h = b;
    if b > 0 {
        output.push('-');
    }
    let mut n = INITIAL_N;
    let mut delta: u32 = 0;
    let mut bias = INITIAL_BIAS;
    while (h as usize) < chars.len() {
        let m = *chars.iter().filter(|&&c| c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(h + 1)?)?;
        n = m;
        for &c in &chars {
            if c < n {
                delta = delta.checked_add(1)?;
            }
            if c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias { TMIN } else if k >= bias + TMAX { TMAX } else { k - bias };
                    if q < t {
                        break;
                    }
                    let d = t + (q - t) % (BASE - t);
                    output.push(digit_char(d));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                output.push(digit_char(q));
                bias = adapt(delta, h + 1, h == b);
                delta = 0;
                h += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Some(output)
}

fn digit_char(d: u32) -> char {
    if d < 26 { (b'a' + d as u8) as char } else { (b'0' + (d - 26) as u8) as char }
}

/// `werkzeug.urls.uri_to_iri`.
pub fn uri_to_iri(uri: &str) -> String {
    let parts = match urlsplit(uri) {
        Ok(p) => p,
        Err(_) => return uri.to_string(),
    };
    let mut unsafe_ = always_unsafe();
    let path = {
        let mut k = unsafe_.clone();
        k.extend_from_slice(b"/?#");
        unquote_part(&parts.path, &k)
    };
    let query = {
        let mut k = unsafe_.clone();
        k.extend_from_slice(b"&=+#");
        unquote_part(&parts.query, &k)
    };
    let fragment = unquote_part(&parts.fragment, &unsafe_);
    unsafe_.extend_from_slice(b":@/?#");
    let mut netloc = match parts.hostname() {
        Some(h) => decode_idna(&h),
        None => String::new(),
    };
    if netloc.contains(':') {
        netloc = format!("[{}]", netloc);
    }
    if let Ok(Some(port)) = parts.port() {
        netloc = format!("{}:{}", netloc, port);
    }
    let (user, password) = parts.userinfo();
    if let Some(u) = user {
        let mut auth = unquote_part(&u, &unsafe_);
        if let Some(p) = password {
            auth = format!("{}:{}", auth, unquote_part(&p, &unsafe_));
        }
        netloc = format!("{}@{}", auth, netloc);
    }
    urlunsplit(&parts.scheme, &netloc, &path, &query, &fragment)
}

/// `werkzeug.urls.iri_to_uri`; Err is a ValueError (e.g. a bad port).
pub fn iri_to_uri(iri: &str) -> Result<String, ()> {
    let parts = urlsplit(iri)?;
    let path = quote(&parts.path, "%!$&'()*+,/:;=@");
    let query = quote(&parts.query, "%!$&'()*+,/:;=?@");
    let fragment = quote(&parts.fragment, "%!#$&'()*+,/:;=?@");
    let mut netloc = match parts.hostname() {
        Some(h) => idna_encode(&h)?,
        None => String::new(),
    };
    if netloc.contains(':') {
        netloc = format!("[{}]", netloc);
    }
    if let Some(port) = parts.port()? {
        netloc = format!("{}:{}", netloc, port);
    }
    let (user, password) = parts.userinfo();
    if let Some(u) = user {
        let mut auth = quote(&u, "%!$&'()*+,;=");
        if let Some(p) = password {
            auth = format!("{}:{}", auth, quote(&p, "%!$&'()*+,;="));
        }
        netloc = format!("{}@{}", auth, netloc);
    }
    Ok(urlunsplit(&parts.scheme, &netloc, &path, &query, &fragment))
}

/// Python's "idna" codec encode. ASCII labels pass through (with the codec's
/// length checks); non-ASCII labels are lower-cased and punycoded (no full
/// nameprep), see PORT_NOTES.md.
pub fn idna_encode(domain: &str) -> Result<String, ()> {
    if domain.is_ascii() {
        // the codec checks label lengths
        let labels: Vec<&str> = domain.split('.').collect();
        let n = labels.len();
        for (i, l) in labels.iter().enumerate() {
            if l.len() > 63 {
                return Err(());
            }
            if l.is_empty() && i != n - 1 && n > 1 {
                return Err(());
            }
        }
        if domain.is_empty() {
            return Ok(String::new());
        }
        return Ok(domain.to_string());
    }
    let mut out = Vec::new();
    for l in domain.split(|c| c == '.' || c == '\u{3002}' || c == '\u{ff0e}' || c == '\u{ff61}') {
        if l.is_ascii() {
            out.push(l.to_string());
        } else {
            let lower = l.to_lowercase();
            let enc = punycode_encode(&lower).ok_or(())?;
            let label = format!("xn--{}", enc);
            if label.len() > 63 {
                return Err(());
            }
            out.push(label);
        }
    }
    Ok(out.join("."))
}
