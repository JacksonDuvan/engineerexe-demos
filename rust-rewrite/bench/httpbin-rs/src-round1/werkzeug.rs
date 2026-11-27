//! Ports of the Werkzeug 3.1 pieces httpbin relies on: the ordered `Headers`
//! structure, status phrases, HTML error pages, header parsing helpers,
//! cookies, `Authorization` and multipart form parsing.

use regex::Regex;
use std::sync::OnceLock;

use crate::urls::{quote, unquote_charset};

/// Werkzeug's `Headers`: an ordered list of (name, value).
#[derive(Clone, Debug, Default)]
pub struct Headers(pub Vec<(String, String)>);

impl Headers {
    pub fn new() -> Headers {
        Headers(Vec::new())
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        let k = key.to_lowercase();
        self.0.iter().find(|(n, _)| n.to_lowercase() == k).map(|(_, v)| v.as_str())
    }
    pub fn get_all(&self, key: &str) -> Vec<String> {
        let k = key.to_lowercase();
        self.0.iter().filter(|(n, _)| n.to_lowercase() == k).map(|(_, v)| v.clone()).collect()
    }
    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
    pub fn add(&mut self, key: &str, value: &str) {
        self.0.push((key.to_string(), value.to_string()));
    }
    /// `headers[key] = value`: replace the first occurrence (and its name
    /// spelling), drop the others, or append.
    pub fn set(&mut self, key: &str, value: &str) {
        let k = key.to_lowercase();
        if let Some(idx) = self.0.iter().position(|(n, _)| n.to_lowercase() == k) {
            self.0[idx] = (key.to_string(), value.to_string());
            let mut i = idx + 1;
            while i < self.0.len() {
                if self.0[i].0.to_lowercase() == k {
                    self.0.remove(i);
                } else {
                    i += 1;
                }
            }
        } else {
            self.0.push((key.to_string(), value.to_string()));
        }
    }
    pub fn remove(&mut self, key: &str) {
        let k = key.to_lowercase();
        self.0.retain(|(n, _)| n.to_lowercase() != k);
    }
}

pub fn http_status_name(code: i128) -> Option<&'static str> {
    Some(match code {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        306 => "Switch Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Request Entity Too Large",
        414 => "Request URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Requested Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        449 => "Retry With",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Failed",
        _ => return None,
    })
}

/// The status line text Werkzeug gives an int status.
pub fn status_line(code: &str, value: i128) -> String {
    match http_status_name(value) {
        Some(name) if value.to_string() == code => format!("{} {}", code, name.to_uppercase()),
        _ => format!("{} UNKNOWN", code),
    }
}

fn exception_description(code: u16) -> &'static str {
    match code {
        400 => "The browser (or proxy) sent a request that this server could not understand.",
        404 => "The requested URL was not found on the server. If you entered the URL manually please check your spelling and try again.",
        405 => "The method is not allowed for the requested URL.",
        413 => "The data value transmitted exceeds the capacity limit.",
        416 => "The server cannot provide the requested range.",
        500 => "The server encountered an internal error and was unable to complete your request. Either the server is overloaded or there is an error in the application.",
        501 => "The server does not support the action requested by the browser.",
        _ => "",
    }
}

/// `markupsafe.escape`.
pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('>', "&gt;")
        .replace('<', "&lt;")
        .replace('\'', "&#39;")
        .replace('"', "&#34;")
}

/// The body of a Werkzeug `HTTPException`.
pub fn exception_body(code: u16) -> String {
    let name = http_status_name(code as i128).unwrap_or("Unknown Error");
    format!(
        "<!doctype html>\n<html lang=en>\n<title>{} {}</title>\n<h1>{}</h1>\n<p>{}</p>\n",
        code,
        html_escape(name),
        html_escape(name),
        html_escape(exception_description(code))
    )
}

/// The body of `werkzeug.utils.redirect`.
pub fn redirect_body(location: &str) -> String {
    let l = html_escape(location);
    format!(
        "<!doctype html>\n<html lang=en>\n<title>Redirecting...</title>\n<h1>Redirecting...</h1>\n<p>You should be redirected automatically to the target URL: <a href=\"{}\">{}</a>. If not, click the link.\n",
        l, l
    )
}

