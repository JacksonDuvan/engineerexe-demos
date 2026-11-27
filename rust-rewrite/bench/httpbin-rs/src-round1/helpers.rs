//! Port of httpbin/helpers.py, httpbin/redirect_targets.py and
//! httpbin/utils.py.

use regex::Regex;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::OnceLock;

use crate::pyfmt::{format_fixed, py_float};
use crate::pyjson::{self, dumps_str, u16s, Json};
use crate::request::{md_get, md_items, md_getlist, AppError, AppResult, MultiDict, Request};
use crate::response::Response;
use crate::urls::{parse_qsl, parse_ip, urlsplit};
use crate::werkzeug::{b64encode, http_status_name};

pub const ASCII_ART: &str = r#"
    -=[ teapot ]=-

       _...._
     .'  _ _ `.
    | ."` ^ `". _,
    \_;`"---"`|//
      |       ;/
      \_     _/
        `"""`
"#;

pub const ROBOT_TXT: &str = "User-agent: *\nDisallow: /deny\n";

pub const ANGRY_ASCII: &str = r#"
          .-''''''-.
        .' _      _ '.
       /   O      O   \
      :                :
      |                |
      :       __       :
       \  .-"`  `"-.  /
        '.          .'
          '-......-'
     YOU SHOULDN'T BE HERE
"#;

const ENV_HEADERS: [&str; 16] = [
    "X-Varnish",
    "X-Request-Start",
    "X-Heroku-Queue-Depth",
    "X-Real-Ip",
    "X-Forwarded-Proto",
    "X-Forwarded-Protocol",
    "X-Forwarded-Ssl",
    "X-Heroku-Queue-Wait-Time",
    "X-Forwarded-For",
    "X-Heroku-Dynos-In-Use",
    "X-Forwarded-Protocol",
    "X-Forwarded-Port",
    "X-Request-Id",
    "Via",
    "Total-Route-Time",
    "Connect-Time",
];

const RENDERABLE_MEDIA_TYPES: [&str; 21] = [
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

pub const TOKEN_CHARS: &str = "!#$%&'*+-.^_`|~0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

fn is_token_char(c: char) -> bool {
    TOKEN_CHARS.contains(c)
}

/// `json_safe(bytes, content_type)`.
pub fn json_safe(data: &[u8], content_type: &str) -> String {
    match std::str::from_utf8(data) {
        Ok(s) => s.to_string(),
        Err(_) => format!("data:{};base64,{}", content_type, b64encode(data)),
    }
}

/// `get_headers()`: (name, value) pairs with the proxy headers removed
/// unless `show_env` is in the query.
pub fn get_headers(req: &Request, args: &MultiDict) -> Vec<(String, String)> {
    let mut headers = req.header_items();
    if md_get(args, "show_env").is_none() {
        headers.retain(|(k, _)| !ENV_HEADERS.contains(&k.as_str()));
    }
    headers
}

pub fn ci_get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    let k = key.to_lowercase();
    pairs.iter().find(|(ik, _)| ik.to_lowercase() == k).map(|(_, v)| v.as_str())
}

fn str_or_list(values: Vec<String>) -> Json {
    if values.len() == 1 {
        Json::s(&values[0])
    } else {
        Json::List(values.iter().map(|v| Json::s(v)).collect())
    }
}

