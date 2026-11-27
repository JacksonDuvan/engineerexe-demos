//! /status/:codes and /response-headers.

use std::sync::LazyLock;

use axum::extract::Path;
use axum::response::Response;
use rand::Rng;
use regex::Regex;
use serde_json::{json, Map, Value};

use crate::formats::servable_status;
use crate::http::{
    add_header, check_methods, error_response, json_body, response, set_header, status_phrase,
    Req, HTML_UTF8, TEXT_UTF8,
};
use crate::conn::ServerError;
use crate::util::{escape_html, py_float, py_int, py_json, py_repr};

const ASCII_ART: &str = r#"
    -=[ teapot ]=-

       _...._
     .'  _ _ `.
    | ."` ^ `". _,
    \_;`"---"`|//
      |       ;/
      \_     _/
        `"""`
"#;

const REDIRECT_LOCATION: &str = "/redirect/1";
const STATUS_METHODS: &[&str] = &["GET", "POST", "PUT", "DELETE", "PATCH", "TRACE"];

/// `status_code(code)`: an empty response with the status, plus the extra
/// headers and bodies some codes carry.
pub fn status_code(code: u16) -> Response {
    let mut res = response(code, HTML_UTF8, "");
    match code {
        301 | 302 | 303 | 305 | 307 => set_header(&mut res, "location", REDIRECT_LOCATION),
        401 => set_header(&mut res, "WWW-Authenticate", "Basic realm=\"Fake Realm\""),
        402 => {
            res = response(code, HTML_UTF8, "Fuck you, pay me!");
            set_header(&mut res, "x-more-info", "http://vimeo.com/22053820");
        }
        406 => {
            let body = py_json(
                &json!({
                    "message": "Client did not request a supported media type.",
                    "accept": ["image/webp", "image/svg+xml", "image/jpeg", "image/png", "image/*"],
                }),
                false,
                false,
            );
            res = response(code, "application/json", body);
        }
        407 => set_header(&mut res, "Proxy-Authenticate", "Basic realm=\"Fake Realm\""),
        418 => {
            res = response(code, HTML_UTF8, ASCII_ART);
            set_header(&mut res, "x-more-info", "http://tools.ietf.org/html/rfc2324");
        }
        _ => {}
    }
    res
}

fn invalid_code() -> Response {
    response(400, HTML_UTF8, "Invalid status code")
}

/// A status code hyper can send.
fn to_code(value: i128) -> Option<u16> {
    u16::try_from(value).ok().filter(|c| (100..=999).contains(c))
}

pub async fn status(Path(codes): Path<String>, req: Req) -> Response {
    view_status_code(&codes, &req)
}

pub async fn status_with_rest(Path((codes, _rest)): Path<(String, String)>, req: Req) -> Response {
    view_status_code(&codes, &req)
}

fn view_status_code(codes: &str, req: &Req) -> Response {
    if let Some(res) = check_methods(req, STATUS_METHODS) {
        return res;
    }
    if !codes.contains(',') {
        return match py_int(codes).and_then(to_code) {
            Some(code) => status_with_optional_body(code, req),
            None => invalid_code(),
        };
    }
    let mut choices = Vec::new();
    for choice in codes.split(',') {
        let (code, weight) = match choice.split_once(':') {
            None => (choice, "1"),
            Some((c, w)) if !w.contains(':') => (c, w),
            Some(_) => return invalid_code(),
        };
        match (py_int(code).and_then(to_code), py_float(weight)) {
            (Some(c), Some(w)) => choices.push((c, w)),
            _ => return invalid_code(),
        }
    }
    status_with_optional_body(weighted_choice(&choices), req)
}

/// `utils.weighted_choice`: uniform over the total weight, then bisect.
fn weighted_choice(choices: &[(u16, f64)]) -> u16 {
    let mut total = 0.0;
    let cumulative: Vec<f64> = choices
        .iter()
        .map(|(_, w)| {
            total += w;
            total
        })
        .collect();
    let x = if total > 0.0 { rand::rng().random_range(0.0..=total) } else { 0.0 };
    let i = cumulative.iter().position(|&c| c > x).unwrap_or(choices.len() - 1);
    choices[i].0
}

/// `?body=1` or `true`: the opt-in query flag.
pub fn is_true_param(value: &str) -> bool {
    value == "1" || value.to_lowercase() == "true"
}

