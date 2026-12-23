//! Views about status codes, caching and headers of the response.

use super::cookie_jar::is_own_domain;
use super::{canonical, echo, is_true, json_error, plain_error};
use crate::app::App;
use crate::clock::{http_date, now};
use crate::forms::{MultiMap, is_token_char};
use crate::json::{self, Json};
use crate::media::{content_type_refusal, is_inert, prefers_json};
use crate::random::{os_random, uuid4_hex};
use crate::request::Request;
use crate::response::{HTML, HttpError, INTERNAL, Reply, Response, status_name};
use crate::text::{Integer, escape_html, parse_float, partition};

const TEAPOT: &str = r#"
    -=[ teapot ]=-

       _...._
     .'  _ _ `.
    | ."` ^ `". _,
    \_;`"---"`|//
      |       ;/
      \_     _/
        `"""`
"#;

/// A status from 200 to 599 that allows a body, spelled without anything else.
fn servable_status(value: &str) -> Option<i64> {
    let is_plain = (1..=3).contains(&value.len())
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && canonical(value) == value;
    let status = value.parse().ok().filter(|_| is_plain)?;
    if matches!(status, 200..=203 | 206..=299 | 400..=599) { Some(status) } else { None }
}

/// A view whose content never changes, with the status that the query asks for.
pub fn fixed(request: &Request, view: impl FnOnce() -> Reply) -> Reply {
    let status = match request.args()?.get("status") {
        None => None,
        Some(value) => match servable_status(value) {
            None => {
                return Ok(plain_error(
                    400,
                    "invalid status: use a code from 200 to 599 that allows a body (not 204, 205 or 3xx)\n",
                ));
            }
            status => status,
        },
    };
    let response = view()?;
    Ok(match status {
        Some(status) if response.code == 200 => response.with_code(status),
        _ => response,
    })
}

/// httpbin's `status_code`: a response with what each status calls for.
pub fn status_response(code: i64) -> Response {
    let response = Response::empty().with_code(code);
    let with_body = |content_type: &str, body: String| Response::new(code, content_type, body.into_bytes());
    match code {
        301 | 302 | 303 | 305 | 307 => response.with_header("location", "/redirect/1"),
        401 => response.with_header("WWW-Authenticate", "Basic realm=\"Fake Realm\""),
        402 => with_body(HTML, "Fuck you, pay me!".to_string())
            .with_header("x-more-info", "http://vimeo.com/22053820"),
        406 => {
            let types = ["image/webp", "image/svg+xml", "image/jpeg", "image/png", "image/*"];
            let body = json::object(vec![
                ("message", json::text("Client did not request a supported media type.")),
                ("accept", Json::List(types.iter().map(|name| json::text(name)).collect())),
            ]);
            let mut line = Vec::new();
            body.write_line(&mut line);
            Response::new(code, "application/json", line)
        }
        407 => response.with_header("Proxy-Authenticate", "Basic realm=\"Fake Realm\""),
        418 => with_body(HTML, TEAPOT.to_string())
            .with_header("x-more-info", "http://tools.ietf.org/html/rfc2324"),
        _ => response,
    }
}

/// The name of a status as the standards have it, which differs from Werkzeug's for a few.
fn phrase(code: i64) -> &'static str {
    match code {
        203 => "Non-Authoritative Information",
        207 => "Multi-Status",
        511 => "Network Authentication Required",
        306 | 449 => "Unknown Status",
        _ => status_name(code).unwrap_or("Unknown Status"),
    }
}