/// `semiflatten(multidict)`.
pub fn semiflatten(md: &MultiDict) -> Json {
    let mut obj = Json::obj();
    let mut keys: Vec<&String> = Vec::new();
    for (k, _) in md {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    for k in keys {
        obj.set(k, str_or_list(md_getlist(md, k)));
    }
    obj
}

/// A multipart part without a name has the key None: alone it is written as
/// "null"; next to str keys, sorting the keys raises TypeError (a 500).
const NONE_KEY: &str = "\u{0}None";

fn semiflatten_none_keys(md: &MultiDict) -> AppResult<Json> {
    let has_none = md.iter().any(|(k, _)| k == NONE_KEY);
    if !has_none {
        return Ok(semiflatten(md));
    }
    if md.iter().any(|(k, _)| k != NONE_KEY) {
        return Err(AppError::Internal);
    }
    let renamed: MultiDict = md.iter().map(|(_, v)| ("null".to_string(), v.clone())).collect();
    Ok(semiflatten(&renamed))
}

/// httpbin's get_url(request).
pub fn get_url(req: &Request) -> String {
    let mut protocol = req.header("X-Forwarded-Proto").filter(|s| !s.is_empty());
    if protocol.is_none() {
        protocol = req.header("X-Forwarded-Protocol").filter(|s| !s.is_empty());
    }
    if protocol.is_none() && req.header("X-Forwarded-Ssl").as_deref() == Some("on") {
        protocol = Some("https".into());
    }
    match protocol {
        None => req.url(),
        Some(p) => req.url_with_scheme(&p),
    }
}

fn origin(req: &Request) -> String {
    req.header("X-Forwarded-For").unwrap_or_else(|| req.remote_addr.clone())
}

/// `get_dict(*keys, **extras)`.
pub fn get_dict(req: &Request, keys: &[&str], extras: Vec<(&str, Json)>) -> AppResult<Json> {
    let args = req.args()?;
    let fd = req.form_data()?;
    let data = fd.data.clone();
    let json = req.json(&data)?;
    let mut out = Json::obj();
    for key in keys {
        let v = match *key {
            "url" => Json::s(&get_url(req)),
            "args" => semiflatten(&args),
            "form" => semiflatten_none_keys(&fd.form)?,
            "data" => Json::s(&json_safe(&data, "application/octet-stream")),
            "origin" => Json::s(&origin(req)),
            "headers" => {
                let mut h = Json::obj();
                for (k, v) in get_headers(req, &args) {
                    h.set(&k, Json::s(&v));
                }
                h
            }
            "files" => {
                let mut files = Json::obj();
                for (k, content, ct) in &fd.files {
                    let ct = ct.clone().filter(|c| !c.is_empty()).unwrap_or_else(|| "application/octet-stream".into());
                    let val = Json::s(&json_safe(content, &ct));
                    let key16 = u16s(k);
                    let existing = files.get(k).cloned();
                    // `if files.get(k)`: an empty string counts as missing
                    let truthy = match &existing {
                        Some(Json::Str(s)) => !s.is_empty(),
                        Some(Json::List(l)) => !l.is_empty(),
                        Some(_) => true,
                        None => false,
                    };
                    if truthy {
                        let mut list = match existing.unwrap() {
                            Json::List(l) => l,
                            other => vec![other],
                        };
                        list.push(val);
                        files.set_u16(key16, Json::List(list));
                    } else {
                        files.set_u16(key16, val);
                    }
                }
                if fd.files.iter().any(|(k, _, _)| k == NONE_KEY) {
                    if fd.files.iter().any(|(k, _, _)| k != NONE_KEY) {
                        return Err(AppError::Internal);
                    }
                    if let Json::Obj(items) = &mut files {
                        for item in items.iter_mut() {
                            item.0 = u16s("null");
                        }
                    }
                }
                files
            }
            "json" => json.clone(),
            "method" => Json::s(&req.method),
            _ => Json::Null,
        };
        out.set(key, v);
    }
    for (k, v) in extras {
        out.set(k, v);
    }
    Ok(out)
}

/// `jsonify` of a get_dict() result: RecursionError (a 500) when nested too
/// deep.
pub fn jsonify_checked(v: &Json) -> AppResult<Response> {
    if pyjson::depth(v) > pyjson::MAX_DUMP_DEPTH {
        return Err(AppError::Internal);
    }
    Ok(jsonify(v))
}

/// Flask `jsonify` as httpbin wraps it: sorted keys, indent 2, newline.
pub fn jsonify(v: &Json) -> Response {
    let mut body = pyjson::dumps(v, true, Some(2));
    body.push('\n');
    Response::json(body)
}

const RESERVED_RESPONSE_HEADERS: [&str; 10] = [
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-connection",
    "te",
    "trailer",
    "upgrade",
    "refresh",
    "x-content-type-options",
];

pub fn caller_may_not_set(header: &str) -> bool {
    let h = header.to_lowercase();
    RESERVED_RESPONSE_HEADERS.contains(&h.as_str()) || h.starts_with("proxy-")
}

static MEDIA_PARAMETER: OnceLock<Regex> = OnceLock::new();

fn media_parameter_re() -> &'static Regex {
    MEDIA_PARAMETER.get_or_init(|| {
        let tok = r"[!#$%&'*+\-.0-9A-Z^_`a-z|~]";
        Regex::new(&format!(r#"^[ \t]*;[ \t]*({tok}+)[ \t]*=[ \t]*({tok}+|"(?:[^"\\]|\\(?s:.))*")"#)).unwrap()
    })
}

pub fn is_media_type(value: &str) -> bool {
    let (media_type, semicolon, rest) = match value.split_once(';') {
        Some((a, b)) => (a, ";", b),
        None => (value, "", ""),
    };
    let mt = crate::pyfmt::py_strip(media_type);
    let (kind, slash, subtype) = match mt.split_once('/') {
        Some((a, b)) => (a, true, b),
        None => (mt, false, ""),
    };
    if !(slash && !kind.is_empty() && !subtype.is_empty() && kind.chars().chain(subtype.chars()).all(is_token_char)) {
        return false;
    }
    let mut rest = format!("{}{}", semicolon, rest);
    let mut seen: Vec<String> = Vec::new();
    while !rest.trim_matches(|c| c == ' ' || c == '\t').is_empty() {
        let caps = media_parameter_re().captures(&rest);
        match caps {
            None => return crate::pyfmt::py_strip(&rest) == ";",
            Some(m) => {
                let name = m.get(1).unwrap().as_str().to_lowercase();
                if seen.contains(&name) {
                    return false;
                }
                seen.push(name);
                let end = m.get(0).unwrap().end();
                rest = rest[end..].to_string();
            }
        }
    }
    true
}

pub fn content_type_refusal(values: &[String]) -> Option<&'static str> {
    if values.len() > 1 {
        return Some("only one Content-Type is allowed");
    }
    let value = values.first()?;
    if value.chars().any(|c| (c < ' ' && c != '\t') || c >= '\x7f') || !is_media_type(value) {
        return Some("the Content-Type is not a valid media type");
    }
    if is_renderable_media_type(value) {
        return Some("this Content-Type is not allowed");
    }
    None
}

pub fn is_inert_media_type(ct: &str) -> bool {
    let mt = crate::pyfmt::py_strip(ct.split(';').next().unwrap()).to_lowercase();
    ["text/plain", "application/json", "application/octet-stream"].contains(&mt.as_str())
}

pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('\'', "&#39;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&#34;")
}

/// `error_response(status, detail)`.
pub fn error_response(status: u16, detail: &str) -> Response {
    let mut obj = Json::obj();
    obj.set("status_code", Json::int(status as i128));
    obj.set("error", Json::s(http_status_name(status as i128).unwrap_or("")));
    obj.set("detail", Json::s(detail));
    let body = pyjson::dumps(&obj, false, Some(2)) + "\n";
    Response::new(Some(body.into_bytes()), status as i128, vec![], None, Some("application/json"))
}

/// `request_cookie_host()`.
pub fn request_cookie_host(req: &Request) -> String {
    let host = req.host().to_lowercase();
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("").to_string();
    }
    host.split(':').next().unwrap_or("").to_string()
}

fn py_lower_dotless(s: &str) -> String {
    s.replace('\u{0130}', "i").to_lowercase()
}

pub fn set_cookie_error(value: &str, host: &str) -> Option<String> {
    let (pair, attributes) = match value.split_once(';') {
        Some((a, b)) => (a, b),
        None => (value, ""),
    };
    let (name, has_equals, cookie_value) = match pair.split_once('=') {
        Some((a, b)) => (a, true, b),
        None => (pair, false, ""),
    };
    let mut cv: String = crate::pyfmt::py_strip(cookie_value).to_string();
    let cvc: Vec<char> = cv.chars().collect();
    if cvc.len() > 1 && cvc[0] == '"' && cvc[cvc.len() - 1] == '"' {
        cv = cvc[1..cvc.len() - 1].iter().collect();
    }
    let name = crate::pyfmt::py_strip(name);
    if !has_equals || name.is_empty() || name.chars().any(|c| !is_token_char(c)) || cv.chars().any(|c| !(' '..='~').contains(&c) || c == '"' || c == '\\') {
        return Some(format!("invalid Set-Cookie \"{}\"", value));
    }
    for attribute in attributes.split(';') {
        let (attribute_name, domain) = match attribute.split_once('=') {
            Some((a, b)) => (a, b),
            None => (attribute, ""),
        };
        if py_lower_dotless(crate::pyfmt::py_strip(attribute_name)) != "domain" {
            continue;
        }
        let domain = crate::pyfmt::py_strip(domain);
        let mut bare = domain.to_lowercase();
        if bare.starts_with('.') {
            bare = bare[1..].to_string();
        }
        if host.is_empty() || bare != host {
            return Some(format!("Set-Cookie Domain must be the request host \"{}\", got \"{}\"", host, domain));
        }
    }
    None
}