fn status_with_optional_body(code: u16, req: &Req) -> Response {
    let mut res = status_code(code);
    let wants_body = is_true_param(&req.arg("body").unwrap_or_default());
    if !wants_body || code < 200 || matches!(code, 204 | 205 | 304 | 402 | 406 | 418) {
        return res;
    }
    let description = status_phrase(code);
    let accept: Vec<String> = req.header("accept").into_iter().collect();
    let (body, content_type) = if prefers_json(&accept) {
        let mut map = Map::new();
        map.insert("code".into(), Value::from(code));
        map.insert("description".into(), Value::from(description));
        (py_json(&Value::Object(map), true, false), "application/json")
    } else {
        (format!("{code} {description}"), "text/plain")
    };
    let mut new = response(code, content_type, format!("{body}\n"));
    for (name, value) in res.headers_mut().drain() {
        if let Some(name) = name {
            if name != "content-type" {
                new.headers_mut().append(name, value);
            }
        }
    }
    add_header(&mut new, "Vary", "Accept");
    res = new;
    res
}

/// Split a header value on a separator, except inside quoted strings.
pub fn split_outside_quotes(text: &str, separator: char) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if quoted && c == '\\' {
            current.push(c);
            if i + 1 < chars.len() {
                current.push(chars[i + 1]);
            }
            i += 2;
            continue;
        }
        if c == '"' {
            quoted = !quoted;
        } else if c == separator && !quoted {
            parts.push(std::mem::take(&mut current));
            i += 1;
            continue;
        }
        current.push(c);
        i += 1;
    }
    parts.push(current);
    parts
}

fn quality(value: &str, has_value: bool) -> Option<f64> {
    let q = py_float(value.trim())?;
    (has_value && !q.is_nan()).then_some(q)
}

fn accept_quality(params: &[String]) -> f64 {
    for param in params {
        let (name, value) = param.split_once('=').unwrap_or((param, ""));
        if name.trim().to_lowercase() != "q" {
            continue;
        }
        return match quality(value, true) {
            Some(q) if (0.0..=1.0).contains(&q) => q,
            _ => 0.0,
        };
    }
    1.0
}

/// Whether Accept ranks application/json above text/plain.
pub fn prefers_json(accept_values: &[String]) -> bool {
    let (mut json_q, mut text_q) = (0.0, 0.0);
    let (mut json_pos, mut text_pos) = (-1i64, -1i64);
    let mut position = 0;
    for field in accept_values {
        for entry in split_outside_quotes(field, ',') {
            position += 1;
            let parts = split_outside_quotes(&entry, ';');
            let q = accept_quality(&parts[1..]);
            let media_type = parts[0].trim().to_lowercase();
            if media_type == "application/json" && (q > json_q || json_pos < 0) {
                json_q = q;
                json_pos = position;
            } else if media_type == "text/plain" && (q > text_q || text_pos < 0) {
                text_q = q;
                text_pos = position;
            }
        }
    }
    json_q > 0.0 && (json_q > text_q || (json_q == text_q && json_pos < text_pos))
}

