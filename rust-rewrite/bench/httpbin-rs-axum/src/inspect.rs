//! Request inspection: echoes of the request, compressed echoes, streams,
//! caching and /dump/request.

use std::io::Write;
use std::sync::LazyLock;

use axum::body::Body;
use axum::extract::Path;
use axum::http::Version;
use axum::response::Response;
use bytes::Bytes;
use regex::Regex;
use serde_json::{json, Map, Value};

use crate::formats::int_segment;
use crate::http::{check_methods, error_page, jsonify, response, set_header, Req, GET};
use crate::status::status_code;
use crate::util::{latin1, py_json};

/// Methods whose body is echoed; QUERY is a safe method with a body.
pub const BODY_ECHO_METHODS: &[&str] = &["GET", "POST", "PUT", "DELETE", "PATCH", "TRACE", "QUERY"];

const ECHO_KEYS: &[&str] = &["url", "args", "form", "data", "origin", "headers", "files", "json"];

pub async fn ip(req: Req) -> Response {
    check_methods(&req, GET).unwrap_or_else(|| jsonify(&json!({ "origin": req.origin() })))
}

pub async fn uuid(req: Req) -> Response {
    check_methods(&req, GET)
        .unwrap_or_else(|| jsonify(&json!({ "uuid": uuid::Uuid::new_v4().to_string() })))
}

pub async fn headers(req: Req) -> Response {
    check_methods(&req, GET)
        .unwrap_or_else(|| jsonify(&Value::Object(req.get_dict(&["headers"]))))
}

pub async fn user_agent(req: Req) -> Response {
    check_methods(&req, GET)
        .unwrap_or_else(|| jsonify(&json!({ "user-agent": req.env_header("user-agent") })))
}

pub fn view_get(req: &Req) -> Response {
    jsonify(&Value::Object(req.get_dict(&["url", "args", "headers", "origin"])))
}

pub async fn get(req: Req) -> Response {
    check_methods(&req, GET).unwrap_or_else(|| view_get(&req))
}

pub async fn anything(req: Req) -> Response {
    check_methods(&req, BODY_ECHO_METHODS).unwrap_or_else(|| {
        jsonify(&Value::Object(req.get_dict(&[
            "url", "args", "headers", "origin", "method", "form", "data", "files", "json",
        ])))
    })
}

fn echo(req: &Req, method: &str) -> Response {
    check_methods(req, &[method]).unwrap_or_else(|| jsonify(&Value::Object(req.get_dict(ECHO_KEYS))))
}

pub async fn post(req: Req) -> Response {
    echo(&req, "POST")
}

pub async fn put(req: Req) -> Response {
    echo(&req, "PUT")
}

pub async fn patch(req: Req) -> Response {
    echo(&req, "PATCH")
}

pub async fn delete(req: Req) -> Response {
    echo(&req, "DELETE")
}

/// The echo the compression endpoints encode, with its flag set.
fn compressed_echo(req: &Req, flag: &str) -> Vec<u8> {
    let mut dict = req.get_dict(&["origin", "headers"]);
    dict.insert("method".into(), Value::from(req.method.as_str()));
    dict.insert(flag.into(), Value::Bool(true));
    crate::http::json_body(&Value::Object(dict)).into_bytes()
}

fn encoded(data: Vec<u8>, encoding: &str) -> Response {
    let mut res = response(200, "application/json", data);
    set_header(&mut res, "content-encoding", encoding);
    res
}

pub async fn gzip(req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(4));
    let compressed = encoder
        .write_all(&compressed_echo(&req, "gzipped"))
        .and_then(|_| encoder.finish());
    match compressed {
        Ok(data) => encoded(data, "gzip"),
        Err(_) => crate::http::internal_error(),
    }
}

pub async fn deflate(req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let compressed = encoder
        .write_all(&compressed_echo(&req, "deflated"))
        .and_then(|_| encoder.finish());
    match compressed {
        Ok(data) => encoded(data, "deflate"),
        Err(_) => crate::http::internal_error(),
    }
}

pub async fn brotli(req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let input = compressed_echo(&req, "brotli");
    let mut output = Vec::new();
    let params = brotli::enc::BrotliEncoderParams::default();
    match brotli::BrotliCompress(&mut &input[..], &mut output, &params) {
        Ok(_) => encoded(output, "br"),
        Err(_) => crate::http::internal_error(),
    }
}

pub async fn zstd(req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    match zstd::bulk::compress(&compressed_echo(&req, "zstd"), 3) {
        Ok(data) => encoded(data, "zstd"),
        Err(_) => crate::http::internal_error(),
    }
}