pub const TOKEN_CHARS: &str = "!#$%&'*+-.0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ^_`abcdefghijklmnopqrstuvwxyz|~";

/// `quote_header_value`.
pub fn quote_header_value(value: &str, allow_token: bool) -> String {
    if value.is_empty() {
        return "\"\"".into();
    }
    if allow_token && value.chars().all(|c| TOKEN_CHARS.contains(c)) {
        return value.to_string();
    }
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `unquote_header_value`.
pub fn unquote_header_value(value: &str) -> String {
    if value.chars().count() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner: Vec<char> = value.chars().collect();
        let inner = &inner[1..inner.len() - 1];
        let mut out = String::new();
        let mut i = 0;
        while i < inner.len() {
            // _unslash_re = r"\\(.)" with re.A: "." does not match "\n"
            if inner[i] == '\\' && i + 1 < inner.len() && inner[i + 1] != '\n' {
                out.push(inner[i + 1]);
                i += 2;
            } else {
                out.push(inner[i]);
                i += 1;
            }
        }
        return out;
    }
    value.to_string()
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

static PARAM_KEY: OnceLock<Regex> = OnceLock::new();
static PARAM_TOKEN: OnceLock<Regex> = OnceLock::new();
static PARAM_DELIM: OnceLock<Regex> = OnceLock::new();
static PARAM_MARK: OnceLock<Regex> = OnceLock::new();
static CHARSET_VALUE: OnceLock<Regex> = OnceLock::new();

const W: &str = r"[A-Za-z0-9_!#$%&'*+\-.^`|~]";

fn charset_value_re() -> &'static Regex {
    re(
        &CHARSET_VALUE,
        r"^([A-Za-z0-9_!#$%&*+\-.^`|~]*)'[A-Za-z0-9_!#$%&*+\-.^`|~]*'([A-Za-z0-9_!#$%&'*+\-.^`|~]+)$",
    )
}