/// Whether Accept has a */* range that is not refused.
pub fn accepts_any_type(accept: &str) -> bool {
    for range in split_outside_quotes(accept, ',') {
        let parts = split_outside_quotes(&range, ';');
        if parts[0].trim() != "*/*" {
            continue;
        }
        let mut q_value = 1.0;
        for param in &parts[1..] {
            let (name, has_value, value) = match param.split_once('=') {
                Some((n, v)) => (n, true, v),
                None => (param.as_str(), false, ""),
            };
            if name.trim().to_lowercase() == "q" {
                q_value = match quality(value, has_value) {
                    Some(q) if q <= 1.0 => q,
                    _ => 0.0,
                };
            }
        }
        if q_value > 0.0 {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// /response-headers
// ---------------------------------------------------------------------------

const RESERVED_RESPONSE_HEADERS: &[&str] = &[
    "content-length", "transfer-encoding", "connection", "keep-alive", "proxy-connection", "te",
    "trailer", "upgrade", "refresh", "x-content-type-options",
];

const RENDERABLE_MEDIA_TYPES: &[&str] = &[
    "text/html", "application/xhtml+xml", "image/svg+xml", "text/xml", "application/xml",
    "application/javascript", "application/x-javascript", "application/ecmascript",
    "application/x-ecmascript", "text/javascript", "text/ecmascript", "text/x-ecmascript",
    "text/x-javascript", "text/jscript", "text/livescript", "text/javascript1.0",
    "text/javascript1.1", "text/javascript1.2", "text/javascript1.3", "text/javascript1.4",
    "text/javascript1.5",
];

const INERT_MEDIA_TYPES: &[&str] = &["text/plain", "application/json", "application/octet-stream"];

pub fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

static MEDIA_PARAMETER: LazyLock<Regex> = LazyLock::new(|| {
    let token = r"[!#$%&'*+\-.^_`|~0-9A-Za-z]";
    Regex::new(&format!(
        r#"^[ \t]*;[ \t]*({token}+)[ \t]*=[ \t]*({token}+|"(?:[^"\\]|\\.)*")"#
    ))
    .unwrap()
});

fn caller_may_not_set(header: &str) -> bool {
    let header = header.to_lowercase();
    RESERVED_RESPONSE_HEADERS.contains(&header.as_str()) || header.starts_with("proxy-")
}

/// One type/subtype with well-formed, unrepeated parameters.
fn is_media_type(value: &str) -> bool {
    let (media_type, rest) = match value.split_once(';') {
        Some((m, r)) => (m, format!(";{r}")),
        None => (value, String::new()),
    };
    let Some((kind, subtype)) = media_type.trim().split_once('/') else { return false };
    if kind.is_empty() || subtype.is_empty() || !kind.chars().chain(subtype.chars()).all(is_token_char) {
        return false;
    }
    let mut rest = rest.as_str();
    let mut seen = Vec::new();
    while !rest.trim_matches([' ', '\t']).is_empty() {
        let Some(caps) = MEDIA_PARAMETER.captures(rest) else {
            return rest.trim() == ";";
        };
        let name = caps[1].to_lowercase();
        if seen.contains(&name) {
            return false;
        }
        seen.push(name);
        rest = &rest[caps.get(0).unwrap().end()..];
    }
    true
}

fn is_renderable_media_type(content_type: &str) -> bool {
    let media_type = content_type.split(';').next().unwrap_or("").trim().to_lowercase();
    RENDERABLE_MEDIA_TYPES.contains(&media_type.as_str()) || media_type.ends_with("+xml")
}

fn is_inert_media_type(content_type: &str) -> bool {
    let media_type = content_type.split(';').next().unwrap_or("").trim().to_lowercase();
    INERT_MEDIA_TYPES.contains(&media_type.as_str())
}

fn content_type_refusal(values: &[&str]) -> Option<&'static str> {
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

/// The request's host name, lower-cased and without its port.
pub fn request_cookie_host(req: &Req) -> String {
    let host = req.host().to_lowercase();
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("").to_string();
    }
    host.split(':').next().unwrap_or("").to_string()
}

/// Why a caller's Set-Cookie must be refused, or None.
fn set_cookie_error(value: &str, host: &str) -> Option<String> {
    let (pair, attributes) = value.split_once(';').unwrap_or((value, ""));
    let (name, has_equals, cookie_value) = match pair.split_once('=') {
        Some((n, v)) => (n, true, v),
        None => (pair, false, ""),
    };
    let mut cookie_value = cookie_value.trim();
    if cookie_value.chars().count() > 1 && cookie_value.starts_with('"') && cookie_value.ends_with('"') {
        cookie_value = &cookie_value[1..cookie_value.len() - 1];
    }
    let name = name.trim();
    if !has_equals
        || name.is_empty()
        || !name.chars().all(is_token_char)
        || cookie_value.chars().any(|c| !(' '..='~').contains(&c) || c == '"' || c == '\\')
    {
        return Some(format!("invalid Set-Cookie \"{value}\""));
    }
    if !value.contains(';') {
        return None;
    }
    for attribute in attributes.split(';') {
        let (attribute_name, domain) = attribute.split_once('=').unwrap_or((attribute, ""));
        if attribute_name.trim().replace('\u{130}', "i").to_lowercase() != "domain" {
            continue;
        }
        let domain = domain.trim();
        let lower = domain.to_lowercase();
        let bare = lower.strip_prefix('.').unwrap_or(&lower);
        if host.is_empty() || bare != host {
            return Some(format!(
                "Set-Cookie Domain must be the request host \"{host}\", got \"{domain}\""
            ));
        }
    }
    None
}

/// The ?status=N of /response-headers: Ok(None) when absent.
fn response_headers_status(req: &Req, args: &[(String, String)]) -> Result<Option<u16>, &'static str> {
    if !req.has_arg("status") {
        return Ok(None);
    }
    let values: Vec<&String> = args.iter().filter(|(k, _)| k == "status").map(|(_, v)| v).collect();
    if values.len() != 1 || values[0].is_empty() || !values[0].bytes().all(|b| b.is_ascii_digit()) {
        return Err("status must be one number from 200 to 599");
    }
    let Some(code) = servable_status(values[0]) else {
        return Err("this status is not allowed");
    };
    if args.iter().any(|(k, _)| matches!(k.to_lowercase().as_str(), "location" | "refresh")) {
        return Err("a header that redirects is not allowed with a status");
    }
    Ok(Some(code))
}

/// The echo object built from the response's own headers.
fn echo_headers(current: &[(String, String)], escape: bool) -> Value {
    let mut map = Map::new();
    for (key, _) in current {
        let mut values: Vec<String> = current
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
            .collect();
        let mut key = key.clone();
        if escape {
            key = escape_html(&key);
            values = values.iter().map(|v| escape_html(v)).collect();
        }
        let value = if values.len() == 1 {
            Value::String(values.remove(0))
        } else {
            Value::Array(values.into_iter().map(Value::String).collect())
        };
        map.insert(key, value);
    }
    Value::Object(map)
}

/// `MultiDict.lists()` as JSON: the body the first iteration starts from.
fn grouped(headers: &[(String, String)]) -> Value {
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for (k, v) in headers {
        match groups.iter_mut().find(|(g, _)| g == k) {
            Some((_, values)) => values.push(Value::String(v.clone())),
            None => groups.push((k.clone(), vec![Value::String(v.clone())])),
        }
    }
    Value::Array(groups.into_iter().map(|(k, v)| json!([k, v])).collect())
}

pub async fn response_headers(req: Req) -> Response {
    if let Some(res) = check_methods(&req, &["GET", "POST"]) {
        return res;
    }
    let args = req.args();
    let code = match response_headers_status(&req, &args) {
        Ok(code) => code,
        Err(message) => return response(400, TEXT_UTF8, format!("{message}\n")),
    };
    let pairs: Vec<(String, String)> = args
        .into_iter()
        .filter(|(k, _)| !(code.is_some() && k == "status"))
        .collect();
    let content_types: Vec<&str> = pairs
        .iter()
        .filter(|(k, _)| k.to_lowercase() == "content-type")
        .map(|(_, v)| v.as_str())
        .collect();
    if let Some(refusal) = content_type_refusal(&content_types) {
        return response(400, TEXT_UTF8, format!("{refusal}\n"));
    }
    let host = request_cookie_host(&req);
    for (key, value) in &pairs {
        if key.to_lowercase() == "set-cookie" {
            if let Some(error) = set_cookie_error(value, &host) {
                return error_response(400, &error);
            }
        }
    }
    let headers: Vec<(String, String)> = pairs
        .into_iter()
        .filter(|(k, _)| !caller_may_not_set(k))
        .map(|(k, v)| {
            let k = if k.to_lowercase() == "content-type" { "Content-Type".to_string() } else { k };
            (k, v)
        })
        .collect();
    let escape = !headers
        .iter()
        .filter(|(k, _)| k.to_lowercase() == "content-type")
        .all(|(_, v)| is_inert_media_type(v));

    // Repeat until the echoed Content-Length is that of the echo itself.
    let with_framing = |body: &str| -> Vec<(String, String)> {
        let mut out = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Content-Length".to_string(), body.len().to_string()),
        ];
        for (k, v) in &headers {
            if k == "Content-Type" {
                out[0].1 = v.clone();
            } else {
                out.push((k.clone(), v.clone()));
            }
        }
        out
    };
    let mut original = json_body(&grouped(&headers));
    let mut current = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Content-Length".to_string(), original.len().to_string()),
    ];
    let body = loop {
        let body = json_body(&echo_headers(&current, escape));
        current = with_framing(&body);
        if body == original {
            break body;
        }
        original = body;
    };

    // Werkzeug refuses a newline in a header value: a 500 from Flask.
    if headers.iter().any(|(_, v)| v.contains(['\r', '\n'])) {
        return crate::http::internal_error();
    }
    // get_wsgi_headers converts the last Location; where that raises,
    // gunicorn answers a 500 itself.
    if let Some((_, location)) = headers.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case("location")) {
        if crate::urls::iri_to_uri(location).is_none() {
            return ServerError::internal().into_marker();
        }
    }
    // gunicorn checks every header it is given before sending any, in order.
    for (k, v) in headers.iter().filter(|(k, _)| k != "Content-Type") {
        if k.is_empty() || !k.chars().all(is_token_char) {
            return ServerError::bad_request(format!("Invalid HTTP header name: {}", py_repr(k))).into_marker();
        }
        if !v.chars().all(|c| c == ' ' || c == '\t' || ('\x21'..='\x7e').contains(&c) || ('\u{80}'..='\u{ff}').contains(&c)) {
            return ServerError::bad_request(format!("Invalid HTTP Header: {}", py_repr(v))).into_marker();
        }
    }

    let mut res = response(code.unwrap_or(200), &current[0].1, body);
    for (k, v) in &headers {
        if k != "Content-Type" {
            add_header(&mut res, k, v);
        }
    }
    res
}