/// n JSON lines (at most 100), streamed.
pub async fn stream(Path(n): Path<String>, req: Req) -> Response {
    let Some(n) = int_segment(&n) else { return error_page(404) };
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let base = req.get_dict(&["url", "args", "headers", "origin"]);
    let lines = (0..n.min(100)).map(move |i| {
        let mut line: Map<String, Value> = base.clone();
        line.insert("id".into(), Value::from(i));
        let mut text = py_json(&Value::Object(line), false, false);
        text.push('\n');
        Ok::<Bytes, std::io::Error>(Bytes::from(text))
    });
    let mut res = Response::new(Body::from_stream(futures_util::stream::iter(lines)));
    set_header(&mut res, "content-type", "application/json");
    res
}

pub async fn cache(req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let modified_since = req.header("if-modified-since").filter(|v| !v.is_empty());
    let none_match = req.header("if-none-match");
    if modified_since.is_none() && none_match.is_none() {
        let mut res = view_get(&req);
        set_header(&mut res, "last-modified", &httpdate::fmt_http_date(std::time::SystemTime::now()));
        set_header(&mut res, "etag", &format!("\"{}\"", uuid::Uuid::new_v4().simple()));
        res
    } else {
        status_code(304)
    }
}

pub async fn cache_control(Path(value): Path<String>, req: Req) -> Response {
    let Some(value) = int_segment(&value) else { return error_page(404) };
    check_methods(&req, GET).unwrap_or_else(|| {
        let mut res = view_get(&req);
        set_header(&mut res, "cache-control", &format!("public, max-age={value}"));
        res
    })
}

static ETAG_PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\s*(W/)?"?([^"]*)"?\s*"#).unwrap());

/// An If-Match style list of entity tags, quotes and W/ removed.
fn parse_multi_value_header(value: Option<String>) -> Vec<String> {
    let Some(value) = value.filter(|v| !v.is_empty()) else { return Vec::new() };
    value
        .split(',')
        .filter_map(|part| ETAG_PART.captures(part).map(|c| c[2].to_string()))
        .collect()
}

pub async fn etag(Path(etag): Path<String>, req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let if_none_match = parse_multi_value_header(req.header("if-none-match"));
    let if_match = parse_multi_value_header(req.header("if-match"));
    let star = "*".to_string();
    if !if_none_match.is_empty() {
        if if_none_match.contains(&etag) || if_none_match.contains(&star) {
            let mut res = status_code(304);
            set_header(&mut res, "etag", &etag);
            return res;
        }
    } else if !if_match.is_empty() && !if_match.contains(&etag) && !if_match.contains(&star) {
        return status_code(412);
    }
    let mut res = view_get(&req);
    set_header(&mut res, "etag", &etag);
    res
}

/// `x-custom-thing` as `X-Custom-Thing`.
fn canonical_header_name(name: &str) -> String {
    name.split('-')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// The request in its HTTP/1.x form: request line, Host, the other headers
/// sorted by name, then the body (re-chunked if it came chunked).
pub fn dump_request(req: &Req) -> Response {
    let target = req.target();
    let protocol = match req.version {
        Version::HTTP_10 => "HTTP/1.0",
        _ => "HTTP/1.1",
    };
    let mut lines = vec![
        format!("{} {} {}", req.method, target, protocol),
        format!("Host: {}", req.host()),
    ];
    let chunked = req
        .header("transfer-encoding")
        .is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    if chunked {
        lines.push("Transfer-Encoding: chunked".into());
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    for name in req.headers.keys() {
        let canonical = canonical_header_name(&name.as_str().replace('_', "-"));
        if matches!(canonical.as_str(), "Host" | "Transfer-Encoding" | "Trailer") {
            continue;
        }
        let value: Vec<String> = req.headers.get_all(name).iter().map(|v| latin1(v.as_bytes())).collect();
        let value = value.join(",");
        if matches!(canonical.as_str(), "Content-Type" | "Content-Length") && value.is_empty() {
            continue;
        }
        headers.push((canonical, value));
    }
    headers.sort_by(|a, b| a.0.cmp(&b.0));
    lines.extend(headers.into_iter().map(|(k, v)| format!("{k}: {v}")));
    let mut out: Vec<u8> = lines.join("\r\n").chars().map(|c| c as u8).collect();
    out.extend_from_slice(b"\r\n\r\n");
    if chunked {
        if !req.body.is_empty() {
            out.extend_from_slice(format!("{:x}\r\n", req.body.len()).as_bytes());
            out.extend_from_slice(&req.body);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"0\r\n\r\n");
    } else {
        out.extend_from_slice(&req.body);
    }
    response(200, crate::http::TEXT_UTF8, out)
}