/// `parse_integer(text)`: Err holds the ValueError message.
pub fn parse_integer(text: &str) -> Result<i64, String> {
    let re = Regex::new(r"^[+-]?[0-9]+$").unwrap();
    if !re.is_match(text) {
        return Err(format!("parsing {}: invalid syntax", dumps_str(text)));
    }
    let neg = text.starts_with('-');
    let digits = text.trim_start_matches(['+', '-']).trim_start_matches('0');
    let out_of_range = || format!("parsing {}: value out of range", dumps_str(text));
    if digits.len() > 19 {
        return Err(out_of_range());
    }
    let v: i128 = if digits.is_empty() { 0 } else { digits.parse().unwrap() };
    let v = if neg { -v } else { v };
    if v < i64::MIN as i128 || v > i64::MAX as i128 {
        return Err(out_of_range());
    }
    Ok(v as i64)
}

/// `parse_seconds(text)`: Err holds the ValueError message.
pub fn parse_seconds(text: &str) -> Result<f64, String> {
    let inf_re = Regex::new(r"(?i)^[+-]?inf(?:inity)?$").unwrap();
    let dec_re = Regex::new(r"^[+-]?(?:[0-9](?:_?[0-9])*(?:\.(?:[0-9](?:_?[0-9])*)?)?|\.[0-9](?:_?[0-9])*)(?:[eE][+-]?[0-9](?:_?[0-9])*)?$").unwrap();
    let hex_re = Regex::new(r"^[+-]?0[xX](?:_?[0-9a-fA-F])*(?:\.(?:[0-9a-fA-F](?:_?[0-9a-fA-F])*)?)?[pP][+-]?[0-9](?:_?[0-9])*$").unwrap();
    let out_of_range = || format!("parsing {}: value out of range", dumps_str(text));
    // `\d` in Python's str patterns is Unicode; only ASCII digits are ported
    // helpers.py returns float(text) here, before the out-of-range check
    // further down, so "inf" is accepted (and capped to 10 s by /delay)
    if inf_re.is_match(text) {
        return Ok(py_float(text).unwrap_or(f64::INFINITY));
    }
    let stripped = text.trim_start_matches(['+', '-']);
    let after = if stripped.len() >= 2 { &stripped[2..] } else { "" };
    let mantissa = after.split('p').next().unwrap().split('P').next().unwrap();
    let value = if dec_re.is_match(text) {
        py_float(&text.replace('_', "")).unwrap_or(f64::INFINITY)
    } else if hex_re.is_match(text) && mantissa.chars().any(|c| c.is_ascii_hexdigit()) {
        float_fromhex(&text.replace('_', ""))
    } else {
        return Err(format!("parsing {}: invalid syntax", dumps_str(text)));
    };
    if value.is_infinite() {
        return Err(out_of_range());
    }
    Ok(value)
}

/// `float.fromhex` for the forms HEX_SECONDS accepts; overflow gives inf.
fn float_fromhex(text: &str) -> f64 {
    let (neg, rest) = match text.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let rest = &rest[2..];
    let (mant, exp) = rest.split_once(['p', 'P']).unwrap();
    let exp: i64 = exp.parse().unwrap_or(if exp.starts_with('-') { i64::MIN / 4 } else { i64::MAX / 4 });
    let (ip, fp) = match mant.split_once('.') {
        Some((a, b)) => (a, b),
        None => (mant, ""),
    };
    // exact: accumulate hex digits into a big mantissa
    let digits: Vec<u32> = ip.chars().chain(fp.chars()).map(|c| c.to_digit(16).unwrap()).collect();
    let mut e2: i64 = exp - 4 * fp.len() as i64;
    // strip leading zeros
    let first = digits.iter().position(|&d| d != 0);
    let digits = match first {
        None => return if neg { -0.0 } else { 0.0 },
        Some(i) => &digits[i..],
    };
    // keep up to 30 hex digits (120 bits) plus a sticky bit
    let mut m: u128 = 0;
    let mut sticky = false;
    for (i, &d) in digits.iter().enumerate() {
        if i < 30 {
            m = m * 16 + d as u128;
        } else {
            if d != 0 {
                sticky = true;
            }
            e2 += 4;
        }
    }
    let v = compose(m, sticky, e2);
    if neg { -v } else { v }
}

/// Round m * 2^e (with a sticky bit for discarded nonzero bits) to f64,
/// half-even.
fn compose(m: u128, sticky: bool, e: i64) -> f64 {
    if m == 0 {
        return 0.0;
    }
    let bits = 128 - m.leading_zeros() as i64;
    let top = bits + e; // value in [2^(top-1), 2^top)
    if top > 1024 {
        return f64::INFINITY;
    }
    // number of mantissa bits available: 53, fewer for subnormals
    let min_exp = -1074i64;
    let mut prec = 53i64;
    if top - 53 < min_exp {
        prec = top - min_exp;
    }
    if prec <= 0 {
        // rounds to 0 or the smallest subnormal
        let half = prec == 0 && (m > (1u128 << (bits - 1)) || sticky || m != (1u128 << (bits - 1)));
        return if prec == 0 && half { f64::from_bits(1) } else { 0.0 };
    }
    let shift = bits - prec;
    let (mut q, rem_nonzero, half_bit, lower_nonzero) = if shift > 0 {
        let q = m >> shift;
        let rem = m & ((1u128 << shift) - 1);
        let half = 1u128 << (shift - 1);
        (q, rem != 0, rem & half != 0, (rem & (half - 1)) != 0 || sticky)
    } else {
        (m << (-shift), false, false, sticky)
    };
    let _ = rem_nonzero;
    if half_bit && (lower_nonzero || q & 1 == 1) {
        q += 1;
    }
    let exp2 = e + shift;
    let v = (q as f64) * 2f64.powi(0);
    let r = ldexp(v, exp2);
    if r.is_infinite() { f64::INFINITY } else { r }
}

fn ldexp(x: f64, e: i64) -> f64 {
    let mut x = x;
    let mut e = e;
    while e > 1000 {
        x *= 2f64.powi(1000);
        e -= 1000;
    }
    while e < -1000 {
        x *= 2f64.powi(-1000);
        e += 1000;
    }
    x * 2f64.powi(e as i32)
}