/// One of the codes at random, by their weights.
fn weighted_choice(choices: &[(Integer, f64)]) -> Result<&Integer, HttpError> {
    let mut total = 0.0;
    let mut sums = Vec::with_capacity(choices.len());
    for (_, weight) in choices {
        total += weight;
        sums.push(total);
    }
    let random = os_random(8).iter().fold(0u64, |sum, &byte| sum << 8 | byte as u64) >> 11;
    let wanted = total * (random as f64 / 9007199254740992.0);
    // Python's `bisect`, which also has an answer for sums that aren't in order.
    let (mut low, mut high) = (0, sums.len());
    while low < high {
        let middle = (low + high) / 2;
        if wanted < sums[middle] {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    choices.get(low).map(|(code, _)| code).ok_or(INTERNAL)
}

pub fn status(_: &App, request: &Request, values: &[&str]) -> Reply {
    let codes = values[0];
    let invalid = || Ok(Response::new(400, HTML, b"Invalid status code".to_vec()));
    if !codes.contains(',') {
        return match Integer::parse(codes) {
            Some(code) => status_with_body(request, &code),
            None => invalid(),
        };
    }
    let mut choices = Vec::new();
    for choice in codes.split(',') {
        let (code, _, weight) = partition(choice, ':');
        if weight.contains(':') {
            return Err(INTERNAL);
        }
        let weight = if choice.contains(':') { parse_float(weight) } else { Some(1.0) };
        match (Integer::parse(code), weight) {
            (Some(code), Some(weight)) => choices.push((code, weight)),
            _ => return invalid(),
        }
    }
    status_with_body(request, weighted_choice(&choices)?)
}

/// With `?body=1`, a status that has no body of its own gets one that names it.
fn status_with_body(request: &Request, spelled: &Integer) -> Reply {
    let code = spelled.clamped();
    let mut response = status_response(code).with_integer_code(spelled);
    let wants_body = request.args()?.get("body").map_or(false, is_true);
    if !wants_body || code < 200 || [204, 205, 304, 402, 406, 418].contains(&code) {
        return Ok(response);
    }
    let description = phrase(code);
    response.headers.add("Vary", "Accept");
    let mut body = if prefers_json(request.header("Accept").unwrap_or("")) {
        response.headers.set("Content-Type", "application/json");
        json::object(vec![
            ("code", Json::Number(spelled.to_string())),
            ("description", json::text(description)),
        ])
        .pretty_unsorted()
    } else {
        response.headers.set("Content-Type", "text/plain");
        format!("{} {}", spelled.to_string(), description).into_bytes()
    };
    body.push(b'\n');
    response.set_body(body);
    Ok(response)
}

pub fn cache(app: &App, request: &Request, values: &[&str]) -> Reply {
    let has_date = request.header("If-Modified-Since").map_or(false, |date| !date.is_empty());
    if has_date || request.header("If-None-Match").is_some() {
        return Ok(status_response(304));
    }
    Ok(echo::get(app, request, values)?
        .with_header("Last-Modified", &http_date(now() as u64))
        .with_header("ETag", &format!("\"{}\"", uuid4_hex())))
}

pub fn cache_control(app: &App, request: &Request, values: &[&str]) -> Reply {
    let age = format!("public, max-age={}", canonical(values[0]));
    Ok(echo::get(app, request, values)?.with_header("Cache-Control", &age))
}

/// The entity tags of a header, without their quotes and `W/`.
fn entity_tags(header: Option<&str>) -> Vec<&str> {
    let Some(header) = header.filter(|header| !header.is_empty()) else { return Vec::new() };
    header
        .split(',')
        .map(|tag| {
            let tag = tag.trim_start();
            let tag = tag.strip_prefix("W/").unwrap_or(tag);
            let tag = tag.strip_prefix('"').unwrap_or(tag);
            partition(tag, '"').0
        })
        .collect()
}

pub fn etag(app: &App, request: &Request, values: &[&str]) -> Reply {
    let tag = values[0];
    let excluded = entity_tags(request.header("If-None-Match"));
    let wanted = entity_tags(request.header("If-Match"));
    let has = |tags: &[&str]| tags.contains(&tag) || tags.contains(&"*");
    if !excluded.is_empty() {
        if has(&excluded) {
            return Ok(status_response(304).with_header("ETag", tag));
        }
    } else if !wanted.is_empty() && !has(&wanted) {
        return Ok(status_response(412));
    }
    Ok(echo::get(app, request, values)?.with_header("ETag", tag))
}

/// The status in the query of `/response-headers`, or why it is refused.
fn wanted_status(args: &MultiMap) -> Result<Option<i64>, &'static str> {
    let value = match args.get_all("status") {
        [] => return Ok(None),
        [value] if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) => value,
        _ => return Err("status must be one number from 200 to 599"),
    };
    let status = servable_status(value).ok_or("this status is not allowed")?;
    let redirects = args
        .items()
        .any(|(key, _)| ["location", "refresh"].contains(&key.to_lowercase().as_str()));
    if redirects {
        return Err("a header that redirects is not allowed with a status");
    }
    Ok(Some(status))
}