/// `parse_options_header`. Options keep their first-insertion order.
pub fn parse_options_header(value: Option<&str>) -> (String, Vec<(String, String)>) {
    let value = match value {
        None => return (String::new(), Vec::new()),
        Some(v) => v,
    };
    let (v, rest) = match value.split_once(';') {
        Some((a, b)) => (a, b),
        None => (value, ""),
    };
    let v = v.trim_matches(|c| c == ' ' || c == '\t');
    let rest = rest.trim_matches(|c| c == ' ' || c == '\t');
    if v.is_empty() || rest.is_empty() {
        return (v.to_string(), Vec::new());
    }
    let key_re = re(&PARAM_KEY, &format!(r"^({}+)=", W));
    let tok_re = re(&PARAM_TOKEN, &format!(r"^{}+", W));
    let delim_re = re(&PARAM_DELIM, r";[ \t]*");
    let mut parts: Vec<(String, String)> = Vec::new();
    let mut pos = 0;
    let len = rest.len();
    while pos < len {
        if let Some(m) = key_re.captures(&rest[pos..]) {
            let pk = m.get(1).unwrap().as_str().to_lowercase();
            pos += m.get(0).unwrap().end();
            if let Some(mv) = tok_re.find(&rest[pos..]) {
                parts.push((pk, mv.as_str().to_string()));
            } else if rest[pos..].starts_with('"') {
                let b = rest.as_bytes();
                let mut q = pos + 1;
                let mut found = false;
                while q < len {
                    if rest[q..].starts_with("\\\\") || rest[q..].starts_with("\\\"") {
                        q += 2;
                    } else if b[q] == b'"' {
                        q += 1;
                        parts.push((pk.clone(), rest[pos..q].to_string()));
                        pos = q;
                        found = true;
                        break;
                    } else {
                        q += rest[q..].chars().next().unwrap().len_utf8();
                    }
                }
                if !found {
                    break;
                }
            }
        }
        if pos > len {
            break;
        }
        match delim_re.find(&rest[pos..]) {
            Some(m) => pos += m.end(),
            None => break,
        }
    }
    let mark_re = re(&PARAM_MARK, r"(?:\*([0-9]+))?(\*)?$");
    let mut options: Vec<(String, String)> = Vec::new();
    let mut continuations: Vec<(String, Vec<String>)> = Vec::new();
    let mut cont_enc: Vec<(String, String)> = Vec::new();
    for (pk0, pv0) in parts {
        let mut pk = pk0;
        let mut pv = pv0;
        let mut encoding: Option<String> = None;
        let mut has_continuation = false;
        let mut has_charset = false;
        if let Some(m) = mark_re.captures(&pk) {
            let whole = m.get(0).unwrap();
            if whole.end() > whole.start() {
                has_continuation = m.get(1).is_some();
                has_charset = m.get(2).is_some();
                pk = pk[..whole.start()].to_string();
            }
        }
        if has_charset {
            if let Some(m) = charset_value_re().captures(&pv) {
                encoding = Some(m.get(1).unwrap().as_str().to_lowercase());
                pv = m.get(2).unwrap().as_str().to_string();
            }
            if encoding.as_deref().map(|e| e.is_empty()).unwrap_or(true) && has_continuation {
                encoding = cont_enc.iter().find(|(k, _)| *k == pk).map(|(_, e)| e.clone());
            }
            if let Some(e) = &encoding {
                if ["ascii", "us-ascii", "utf-8", "iso-8859-1"].contains(&e.as_str()) {
                    pv = unquote_charset(&pv, e);
                }
            }
        } else {
            pv = unquote_header_value(&pv).replace("%22", "\"");
        }
        if has_continuation {
            options.retain(|(k, _)| *k != pk);
            if let Some(c) = continuations.iter_mut().find(|(k, _)| *k == pk) {
                c.1.push(pv);
            } else {
                continuations.push((pk.clone(), vec![pv]));
            }
            if let Some(e) = encoding {
                if !e.is_empty() {
                    if let Some(c) = cont_enc.iter_mut().find(|(k, _)| *k == pk) {
                        c.1 = e;
                    } else {
                        cont_enc.push((pk.clone(), e));
                    }
                }
            }
        } else {
            if continuations.iter().any(|(k, _)| *k == pk) {
                continuations.retain(|(k, _)| *k != pk);
                cont_enc.retain(|(k, _)| *k != pk);
            }
            if let Some(o) = options.iter_mut().find(|(k, _)| *k == pk) {
                o.1 = pv;
            } else {
                options.push((pk, pv));
            }
        }
    }
    for (k, vs) in continuations {
        let joined = vs.concat();
        if let Some(o) = options.iter_mut().find(|(ok, _)| *ok == k) {
            o.1 = joined;
        } else {
            options.push((k, joined));
        }
    }
    (v.to_string(), options)
}

pub fn opt<'a>(options: &'a [(String, String)], key: &str) -> Option<&'a str> {
    options.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// `parse_list_header`.
pub fn parse_list_header(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut item = String::new();
    let mut escape = false;
    let mut quote = false;
    for ch in value.chars() {
        if escape {
            escape = false;
            item.push(ch);
            continue;
        }
        if quote {
            if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                quote = false;
            }
            item.push(ch);
            continue;
        }
        if ch == ',' {
            items.push(std::mem::take(&mut item));
            continue;
        }
        if ch == '"' {
            quote = true;
        }
        item.push(ch);
    }
    if quote {
        return Vec::new();
    }
    items.push(item);
    items
        .iter()
        .map(|i| i.trim_matches(|c| c == ' ' || c == '\t'))
        .filter(|i| !i.is_empty())
        .map(unquote_header_value)
        .collect()
}