fn servable_status(value: &str) -> Option<i128> {
    let re = Regex::new(r"^[0-9]{1,3}$").unwrap();
    if !re.is_match(value) {
        return None;
    }
    let status: i128 = value.parse().unwrap();
    if status.to_string() != value {
        return None;
    }
    if !(200..=599).contains(&status) || status == 204 || status == 205 || (300..400).contains(&status) {
        return None;
    }
    Some(status)
}

pub const STATUS_REFUSAL: &str = "invalid status: use a code from 200 to 599 that allows a body (not 204, 205 or 3xx)\n";

pub fn response_headers_status(args: &MultiDict) -> (Option<i128>, Option<&'static str>) {
    if md_get(args, "status").is_none() {
        return (None, None);
    }
    let values = md_getlist(args, "status");
    let re = Regex::new(r"^[0-9]+$").unwrap();
    if values.len() != 1 || !re.is_match(&values[0]) {
        return (None, Some("status must be one number from 200 to 599"));
    }
    let status = match servable_status(&values[0]) {
        None => return (None, Some("this status is not allowed")),
        Some(s) => s,
    };
    let mut keys: Vec<&String> = Vec::new();
    for (k, _) in args {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    if keys.iter().any(|k| {
        let l = k.to_lowercase();
        l == "location" || l == "refresh"
    }) {
        return (None, Some("a header that redirects is not allowed with a status"));
    }
    (Some(status), None)
}

/// The `fixed_content_status` decorator: Ok(Some(status)) to apply,
/// Err(response) to refuse.
pub fn fixed_content_status(args: &MultiDict) -> Result<Option<i128>, Response> {
    match md_get(args, "status") {
        None => Ok(None),
        Some(v) => match servable_status(v) {
            None => Err(Response::new(Some(STATUS_REFUSAL.as_bytes().to_vec()), 400, vec![], None, Some("text/plain; charset=utf-8"))),
            Some(s) => Ok(Some(s)),
        },
    }
}

pub fn is_true_param(value: &str) -> bool {
    value == "1" || value.to_lowercase() == "true"
}

/// `whole_milliseconds(seconds)`; Err for inf/nan (OverflowError/ValueError).
pub fn whole_milliseconds(seconds: f64) -> AppResult<f64> {
    let ms = seconds * 1000.0;
    if !ms.is_finite() {
        return Err(AppError::Internal);
    }
    // int() drops the sign of a zero
    Ok((ms.trunc() + 0.0) / 1000.0)
}

pub fn server_timing(entries: &[(&str, f64, &str)]) -> String {
    entries
        .iter()
        .map(|(name, secs, desc)| format!("{};dur={};desc=\"{}\"", name, format_fixed(secs * 1000.0, 2), desc))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `redirect_to_arg(name)`.
pub fn redirect_to_arg(req: &Request, args: &MultiDict, name: &str) -> AppResult<String> {
    let name = name.to_lowercase();
    for (k, v) in md_items(args) {
        if k.to_lowercase() == name {
            return Ok(v);
        }
    }
    let mimetype = req.mimetype();
    if req.method == "GET" || req.method == "HEAD" {
        return Ok(String::new());
    }
    if !["application/x-www-form-urlencoded", "application/x-url-encoded", "multipart/form-data"].contains(&mimetype.as_str()) {
        return Ok(String::new());
    }
    let fields: Vec<(String, String)> = if mimetype == "application/x-url-encoded" {
        // get_data(as_text=True): UTF-8 with "replace"
        parse_qsl(&String::from_utf8_lossy(&req.body))
    } else {
        req.form_data()?.form
    };
    for (k, v) in fields {
        if k.to_lowercase() == name {
            return Ok(v);
        }
    }
    Ok(String::new())
}

pub fn is_renderable_media_type(ct: &str) -> bool {
    let mt = crate::pyfmt::py_strip(ct.split(';').next().unwrap()).to_lowercase();
    RENDERABLE_MEDIA_TYPES.contains(&mt.as_str()) || mt.ends_with("+xml")
}

/// STATUS_PHRASES: Werkzeug's with httpbin.org's differences.
pub fn status_phrase(code: i128) -> Option<&'static str> {
    match code {
        203 => Some("Non-Authoritative Information"),
        207 => Some("Multi-Status"),
        511 => Some("Network Authentication Required"),
        306 | 449 => None,
        _ => http_status_name(code),
    }
}

pub fn cookie_attribute_name(key: &str) -> Option<String> {
    if key.starts_with("attr[") && key.ends_with(']') && key.len() >= 6 {
        return Some(py_lower_dotless(&key[5..key.len() - 1]));
    }
    None
}

pub struct CookieAttributes {
    pub path: Option<String>,
    pub domain: Option<String>,
    pub secure: bool,
    pub httponly: bool,
    pub samesite: Option<String>,
}

fn py_title_word(s: &str) -> String {
    crate::pyfmt::py_title(s)
}

pub fn cookie_attributes(req: &Request, args: &MultiDict) -> CookieAttributes {
    let mut a = CookieAttributes { path: Some("/".into()), domain: None, secure: secure_cookie(req), httponly: false, samesite: None };
    for (key, value) in md_items(args) {
        let name = cookie_attribute_name(&key);
        match name.as_deref() {
            Some("domain") => a.domain = if value.is_empty() { None } else { Some(value) },
            Some("path") => a.path = if value.is_empty() { None } else { Some(value) },
            Some("httponly") => a.httponly = is_true_param(&value),
            Some("secure") => a.secure = is_true_param(&value),
            Some("samesite") if ["strict", "lax", "none"].contains(&value.to_lowercase().as_str()) => {
                a.samesite = Some(py_title_word(&value))
            }
            _ => {}
        }
    }
    a
}

pub fn cookie_domain_error(req: &Request, args: &MultiDict) -> Option<String> {
    let host = request_cookie_host(req);
    let mut keys: Vec<&String> = Vec::new();
    for (k, _) in args {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    for key in keys {
        if cookie_attribute_name(key).as_deref() != Some("domain") {
            continue;
        }
        for domain in md_getlist(args, key) {
            let mut bare = domain.to_lowercase();
            if bare.starts_with('.') {
                bare = bare[1..].to_string();
            }
            if host.is_empty() || bare != host {
                return Some(format!("attr[Domain] must be the request host \"{}\", got \"{}\"", host, domain));
            }
        }
    }
    None
}

/// split_outside_quotes(text, sep), over chars.
pub fn split_outside_quotes(text: &str, sep: char) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut i = 0;
    while i < chars.len() {
        if quoted && chars[i] == '\\' {
            i += 1;
        } else if chars[i] == '"' {
            quoted = !quoted;
        } else if chars[i] == sep && !quoted {
            parts.push(chars[start..i].iter().collect());
            start = i + 1;
        }
        i += 1;
    }
    parts.push(chars[start.min(chars.len())..].iter().collect());
    parts
}

fn quality(value: &str, has_value: bool) -> Option<f64> {
    let q = py_float(value)?;
    if has_value && !q.is_nan() { Some(q) } else { None }
}

fn accept_quality(params: &[String]) -> f64 {
    for p in params {
        let (name, value) = match p.split_once('=') {
            Some((a, b)) => (a, b),
            None => (p.as_str(), ""),
        };
        if crate::pyfmt::py_strip(name).to_lowercase() != "q" {
            continue;
        }
        let q = quality(value, true);
        return match q {
            Some(q) if (0.0..=1.0).contains(&q) => q,
            _ => 0.0,
        };
    }
    1.0
}

pub fn prefers_json(accept_values: &[String]) -> bool {
    let (mut json_q, mut text_q) = (0.0f64, 0.0f64);
    let (mut json_pos, mut text_pos) = (-1i64, -1i64);
    let mut position = 0i64;
    for field in accept_values {
        for entry in split_outside_quotes(field, ',') {
            position += 1;
            let parts = split_outside_quotes(&entry, ';');
            let q = accept_quality(&parts[1..]);
            let mt = crate::pyfmt::py_strip(&parts[0]).to_lowercase();
            if mt == "application/json" && (q > json_q || json_pos < 0) {
                json_q = q;
                json_pos = position;
            } else if mt == "text/plain" && (q > text_q || text_pos < 0) {
                text_q = q;
                text_pos = position;
            }
        }
    }
    json_q > 0.0 && (json_q > text_q || (json_q == text_q && json_pos < text_pos))
}

pub fn accepts_any_type(accept: &str) -> bool {
    for media_range in split_outside_quotes(accept, ',') {
        let parts = split_outside_quotes(&media_range, ';');
        if crate::pyfmt::py_strip(&parts[0]) != "*/*" {
            continue;
        }
        let mut q = 1.0;
        for p in &parts[1..] {
            let (name, has_value, value) = match p.split_once('=') {
                Some((a, b)) => (a, true, b),
                None => (p.as_str(), false, ""),
            };
            if crate::pyfmt::py_strip(name).to_lowercase() == "q" {
                let qq = quality(value, has_value);
                q = match qq {
                    None => 0.0,
                    Some(v) if v > 1.0 => 0.0,
                    Some(v) => v,
                };
            }
        }
        if q > 0.0 {
            return true;
        }
    }
    false
}

/// `status_code(code)` from helpers.py.
pub fn status_code(code: crate::pyfmt::PyInt) -> Response {
    let mut r = Response::empty();
    let c = code.value;
    r.set_status_int(code);
    let set_headers = |r: &mut Response, hs: &[(&str, &str)]| {
        for (k, v) in hs {
            r.headers.set(k, v);
        }
    };
    match c {
        301 | 302 | 303 | 305 | 307 => set_headers(&mut r, &[("location", "/redirect/1")]),
        304 => r.set_data(Vec::new()),
        401 => set_headers(&mut r, &[("WWW-Authenticate", "Basic realm=\"Fake Realm\"")]),
        402 => {
            r.set_data(b"Fuck you, pay me!".to_vec());
            set_headers(&mut r, &[("x-more-info", "http://vimeo.com/22053820")]);
        }
        406 => {
            let body = "{\"message\": \"Client did not request a supported media type.\", \"accept\": [\"image/webp\", \"image/svg+xml\", \"image/jpeg\", \"image/png\", \"image/*\"]}";
            r.set_data(body.as_bytes().to_vec());
            set_headers(&mut r, &[("Content-Type", "application/json")]);
        }
        407 => set_headers(&mut r, &[("Proxy-Authenticate", "Basic realm=\"Fake Realm\"")]),
        418 => {
            r.set_data(ASCII_ART.as_bytes().to_vec());
            set_headers(&mut r, &[("x-more-info", "http://tools.ietf.org/html/rfc2324")]);
        }
        _ => {}
    }
    r
}

/// `request_uri()` for /dump/request.
fn request_uri(req: &Request) -> String {
    let raw = &req.raw_uri;
    if !raw.is_empty() && raw.contains('?') {
        return raw.clone();
    }
    let uri = if raw.is_empty() { crate::urls::quote(&format!("{}{}", req.script_root(), req.path()), "/") } else { raw.clone() };
    if req.query_string.is_empty() {
        uri
    } else {
        format!("{}?{}", uri, req.query_string)
    }
}

fn canonical_header_name(name: &str) -> String {
    name.split('-')
        .map(|part| {
            let mut cs = part.chars();
            match cs.next() {
                None => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + &cs.as_str().to_lowercase(),
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// `request_dump()`; Err if a character is beyond latin-1 (cannot happen
/// with WSGI strings) .
pub fn request_dump(req: &Request) -> AppResult<Vec<u8>> {
    if req.body_error {
        return Err(AppError::Internal);
    }
    let protocol = format!("HTTP/{}.{}", req.version.0, req.version.1);
    let mut lines = vec![format!("{} {} {}", req.method, request_uri(req), protocol), format!("Host: {}", req.host())];
    let chunked = req.header("Transfer-Encoding").map(|v| v.to_lowercase() == "chunked").unwrap_or(false);
    if chunked {
        lines.push("Transfer-Encoding: chunked".into());
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    for (key, value) in req.merged() {
        let name = if let Some(r) = key.strip_prefix("HTTP_") {
            r.to_string()
        } else if (key == "CONTENT_TYPE" || key == "CONTENT_LENGTH") && !value.is_empty() {
            key.clone()
        } else {
            continue;
        };
        let name = canonical_header_name(&name.replace('_', "-"));
        if !["Host", "Transfer-Encoding", "Trailer"].contains(&name.as_str()) {
            headers.push((name, value));
        }
    }
    headers.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, v) in headers {
        lines.push(format!("{}: {}", k, v));
    }
    let mut body = req.body.clone();
    if chunked {
        let mut b = if body.is_empty() { Vec::new() } else { format!("{:x}\r\n", body.len()).into_bytes() };
        if !body.is_empty() {
            b.extend_from_slice(&body);
            b.extend_from_slice(b"\r\n");
        }
        b.extend_from_slice(b"0\r\n\r\n");
        body = b;
    }
    let head = lines.join("\r\n") + "\r\n\r\n";
    let mut out: Vec<u8> = head.chars().map(|c| c as u32 as u8).collect();
    out.extend_from_slice(&body);
    Ok(out)
}

/// `check_basic_auth(user, passwd)`; Err for an uncaught exception.
pub fn check_basic_auth(req: &Request, user: &str, passwd: &str) -> AppResult<bool> {
    let auth = crate::werkzeug::parse_authorization(req.header("Authorization").as_deref()).map_err(|_| AppError::Internal)?;
    Ok(match auth {
        None => false,
        Some(a) => a.get("username") == Some(user) && a.get("password") == Some(passwd),
    })
}

pub fn h(data: &[u8], algorithm: &str) -> String {
    use md5::Digest as _;
    match algorithm {
        "SHA-256" => hex(&sha2::Sha256::digest(data)),
        "SHA-512" => hex(&sha2::Sha512::digest(data)),
        _ => hex(&md5::Md5::digest(data)),
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

/// `parse_authorization_header(value)`.
pub fn parse_authorization_header(value: &str) -> AppResult<Option<crate::werkzeug::Authorization>> {
    let auth = crate::werkzeug::parse_authorization(Some(value)).map_err(|_| AppError::Internal)?;
    let a = match auth {
        None => return Ok(None),
        Some(a) => a,
    };
    if a.kind != "digest" {
        return Ok(Some(a));
    }
    for key in ["username", "realm", "nonce", "uri", "response"] {
        if !a.has(key) {
            return Ok(None);
        }
    }
    if a.has("qop") && (a.get("nc").map(|s| s.is_empty()).unwrap_or(true) || a.get("cnonce").map(|s| s.is_empty()).unwrap_or(true)) {
        return Ok(None);
    }
    Ok(Some(a))
}

/// `check_digest_auth(user, passwd)`.
pub fn check_digest_auth(req: &Request, user: &str, passwd: &str) -> AppResult<bool> {
    let header = match req.header("Authorization") {
        Some(h) if !h.is_empty() => h,
        _ => return Ok(false),
    };
    let creds = match parse_authorization_header(&header)? {
        None => return Ok(false),
        Some(c) => c,
    };
    if creds.get("username") != Some(user) {
        return Ok(false);
    }
    let mut request_uri = req.path();
    if !req.query_string.is_empty() {
        // str(request.query_string, 'utf-8'): strict
        let qs: Vec<u8> = req.query_string.chars().map(|c| c as u32 as u8).collect();
        let qs = String::from_utf8(qs).map_err(|_| AppError::Internal)?;
        request_uri = format!("{}?{}", request_uri, qs);
    }
    if req.body_error {
        return Err(AppError::Internal);
    }
    let resp = digest_response(&creds, passwd, &req.method, &request_uri, &req.body)?;
    Ok(creds.get("response") == Some(resp.as_str()))
}

fn digest_response(creds: &crate::werkzeug::Authorization, password: &str, method: &str, uri: &str, body: &[u8]) -> AppResult<String> {
    // a None value (key without "=") behaves as None
    let algorithm = creds.get("algorithm").unwrap_or("");
    let realm = creds.get("realm").unwrap_or("");
    let username = creds.get("username").ok_or(AppError::Internal)?;
    let ha1 = h(format!("{}:{}:{}", username, realm, password).as_bytes(), algorithm);
    let qop = creds.get("qop");
    let ha2 = match qop {
        None | Some("auth") => h(format!("{}:{}", method, uri).as_bytes(), algorithm),
        Some("auth-int") => {
            let mut a2 = format!("{}:{}:", method, uri).into_bytes();
            a2.extend_from_slice(h(body, algorithm).as_bytes());
            h(&a2, algorithm)
        }
        // HA2 raises ValueError: uncaught
        _ => return Err(AppError::Internal),
    };
    match qop {
        None => Ok(h(format!("{}:{}:{}", ha1, creds.get("nonce").unwrap_or(""), ha2).as_bytes(), algorithm)),
        Some(_) => {
            for k in ["nonce", "nc", "cnonce", "qop"] {
                if !creds.has(k) {
                    return Err(AppError::Internal);
                }
            }
            let get = |k: &str| creds.get(k).ok_or(AppError::Internal);
            Ok(h(format!("{}:{}:{}:{}:{}:{}", ha1, get("nonce")?, get("nc")?, get("cnonce")?, get("qop")?, ha2).as_bytes(), algorithm))
        }
    }
}

pub fn secure_cookie(req: &Request) -> bool {
    let mut protocol = req.header("X-Forwarded-Proto").filter(|s| !s.is_empty());
    if protocol.is_none() {
        protocol = req.header("X-Forwarded-Protocol").filter(|s| !s.is_empty());
    }
    if protocol.is_none() && req.header("X-Forwarded-Ssl").as_deref() == Some("on") {
        protocol = Some("https".into());
    }
    protocol.unwrap_or_else(|| req.scheme.clone()) == "https"
}

/// `__parse_request_range` with Python int() semantics for the bounds.
fn parse_request_range(text: Option<&str>) -> (Option<i128>, Option<i128>) {
    let text = match text {
        Some(t) if !t.is_empty() => t,
        _ => return (None, None),
    };
    let t = crate::pyfmt::py_strip(text);
    if !t.starts_with("bytes") {
        return (None, None);
    }
    let comps: Vec<&str> = t.split('=').collect();
    if comps.len() != 2 {
        return (None, None);
    }
    let parts: Vec<&str> = comps[1].split('-').collect();
    let right = parts.get(1).and_then(|p| crate::pyfmt::py_int(p)).map(|v| v.value);
    let left = parts.first().and_then(|p| crate::pyfmt::py_int(p)).map(|v| v.value);
    (left, right)
}

pub fn get_request_range(range_header: Option<&str>, upper: i128) -> (i128, i128) {
    let (first, last) = parse_request_range(range_header);
    match (first, last) {
        (None, None) => (0, upper - 1),
        (None, Some(l)) => ((upper - l).max(0), upper - 1),
        (Some(f), None) => (f, upper - 1),
        (Some(f), Some(l)) => (f, l),
    }
}

pub fn parse_multi_value_header(header: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(hs) = header {
        if hs.is_empty() {
            return out;
        }
        let re = Regex::new(r#"\s*(W/)?"?([^"]*)"?\s*"#).unwrap();
        for part in hs.split(',') {
            if let Some(c) = re.captures(part) {
                out.push(c.get(2).unwrap().as_str().to_string());
            }
        }
    }
    out
}

pub fn next_stale_after_value(stale_after: &str) -> String {
    match crate::pyfmt::py_int(stale_after) {
        Some(v) => {
            // int(x) - 1 on the exact value
            crate::helpers::decrement_int_text(&v.text)
        }
        None => "never".into(),
    }
}

/// Decimal text minus one.
pub fn decrement_int_text(text: &str) -> String {
    let neg = text.starts_with('-');
    let digits = text.trim_start_matches('-');
    if neg {
        // -(|x| + 1)
        return format!("-{}", increment_digits(digits));
    }
    if digits == "0" {
        return "-1".into();
    }
    let mut d: Vec<u8> = digits.bytes().map(|b| b - b'0').collect();
    let mut i = d.len();
    loop {
        i -= 1;
        if d[i] == 0 {
            d[i] = 9;
        } else {
            d[i] -= 1;
            break;
        }
    }
    let s: String = d.iter().map(|v| (b'0' + v) as char).collect();
    let t = s.trim_start_matches('0');
    if t.is_empty() { "0".into() } else { t.to_string() }
}

fn increment_digits(digits: &str) -> String {
    let mut d: Vec<u8> = digits.bytes().map(|b| b - b'0').collect();
    let mut i = d.len();
    loop {
        if i == 0 {
            d.insert(0, 1);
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
    d.iter().map(|v| (b'0' + v) as char).collect()
}

/// `digest_challenge_response(app, qop, algorithm, stale)`.
pub fn digest_challenge_response(req: &Request, qop: Option<&str>, algorithm: &str, stale: bool) -> Response {
    let mut r = Response::html(Vec::new(), 401);
    let mut rnd = [0u8; 10];
    let _ = getrandom::getrandom(&mut rnd);
    let mut nonce_src = format!("{}:{}:", req.remote_addr, crate::pyfmt::float_repr(crate::werkzeug::now_unix())).into_bytes();
    nonce_src.extend_from_slice(&rnd);
    let nonce = h(&nonce_src, algorithm);
    let mut rnd2 = [0u8; 10];
    let _ = getrandom::getrandom(&mut rnd2);
    let opaque = h(&rnd2, algorithm);
    let mut params: Vec<(&str, String)> = vec![
        ("realm", "me@kennethreitz.com".into()),
        ("nonce", nonce),
        ("qop", match qop {
            None => "auth, auth-int".into(),
            Some(q) => q.to_string(),
        }),
        ("opaque", opaque),
        ("algorithm", algorithm.into()),
        ("stale", if stale { "TRUE".into() } else { "FALSE".into() }),
    ];
    if qop == Some("") {
        params.retain(|(k, _)| *k != "qop");
    }
    let items: Vec<String> = params
        .iter()
        .map(|(k, v)| {
            let allow_token = !["realm", "domain", "nonce", "opaque", "qop"].contains(k);
            format!("{}={}", k, crate::werkzeug::quote_header_value(v, allow_token))
        })
        .collect();
    r.headers.set("WWW-Authenticate", &format!("Digest {}", items.join(", ")));
    r
}

/// `weighted_choice(choices)` with the module-level random.
pub fn weighted_choice(choices: &[(crate::pyfmt::PyInt, f64)]) -> AppResult<crate::pyfmt::PyInt> {
    let mut total = 0.0;
    let mut cum = Vec::new();
    for (_, w) in choices {
        total += w;
        cum.push(total);
    }
    let x = crate::app::with_global_random(|r| r.uniform(0.0, total));
    // bisect.bisect (right side), comparing with `x < a[mid]` as Python does
    let i = bisect_right(&cum, x);
    choices.get(i).map(|c| c.0.clone()).ok_or(AppError::Internal)
}

fn bisect_right(a: &[f64], x: f64) -> usize {
    let (mut lo, mut hi) = (0usize, a.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if x < a[mid] {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

// ---- redirect_targets.py ----

const BLOCKED_HOST_SUFFIXES: [&str; 9] = ["localhost", "internal", "local", "localdomain", "nip.io", "sslip.io", "xip.io", "localtest.me", "lvh.me"];

fn scheme_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^([A-Za-z][A-Za-z0-9+.\-]*):").unwrap())
}

fn is_url(target: &str) -> bool {
    let parts = match urlsplit(target) {
        Ok(p) => p,
        Err(_) => return false,
    };
    let bad_escape = target.char_indices().any(|(i, c)| {
        c == '%' && {
            let rest: Vec<u8> = target[i + 1..].bytes().take(2).collect();
            !(rest.len() == 2 && rest.iter().all(|b| b.is_ascii_hexdigit()))
        }
    });
    if bad_escape {
        return false;
    }
    let after_at = match parts.netloc.rfind('@') {
        Some(i) => &parts.netloc[i + 1..],
        None => &parts.netloc[..],
    };
    let after_br = match after_at.rfind(']') {
        Some(i) => &after_at[i + 1..],
        None => after_at,
    };
    let port = match after_br.split_once(':') {
        Some((_, p)) => p,
        None => "",
    };
    // str.isdigit() also accepts other Unicode digits; ASCII here
    if !port.is_empty() && !port.chars().all(|c| c.is_ascii_digit() || (c.is_numeric() && c.to_digit(10).is_some())) {
        return false;
    }
    scheme_re().is_match(target) || !target.split('/').next().unwrap_or("").contains(':')
}

pub fn unsafe_redirect_target(target: &str) -> Option<&'static str> {
    if target.chars().any(|c| c < ' ' || c == '\x7f' || c == '\\' || c == ' ') {
        return Some("redirect target contains a control character, space or backslash");
    }
    if !is_url(target) {
        return Some("invalid redirect target");
    }
    let m = scheme_re().captures(target);
    let scheme = m.as_ref().map(|c| c.get(1).unwrap().as_str().to_lowercase()).unwrap_or_default();
    if !["", "http", "https"].contains(&scheme.as_str()) {
        return Some("only http and https redirect targets are allowed");
    }
    let rest = match &m {
        Some(c) => &target[c.get(0).unwrap().end()..],
        None => target,
    };
    if !scheme.is_empty() && !rest.starts_with('/') {
        return Some("redirect target must use //host form");
    }
    let netloc = if rest.starts_with("//") { urlsplit(target).map(|p| p.netloc).unwrap_or_default() } else { String::new() };
    let host_and_port = match netloc.rfind('@') {
        Some(i) => netloc[i + 1..].to_string(),
        None => netloc.clone(),
    };
    if host_and_port.is_empty() && (!scheme.is_empty() || target.starts_with("//")) {
        return Some("redirect target has a scheme or // but no host");
    }
    if host_and_port.chars().any(|c| c > '~' || c == '%') {
        return Some("redirect target host must be plain ASCII (use punycode)");
    }
    let mut host = if !host_and_port.is_empty() { urlsplit(target).ok().and_then(|p| p.hostname()).unwrap_or_default() } else { String::new() };
    if host.ends_with('.') {
        host.pop();
    }
    if host.is_empty() {
        return None;
    }
    if internal_host_name(&host) {
        return Some("redirect target is an internal host name");
    }
    if let Some(addr) = parse_host_address(&host) {
        if internal_address(addr) {
            return Some("redirect target is an internal address");
        }
    }
    None
}

pub fn parse_allowed_domains(value: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in value.unwrap_or("").split(',') {
        let d = crate::pyfmt::py_strip(d);
        if !d.is_empty() && !out.iter().any(|o| o == d) {
            out.push(d.to_string());
        }
    }
    out
}

pub fn redirect_allowed(target: &str, allowed: &[String]) -> bool {
    let parts = match urlsplit(target) {
        Ok(p) => p,
        Err(_) => return false,
    };
    let mut host = match parts.netloc.rfind('@') {
        Some(i) => parts.netloc[i + 1..].to_string(),
        None => parts.netloc.clone(),
    };
    if let Some(r) = host.strip_prefix('[') {
        host = r.split(']').next().unwrap_or("").to_string();
    } else {
        host = host.split(':').next().unwrap_or("").to_string();
    }
    if !allowed.is_empty() && !host.is_empty() {
        return allowed.contains(&host);
    }
    !parts.scheme.is_empty() || parts.path.starts_with('/')
}

pub fn forbidden_redirect_message(allowed: &[String]) -> String {
    if allowed.is_empty() {
        return String::new();
    }
    let mut lines: Vec<String> = allowed.iter().map(|d| format!("- {}", d)).collect();
    lines.sort();
    format!("Forbidden redirect URL. Please be careful with this link.\n\nAllowed redirect destinations:\n{}", lines.join("\n"))
}

fn internal_host_name(host: &str) -> bool {
    if host == "metadata" || host == "instance-data" {
        return true;
    }
    BLOCKED_HOST_SUFFIXES.iter().any(|s| host == *s || host.ends_with(&format!(".{}", s)))
}

fn parse_host_address(host: &str) -> Option<IpAddr> {
    if let Some(ip) = parse_ip(host) {
        return Some(ip);
    }
    parse_loose_ipv4(host).map(IpAddr::V4)
}

fn parse_loose_ipv4(host: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() > 4 {
        return None;
    }
    let mut values = Vec::new();
    for p in parts {
        let p = if p.to_lowercase() == "0x" { "0" } else { p };
        values.push(parse_c_number(p)?);
    }
    let last = values.len() - 1;
    let mut number: u64 = 0;
    for (i, v) in values[..last].iter().enumerate() {
        if *v > 0xFF {
            return None;
        }
        number |= v << (24 - 8 * i as u64);
    }
    if values[last] >= 1u64 << (32 - 8 * last as u64) {
        return None;
    }
    Some(Ipv4Addr::from((number | values[last]) as u32))
}

fn parse_c_number(text: &str) -> Option<u64> {
    if text.is_empty() || !underscores_ok(text) {
        return None;
    }
    let (mut digits, mut base) = (text.to_string(), 10u32);
    if text.starts_with('0') {
        let prefix = text.get(1..2).map(|s| s.to_lowercase()).unwrap_or_default();
        if text.chars().count() >= 3 && ["b", "o", "x"].contains(&prefix.as_str()) {
            digits = text[2..].to_string();
            base = match prefix.as_str() {
                "b" => 2,
                "o" => 8,
                _ => 16,
            };
        } else {
            digits = text[1..].to_string();
            base = 8;
        }
    }
    let digits = digits.replace('_', "");
    if digits.is_empty() {
        return Some(0);
    }
    let allowed = &"0123456789abcdef"[..base as usize];
    if digits.to_lowercase().chars().any(|c| !allowed.contains(c)) {
        return None;
    }
    let mut v: u128 = 0;
    for c in digits.to_lowercase().chars() {
        v = v * base as u128 + c.to_digit(16).unwrap() as u128;
        if v > u64::MAX as u128 {
            return None;
        }
    }
    if v <= 0xFFFF_FFFF { Some(v as u64) } else { None }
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
        if c.is_numeric() && c.to_digit(10).is_some() || (is_hex && "abcdef".contains(c.to_ascii_lowercase())) {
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

fn in_v4(a: Ipv4Addr, net: [u8; 4], prefix: u32) -> bool {
    let a = u32::from(a);
    let n = u32::from(Ipv4Addr::from(net));
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    a & mask == n & mask
}

fn in_v6(a: std::net::Ipv6Addr, net: &str, prefix: u32) -> bool {
    let a = u128::from(a);
    let n = u128::from(net.parse::<std::net::Ipv6Addr>().unwrap());
    let mask = if prefix == 0 { 0 } else { u128::MAX << (128 - prefix) };
    a & mask == n & mask
}

fn internal_address(addr: IpAddr) -> bool {
    let addr = match addr {
        IpAddr::V6(v6) => {
            let seg = v6.segments();
            // ipv4_mapped: ::ffff:a.b.c.d
            if seg[0..5] == [0, 0, 0, 0, 0] && seg[5] == 0xffff {
                IpAddr::V4(Ipv4Addr::new((seg[6] >> 8) as u8, seg[6] as u8, (seg[7] >> 8) as u8, seg[7] as u8))
            } else if in_v6(v6, "64:ff9b::", 96) || in_v6(v6, "::", 96) {
                let low = (u128::from(v6) & 0xFFFF_FFFF) as u32;
                IpAddr::V4(Ipv4Addr::from(low))
            } else {
                IpAddr::V6(v6)
            }
        }
        a => a,
    };
    match addr {
        IpAddr::V4(a) => {
            let nets: [([u8; 4], u32); 11] = [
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
            nets.iter().any(|(n, p)| in_v4(a, *n, *p))
        }
        IpAddr::V6(a) => {
            let nets: [(&str, u32); 7] = [("::1", 128), ("::", 128), ("fc00::", 7), ("fe80::", 10), ("ff00::", 8), ("fec0::", 10), ("64:ff9b:1::", 48)];
            nets.iter().any(|(n, p)| in_v6(a, n, *p))
        }
    }
}