/// Headers that only the server sets, or that would let a caller do harm with this host's name.
fn is_reserved(header: &str) -> bool {
    const RESERVED: [&str; 10] = [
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
    let header = header.to_lowercase();
    RESERVED.contains(&header.as_str()) || header.starts_with("proxy-")
}

/// Why a `Set-Cookie` is refused: it is malformed, or for another host.
fn cookie_refusal(value: &str, host: &str) -> Option<String> {
    let (pair, _, attributes) = partition(value, ';');
    let (name, has_value, content) = partition(pair, '=');
    let content = content.trim();
    let content =
        content.strip_prefix('"').and_then(|inner| inner.strip_suffix('"')).unwrap_or(content);
    let name = name.trim();
    let is_valid = has_value
        && !name.is_empty()
        && name.bytes().all(is_token_char)
        && content.bytes().all(|byte| (b' '..=b'~').contains(&byte) && byte != b'"' && byte != b'\\');
    if !is_valid {
        return Some(format!("invalid Set-Cookie \"{}\"", value));
    }
    for attribute in attributes.split(';') {
        let (name, _, domain) = partition(attribute, '=');
        if name.trim().replace('\u{130}', "i").to_lowercase() != "domain" {
            continue;
        }
        let domain = domain.trim();
        if !is_own_domain(domain, host) {
            return Some(format!(
                "Set-Cookie Domain must be the request host \"{}\", got \"{}\"",
                host, domain
            ));
        }
    }
    None
}

/// Answers with the headers of the query, and with a body that lists all headers of the answer. The
/// length is one of them, so the body is made again until it says its own length.
pub fn response_headers(_: &App, request: &Request, _: &[&str]) -> Reply {
    let args = request.args()?;
    let refuse = |reason: &str| Ok(plain_error(400, &format!("{}\n", reason)));
    let status = match wanted_status(args) {
        Ok(status) => status,
        Err(reason) => return refuse(reason),
    };
    let pairs: Vec<(&str, &str)> =
        args.all_items().filter(|(key, _)| status.is_none() || *key != "status").collect();
    let is_named = |key: &str, name: &str| key.to_lowercase() == name;
    let types: Vec<&str> = pairs
        .iter()
        .filter(|(key, _)| is_named(key, "content-type"))
        .map(|(_, value)| *value)
        .collect();
    if let Some(reason) = content_type_refusal(&types) {
        return refuse(reason);
    }
    let host = request.cookie_host();
    for (key, value) in &pairs {
        if is_named(key, "set-cookie") {
            if let Some(reason) = cookie_refusal(value, &host) {
                return Ok(json_error(&reason));
            }
        }
    }
    let wanted = MultiMap::new(
        pairs
            .iter()
            .filter(|(key, _)| !is_reserved(key))
            .map(|(key, value)| {
                let key = if is_named(key, "content-type") { "Content-Type" } else { key };
                (key.to_string(), value.to_string())
            })
            .collect(),
    );
    let escapes = !types.iter().all(|content_type| is_inert(content_type));

    let mut response = Response::json(&Json::List(
        wanted
            .groups
            .iter()
            .map(|(key, values)| {
                let values = values.iter().map(|value| json::text(value)).collect();
                Json::List(vec![json::text(key), Json::List(values)])
            })
            .collect(),
    ));
    let shown = |text: &str| if escapes { escape_html(text) } else { text.to_string() };
    // The length settles at once, except in rare cases where two lengths take turns forever.
    for _ in 0..100 {
        let mut listed: Vec<(String, Vec<String>)> = Vec::new();
        for (key, _) in &response.headers.0 {
            let name = shown(key);
            if listed.iter().any(|(known, _)| *known == name) {
                continue;
            }
            let values = response
                .headers
                .0
                .iter()
                .filter(|(other, _)| other.to_lowercase() == key.to_lowercase())
                .map(|(_, value)| shown(value))
                .collect();
            listed.push((name, values));
        }
        let mut next = Response::json(&json::grouped(&listed));
        for (key, value) in wanted.all_items() {
            if key == "Content-Type" {
                next.headers.set(key, value);
            } else {
                next.headers.add(key, value);
            }
        }
        let is_settled = next.full_body() == response.full_body();
        response = next;
        if is_settled {
            break;
        }
    }
    Ok(match status {
        Some(status) => response.with_code(status),
        None => response,
    })
}