/// `parse_dict_header`; a None value is a key without "=".
pub fn parse_dict_header(value: &str) -> Vec<(String, Option<String>)> {
    let mut result: Vec<(String, Option<String>)> = Vec::new();
    let mut put = |k: String, v: Option<String>| {
        if let Some(e) = result.iter_mut().find(|(ek, _)| *ek == k) {
            e.1 = v;
        } else {
            result.push((k, v));
        }
    };
    for item in parse_list_header(value) {
        let (key, has_value, val) = match item.split_once('=') {
            Some((k, v)) => (k.to_string(), true, v.to_string()),
            None => (item.clone(), false, String::new()),
        };
        let mut key = key.trim_matches(|c| c == ' ' || c == '\t').to_string();
        if key.is_empty() {
            continue;
        }
        if !has_value {
            put(key, None);
            continue;
        }
        let mut val = val.trim_matches(|c| c == ' ' || c == '\t').to_string();
        if key.ends_with('*') {
            key.pop();
            let mut encoding: Option<String> = None;
            if let Some(m) = charset_value_re().captures(&val) {
                encoding = Some(m.get(1).unwrap().as_str().to_lowercase());
                val = m.get(2).unwrap().as_str().to_string();
            }
            if let Some(e) = &encoding {
                if ["ascii", "us-ascii", "utf-8", "iso-8859-1"].contains(&e.as_str()) {
                    val = unquote_charset(&val, e);
                }
            }
        }
        put(key, Some(unquote_header_value(&val)));
    }
    result
}

/// Werkzeug's `Authorization`.
#[derive(Debug, Clone)]
pub struct Authorization {
    pub kind: String,
    pub params: Vec<(String, Option<String>)>,
    #[allow(dead_code)]
    pub token: Option<String>,
}

impl Authorization {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == key).and_then(|(_, v)| v.as_deref())
    }
    /// `key in auth` (the key is present, even with a None value).
    pub fn has(&self, key: &str) -> bool {
        self.params.iter().any(|(k, _)| k == key)
    }
}

/// CPython's `binascii.a2b_base64(s, strict_mode=strict)`.
pub fn a2b_base64(data: &[u8], strict: bool) -> Result<Vec<u8>, ()> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::new();
    if strict && !data.is_empty() && data[0] == b'=' {
        return Err(());
    }
    let mut quad_pos = 0;
    let mut leftchar: u8 = 0;
    let mut pads = 0;
    let mut padding_started = false;
    for (i, &c) in data.iter().enumerate() {
        if c == b'=' {
            padding_started = true;
            if strict && quad_pos == 0 {
                return Err(());
            }
            if quad_pos >= 2 {
                pads += 1;
                if quad_pos + pads >= 4 {
                    if strict && i + 1 < data.len() {
                        return Err(());
                    }
                    return Ok(out);
                }
            }
            continue;
        }
        let v = match val(c) {
            Some(v) => v,
            None => {
                if strict {
                    return Err(());
                }
                continue;
            }
        };
        if strict && padding_started {
            return Err(());
        }
        pads = 0;
        match quad_pos {
            0 => {
                quad_pos = 1;
                leftchar = v;
            }
            1 => {
                quad_pos = 2;
                out.push((leftchar << 2) | (v >> 4));
                leftchar = v & 0x0f;
            }
            2 => {
                quad_pos = 3;
                out.push((leftchar << 4) | (v >> 2));
                leftchar = v & 0x03;
            }
            _ => {
                quad_pos = 0;
                out.push((leftchar << 6) | v);
                leftchar = 0;
            }
        }
    }
    if quad_pos != 0 {
        return Err(());
    }
    Ok(out)
}

pub fn b64encode(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(T[(b[2] & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Outcome of `Authorization.from_header`: Err(()) when Python would raise
/// an uncaught exception (a non-ASCII Basic credential string).
pub fn parse_authorization(value: Option<&str>) -> Result<Option<Authorization>, ()> {
    let value = match value {
        None => return Ok(None),
        Some(v) if v.is_empty() => return Ok(None),
        Some(v) => v,
    };
    let (scheme, rest) = match value.split_once(' ') {
        Some((a, b)) => (a, b),
        None => (value, ""),
    };
    let scheme = scheme.to_lowercase();
    let rest = rest.trim_matches(|c| c == ' ' || c == '\t');
    if scheme == "basic" {
        // rest is a latin-1 str: non-ASCII raises ValueError, not caught
        if !rest.is_ascii() {
            return Err(());
        }
        let decoded = match a2b_base64(rest.as_bytes(), true) {
            Ok(d) => d,
            Err(_) => return Ok(None),
        };
        let text = match String::from_utf8(decoded) {
            Ok(t) => t,
            Err(_) => return Ok(None),
        };
        let (u, p) = match text.split_once(':') {
            Some((a, b)) => (a.to_string(), b.to_string()),
            None => (text.clone(), String::new()),
        };
        return Ok(Some(Authorization {
            kind: scheme,
            params: vec![("username".into(), Some(u)), ("password".into(), Some(p))],
            token: None,
        }));
    }
    if rest.trim_end_matches('=').contains('=') {
        return Ok(Some(Authorization { kind: scheme, params: parse_dict_header(rest), token: None }));
    }
    Ok(Some(Authorization { kind: scheme, params: Vec::new(), token: Some(rest.to_string()) }))
}

static COOKIE_RE: OnceLock<Regex> = OnceLock::new();
static COOKIE_UNSLASH: OnceLock<regex::bytes::Regex> = OnceLock::new();
static COOKIE_NO_QUOTE: OnceLock<Regex> = OnceLock::new();

/// `werkzeug.sansio.http.parse_cookie`; returns pairs in order.
pub fn parse_cookie(cookie: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if cookie.is_empty() {
        return out;
    }
    let cre = re(
        &COOKIE_RE,
        r#"^[ \t]*([^ \t=";]+)(?:[ \t]*=[ \t]*("(?:[^\\"]|\\.)*"|[^ \t";]*))?[ \t]*(?:;|\z)"#,
    );
    let unslash = COOKIE_UNSLASH.get_or_init(|| regex::bytes::Regex::new(r"(?-u)\\([0-3][0-7]{2}|.)").unwrap());
    let mut pos = 0;
    loop {
        if pos > cookie.len() {
            break;
        }
        let m = cre.captures(&cookie[pos..]);
        match m {
            None => match cookie[pos..].find(';') {
                Some(i) => {
                    pos += i + 1;
                    continue;
                }
                None => break,
            },
            Some(m) => {
                let end = m.get(0).unwrap().end();
                let ck = m.get(1).unwrap().as_str().to_string();
                let mut cv = m.get(2).map(|x| x.as_str().to_string()).unwrap_or_default();
                if cv.len() >= 2 && cv.starts_with('"') && cv.ends_with('"') || cv == "\"" {
                    let inner = if cv.len() >= 2 { &cv[1..cv.len() - 1] } else { "" };
                    let bytes = unslash.replace_all(inner.as_bytes(), |c: &regex::bytes::Captures| {
                        let v = c.get(1).unwrap().as_bytes();
                        if v.len() == 1 {
                            v.to_vec()
                        } else {
                            let n = (v[0] - b'0') as u32 * 64 + (v[1] - b'0') as u32 * 8 + (v[2] - b'0') as u32;
                            vec![n as u8]
                        }
                    });
                    cv = String::from_utf8_lossy(&bytes).into_owned();
                }
                out.push((ck, cv));
                if end == 0 {
                    // an empty match cannot happen (key needs a char); guard anyway
                    break;
                }
                pos += end;
                if pos >= cookie.len() {
                    // the regex matched the end; Python then matches again at
                    // the end and fails, finding no ";" and stopping
                    break;
                }
            }
        }
    }
    out
}

/// `dump_cookie`, the parts httpbin uses.
pub struct CookieAttrs {
    pub path: Option<String>,
    pub domain: Option<String>,
    pub secure: bool,
    pub httponly: bool,
    pub samesite: Option<String>,
    pub expires: Option<String>,
    pub max_age: Option<i64>,
}

impl Default for CookieAttrs {
    fn default() -> Self {
        CookieAttrs { path: Some("/".into()), domain: None, secure: false, httponly: false, samesite: None, expires: None, max_age: None }
    }
}

/// Err when Python would raise (an IDNA error on the domain).
pub fn dump_cookie(key: &str, value: &str, a: &CookieAttrs) -> Result<String, ()> {
    let path = a.path.as_ref().map(|p| quote(p, "%!$&'()*+,/:=@"));
    let domain = match &a.domain {
        Some(d) if !d.is_empty() => {
            let d = d.split(':').next().unwrap().trim_start_matches('.');
            Some(crate::urls::idna_encode(d)?)
        }
        _ => None,
    };
    let no_quote = re(&COOKIE_NO_QUOTE, r"^[A-Za-z0-9_!#$%&'()*+\-./:<=>?@\[\]^`{|}~]*$");
    let v = if no_quote.is_match(value) {
        value.to_string()
    } else {
        let mut s = String::from("\"");
        for &b in value.as_bytes() {
            match b {
                b'"' => s.push_str("\\\""),
                b'\\' => s.push_str("\\\\"),
                0..=0x19 | b',' | b';' | 0x7f..=0xff => s.push_str(&format!("\\{:03o}", b)),
                _ => s.push(b as char),
            }
        }
        s.push('"');
        s
    };
    // a non-ASCII key is sent as its UTF-8 bytes read as latin-1
    let key_latin1: String = key.as_bytes().iter().map(|&b| b as char).collect();
    let mut buf = vec![format!("{}={}", key_latin1, v)];
    if let Some(d) = domain {
        buf.push(format!("Domain={}", d));
    }
    if let Some(e) = &a.expires {
        buf.push(format!("Expires={}", e));
    }
    if let Some(m) = a.max_age {
        buf.push(format!("Max-Age={}", m));
    }
    if a.secure {
        buf.push("Secure".into());
    }
    if a.httponly {
        buf.push("HttpOnly".into());
    }
    if let Some(p) = path {
        buf.push(format!("Path={}", p));
    }
    if let Some(s) = &a.samesite {
        buf.push(format!("SameSite={}", s));
    }
    Ok(buf.join("; "))
}

/// `http_date(timestamp)` / `email.utils.formatdate(usegmt=True)`.
pub fn http_date(ts: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let days = ts.div_euclid(86400);
    let secs = ts.rem_euclid(86400);
    let wd = DAYS[days.rem_euclid(7) as usize];
    // civil from days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        wd,
        d,
        MONTHS[(m - 1) as usize],
        y,
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

pub fn now_unix() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// A parsed multipart part: (name, value or file bytes, filename, content type).
pub enum Part {
    Field(String, String),
    File(String, Vec<u8>, Option<String>),
}

/// Outcome of parsing a multipart body.
pub enum MultipartError {
    /// A ValueError: the form is treated as empty; holds how many body
    /// bytes had been read.
    Value(usize),
    /// RequestEntityTooLarge (413).
    TooLarge,
}

fn find_re(re: &regex::bytes::Regex, data: &[u8], start: usize) -> Option<(usize, usize, bool)> {
    re.captures_at(data, start).map(|c| {
        let m = c.get(0).unwrap();
        let g1 = c.get(1).unwrap().as_bytes();
        (m.start(), m.end(), g1.starts_with(b"--"))
    })
}

/// Werkzeug's `MultiPartParser.parse` over the whole body, fed in 64 KiB
/// chunks as Werkzeug reads it.
pub fn parse_multipart(body: &[u8], boundary: &[u8], max_form_memory: usize, max_parts: usize) -> Result<Vec<Part>, MultipartError> {
    let esc = regex::escape(&String::from_utf8_lossy(boundary));
    // boundary is ASCII (encoded with "ascii" in Werkzeug)
    let lb = r"(?:\r\n|\n|\r)";
    let ws = r"[ \t\x0B\x0C]";
    let preamble_re = regex::bytes::Regex::new(&format!(r"(?-u){}?--{}(--{}*{}?|{}*{})", lb, esc, ws, lb, ws, lb)).unwrap();
    let boundary_re = regex::bytes::Regex::new(&format!(r"(?-u){}--{}(--{}*{}?|{}*{})", lb, esc, ws, lb, ws, lb)).unwrap();
    let blank_re = regex::bytes::Regex::new(r"(?-u)(?:\r\n\r\n|\r\r|\n\n)").unwrap();
    let lb_re = regex::bytes::Regex::new(r"(?-u)^(?:\r\n|\n|\r)").unwrap();

    #[derive(PartialEq, Clone, Copy, Debug)]
    enum St {
        Preamble,
        Part,
        Data,
        DataStart,
        Epilogue,
        Complete,
    }
    let mut state = St::Preamble;
    let mut buffer: Vec<u8> = Vec::new();
    let mut complete = false;
    let mut search_pos = 0usize;
    let mut parts_decoded = 0usize;
    let mut out = Vec::new();
    // current part
    let mut cur_name = String::new();
    let mut cur_filename: Option<String>;
    let mut cur_ct: Option<String> = None;
    let mut cur_charset = String::from("utf-8");
    let mut cur_is_file = false;
    let mut container: Vec<u8> = Vec::new();
    let mut field_size = 0usize;

    let mut chunks: Vec<Option<&[u8]>> = body.chunks(64 * 1024).map(Some).collect();
    chunks.push(None);

    let last_partial = |data: &[u8], blen: usize| -> usize {
        let complete_idx = data.len() as isize - (blen + 4) as isize;
        let last_nl = match data.iter().rposition(|&c| c == b'\n') {
            Some(i) if (i as isize) >= complete_idx => i,
            _ => data.len(),
        };
        let last_cr = match data.iter().rposition(|&c| c == b'\r') {
            Some(i) if (i as isize) >= complete_idx => i,
            _ => data.len(),
        };
        last_nl.min(last_cr)
    };

    let mut consumed = 0usize;
    for chunk in chunks {
        consumed += chunk.map(|c| c.len()).unwrap_or(0);
        match chunk {
            None => complete = true,
            Some(d) => {
                if buffer.len() + d.len() > max_form_memory {
                    return Err(MultipartError::TooLarge);
                }
                buffer.extend_from_slice(d);
            }
        }
        loop {
            // next_event
            enum Ev {
                NeedData,
                Epilogue,
                Other,
                Data(Vec<u8>, bool),
                Start,
            }
            let mut ev = Ev::NeedData;
            match state {
                St::Preamble => {
                    if let Some((s, e, end)) = find_re(&preamble_re, &buffer, search_pos) {
                        state = if end { St::Epilogue } else { St::Part };
                        let _ = s;
                        buffer.drain(..e);
                        ev = Ev::Other;
                        search_pos = 0;
                    } else {
                        search_pos = (buffer.len() as isize - boundary.len() as isize - 8).max(0) as usize;
                    }
                }
                St::Part => {
                    if let Some(m) = blank_re.find_at(&buffer, search_pos) {
                        let header_bytes = buffer[..m.start()].to_vec();
                        let headers_end = (m.start() + m.end()) / 2;
                        buffer.drain(..headers_end);
                        // _parse_headers
                        let cont = regex::bytes::Regex::new(r"(?-u)(?:\r\n|\n|\r)[ \t]").unwrap();
                        let joined = cont.replace_all(&header_bytes, &b" "[..]).into_owned();
                        let mut hdrs = Headers::new();
                        for line in py_splitlines(&joined) {
                            let line = trim_bytes(line);
                            if line.is_empty() {
                                continue;
                            }
                            let text = std::str::from_utf8(line).map_err(|_| MultipartError::Value(consumed))?;
                            let (n, v) = match text.split_once(':') {
                                Some((n, v)) => (n, v),
                                None => (text, ""),
                            };
                            hdrs.add(n.trim_matches(|c| c == ' ' || c == '\t'), v.trim_matches(|c| c == ' ' || c == '\t'));
                        }
                        let cd = match hdrs.get("content-disposition") {
                            Some(c) => c.to_string(),
                            None => return Err(MultipartError::Value(consumed)),
                        };
                        let (_, extra) = parse_options_header(Some(&cd));
                        // name may be None in Python; it becomes the key None
                        cur_name = opt(&extra, "name").unwrap_or("\u{0}None").to_string();
                        cur_filename = opt(&extra, "filename").map(|s| s.to_string());
                        cur_ct = hdrs.get("content-type").map(|s| s.to_string());
                        cur_charset = {
                            let mut cs = String::from("utf-8");
                            if let Some(ct) = hdrs.get("content-type") {
                                if !ct.is_empty() {
                                    let (_, p) = parse_options_header(Some(ct));
                                    let c = opt(&p, "charset").unwrap_or("").to_lowercase();
                                    if ["ascii", "us-ascii", "utf-8", "iso-8859-1"].contains(&c.as_str()) {
                                        cs = c;
                                    }
                                }
                            }
                            cs
                        };
                        cur_is_file = cur_filename.is_some();
                        container.clear();
                        field_size = 0;
                        state = St::DataStart;
                        search_pos = 0;
                        parts_decoded += 1;
                        if parts_decoded > max_parts {
                            return Err(MultipartError::TooLarge);
                        }
                        ev = Ev::Start;
                    } else {
                        search_pos = (buffer.len() as isize - 8).max(0) as usize;
                    }
                }
                St::DataStart | St::Data => {
                    let start = state == St::DataStart;
                    let data_start = if start {
                        lb_re.find(&buffer).map(|m| m.end()).unwrap_or(0)
                    } else {
                        0
                    };
                    let mut needle = b"--".to_vec();
                    needle.extend_from_slice(boundary);
                    let (data_end, del_index, more) = if find_sub(&buffer, &needle).is_none() {
                        let idx = last_partial(&buffer[data_start..], boundary.len()) + data_start;
                        (idx, idx, true)
                    } else {
                        match find_re(&boundary_re, &buffer, 0) {
                            Some((s, e, end)) => {
                                state = if end { St::Epilogue } else { St::Part };
                                (s, e, false)
                            }
                            None => {
                                let idx = last_partial(&buffer[data_start..], boundary.len()) + data_start;
                                (idx, idx, true)
                            }
                        }
                    };
                    let data = if data_end >= data_start { buffer[data_start..data_end].to_vec() } else { Vec::new() };
                    buffer.drain(..del_index.min(buffer.len()));
                    if start {
                        ev = Ev::Data(data, more);
                        if more {
                            state = St::Data;
                        }
                    } else if !data.is_empty() || !more {
                        ev = Ev::Data(data, more);
                    }
                }
                St::Epilogue if complete => {
                    buffer.clear();
                    state = St::Complete;
                    ev = Ev::Epilogue;
                }
                _ => {}
            }
            if complete && matches!(ev, Ev::NeedData) {
                return Err(MultipartError::Value(consumed));
            }
            match ev {
                Ev::NeedData | Ev::Epilogue => break,
                Ev::Other | Ev::Start => {}
                Ev::Data(d, more) => {
                    if !cur_is_file {
                        field_size += d.len();
                        if field_size > max_form_memory {
                            return Err(MultipartError::TooLarge);
                        }
                    }
                    container.extend_from_slice(&d);
                    if !more {
                        if cur_is_file {
                            out.push(Part::File(cur_name.clone(), std::mem::take(&mut container), cur_ct.clone()));
                        } else {
                            let value = match cur_charset.as_str() {
                                "iso-8859-1" => container.iter().map(|&b| b as char).collect(),
                                "ascii" | "us-ascii" => container.iter().map(|&b| if b < 0x80 { b as char } else { '\u{FFFD}' }).collect(),
                                _ => String::from_utf8_lossy(&container).into_owned(),
                            };
                            container.clear();
                            out.push(Part::Field(cur_name.clone(), value));
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

fn find_sub(h: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() || h.len() < n.len() {
        return if n.is_empty() { Some(0) } else { None };
    }
    h.windows(n.len()).position(|w| w == n)
}

fn trim_bytes(b: &[u8]) -> &[u8] {
    let mut s = 0;
    let mut e = b.len();
    while s < e && (b[s] == b' ' || b[s] == b'\t') {
        s += 1;
    }
    while e > s && (b[e - 1] == b' ' || b[e - 1] == b'\t') {
        e -= 1;
    }
    &b[s..e]
}

/// `bytes.splitlines()`: splits on \n, \r, \r\n.
fn py_splitlines(b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\n' || b[i] == b'\r' {
            out.push(&b[start..i]);
            if b[i] == b'\r' && i + 1 < b.len() && b[i + 1] == b'\n' {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    if start < b.len() {
        out.push(&b[start..]);
    }
    out
}
