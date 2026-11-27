//! Dynamic data: delays, drips, random bytes and byte ranges.

use std::sync::LazyLock;
use std::time::Duration;

use axum::body::Body;
use axum::extract::Path;
use axum::response::Response;
use bytes::Bytes;
use futures_util::stream::{self, Stream, StreamExt};
use regex::Regex;
use serde_json::Value;

use crate::formats::int_segment;
use crate::http::{
    check_methods, error_page, error_response, internal_error, jsonify, response, set_header, Req,
    GET, HTML_UTF8,
};
use crate::inspect::BODY_ECHO_METHODS;
use crate::mt::PyRandom;
use crate::status::is_true_param;
use crate::util::{json_quote, py_float, py_g, py_int};

const OCTET_STREAM: &str = "application/octet-stream";

static DECIMAL_SECONDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[+-]?(?:[0-9](?:_?[0-9])*(?:\.(?:[0-9](?:_?[0-9])*)?)?|\.[0-9](?:_?[0-9])*)(?:[eE][+-]?[0-9](?:_?[0-9])*)?$").unwrap()
});
static HEX_SECONDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[+-]?0[xX](?:_?[0-9a-fA-F])*(?:\.(?:[0-9a-fA-F](?:_?[0-9a-fA-F])*)?)?[pP][+-]?[0-9](?:_?[0-9])*$").unwrap()
});
static INFINITE_SECONDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[+-]?inf(?:inity)?$").unwrap());

/// Python's `float.fromhex` for the forms HEX_SECONDS accepts.
fn from_hex(text: &str) -> f64 {
    let (negative, rest) = match text.as_bytes()[0] {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let rest = &rest[2..];
    let (mantissa, exponent) = rest.split_once(['p', 'P']).unwrap_or((rest, "0"));
    let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut value = 0f64;
    for c in int_part.chars().chain(frac_part.chars()) {
        value = value * 16.0 + c.to_digit(16).unwrap_or(0) as f64;
    }
    let exponent: i32 = exponent.parse().unwrap_or(i32::MAX);
    let shift = exponent.saturating_sub(4 * frac_part.len() as i32);
    let value = value * 2f64.powi(shift);
    if negative { -value } else { value }
}

/// `parse_seconds`: a number of seconds; NaN and infinities are refused.
fn parse_seconds(text: &str) -> Result<f64, String> {
    let out_of_range = || format!("parsing {}: value out of range", json_quote(text));
    // An infinity is returned as is (only overflow is refused).
    if INFINITE_SECONDS.is_match(text) {
        return Ok(if text.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    let unsigned = text.trim_start_matches(['+', '-']);
    let mantissa = unsigned.get(2..).unwrap_or("").split(['p', 'P']).next().unwrap_or("");
    let value = if DECIMAL_SECONDS.is_match(text) {
        text.replace('_', "").parse::<f64>().map_err(|_| out_of_range())?
    } else if HEX_SECONDS.is_match(text) && mantissa.chars().any(|c| c.is_ascii_hexdigit()) {
        from_hex(&text.replace('_', ""))
    } else {
        return Err(format!("parsing {}: invalid syntax", json_quote(text)));
    };
    if value.is_infinite() {
        return Err(out_of_range());
    }
    Ok(value)
}

/// Seconds truncated to whole milliseconds.
fn whole_milliseconds(seconds: f64) -> f64 {
    (seconds * 1000.0).trunc() as i64 as f64 / 1000.0
}

fn server_timing(entries: &[(&str, f64, &str)]) -> String {
    entries
        .iter()
        .map(|(name, seconds, description)| format!("{name};dur={:.2};desc=\"{description}\"", seconds * 1000.0))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn sleep_seconds(seconds: f64) {
    if seconds > 0.0 && seconds.is_finite() {
        tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
    }
}

pub async fn delay(Path(delay): Path<String>, req: Req) -> Response {
    if let Some(res) = check_methods(&req, BODY_ECHO_METHODS) {
        return res;
    }
    let delay = match parse_seconds(&delay) {
        Ok(d) => d,
        Err(e) => return error_response(400, &format!("invalid duration: {e}")),
    };
    if delay < 0.0 {
        return error_response(
            400,
            &format!("invalid duration: duration {}s shorter than 0s", py_g(delay)),
        );
    }
    let delay = whole_milliseconds(delay.min(10.0));
    sleep_seconds(delay).await;
    let mut res = jsonify(&Value::Object(
        req.get_dict(&["url", "args", "form", "data", "origin", "headers", "files"]),
    ));
    set_header(
        &mut res,
        "server-timing",
        &server_timing(&[("initial_delay", delay, "initial delay")]),
    );
    res
}

/// Query parameters with their first values, `CaseInsensitiveDict` style.
struct Params(Vec<(String, String)>);

impl Params {
    fn new(req: &Req) -> Self {
        let mut out: Vec<(String, String)> = Vec::new();
        for (k, v) in req.args() {
            if !out.iter().any(|(seen, _)| *seen == k) {
                out.push((k, v));
            }
        }
        Params(out)
    }

    /// `dict.get`: an exact key.
    fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// `__getitem__` / `__contains__`: any case.
    fn get_any_case(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k.to_lowercase() == key)
            .map(|(_, v)| v.as_str())
    }
}

fn body_stream<S>(stream: S) -> Body
where
    S: Stream<Item = Bytes> + Send + 'static,
{
    Body::from_stream(stream.map(Ok::<Bytes, std::io::Error>))
}

/// Status codes outside what hyper can send become a 500, where Werkzeug
/// would send any integer.
fn code_status(code: i128) -> Option<axum::http::StatusCode> {
    u16::try_from(code).ok().and_then(|c| axum::http::StatusCode::from_u16(c).ok())
}

pub async fn drip(req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let args = Params::new(&req);
    let parsed = (|| {
        let duration = py_float(args.get("duration").unwrap_or("2"))?;
        let numbytes = py_int(args.get("numbytes").unwrap_or("10"))?.min(10 * 1024 * 1024);
        let code = py_int(args.get("code").unwrap_or("200"))?;
        Some((duration, numbytes, code))
    })();
    let Some((duration, numbytes, code)) = parsed else { return internal_error() };
    if numbytes <= 0 {
        return response(400, HTML_UTF8, "number of bytes must be positive");
    }
    let Some(delay) = py_float(args.get("delay").unwrap_or("0")) else { return internal_error() };
    let delay = whole_milliseconds(delay);
    let duration = whole_milliseconds(duration);
    let pause = if numbytes > 1 {
        let total_ns = (duration * 1e9).round_ties_even() as i128;
        let per = total_ns.div_euclid(numbytes - 1) + i128::from(total_ns.rem_euclid(numbytes - 1) != 0);
        per as f64 / 1e9
    } else {
        duration
    };
    let Some(status) = code_status(code) else { return internal_error() };
    if delay > 0.0 {
        sleep_seconds(delay).await;
    }
    let numbytes = numbytes as usize;
    let chunked = is_true_param(args.get("chunked").unwrap_or(""));
    // A stream, never a sized body, so hyper adds no Content-Length of its
    // own when the caller asked for chunked.
    let body = if pause == 0.0 {
        body_stream(stream::once(async move { Bytes::from(vec![b'*'; numbytes]) }))
    } else {
        body_stream(stream::unfold(0usize, move |i| async move {
            if i >= numbytes {
                return None;
            }
            if i > 0 {
                sleep_seconds(pause).await;
            }
            Some((Bytes::from_static(b"*"), i + 1))
        }))
    };
    let mut res = Response::new(body);
    *res.status_mut() = status;
    set_header(&mut res, "content-type", OCTET_STREAM);
    set_header(
        &mut res,
        "server-timing",
        &server_timing(&[
            ("total_duration", delay + duration, "total request duration"),
            ("initial_delay", delay, "initial delay"),
            ("write_duration", duration, "duration of writes after initial delay"),
            ("pause_per_write", pause, "computed pause between writes"),
        ]),
    );
    if !chunked {
        set_header(&mut res, "content-length", &numbytes.to_string());
    }
    res
}

/// The seeded generator, or None when the seed is not an integer.
fn seeded(params: &Params) -> Option<PyRandom> {
    match params.get_any_case("seed") {
        Some(seed) => py_int(seed).map(PyRandom::from_seed),
        None => Some(PyRandom::from_entropy()),
    }
}

fn chunk_size(params: &Params) -> Option<usize> {
    match params.get_any_case("chunk_size") {
        Some(value) => py_int(value).map(|v| v.clamp(1, usize::MAX as i128) as usize),
        None => Some(10 * 1024),
    }
}

pub async fn bytes(Path(n): Path<String>, req: Req) -> Response {
    let Some(n) = int_segment(&n) else { return error_page(404) };
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let n = n.min(100 * 1024) as usize;
    let Some(mut rng) = seeded(&Params::new(&req)) else { return internal_error() };
    let data: Vec<u8> = (0..n).map(|_| rng.byte()).collect();
    response(200, OCTET_STREAM, data)
}

pub async fn stream_bytes(Path(n): Path<String>, req: Req) -> Response {
    let Some(n) = int_segment(&n) else { return error_page(404) };
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let n = n.min(100 * 1024) as usize;
    let params = Params::new(&req);
    let (Some(mut rng), Some(chunk)) = (seeded(&params), chunk_size(&params)) else {
        return internal_error();
    };
    let data: Vec<u8> = (0..n).map(|_| rng.byte()).collect();
    let chunks: Vec<Bytes> = data.chunks(chunk).map(Bytes::copy_from_slice).collect();
    let mut res = Response::new(body_stream(stream::iter(chunks)));
    set_header(&mut res, "content-type", OCTET_STREAM);
    res
}

/// The first and last byte positions of a `Range: bytes=a-b` header, either
/// of which may be missing.
fn parse_request_range(text: Option<&str>) -> (Option<i128>, Option<i128>) {
    let Some(text) = text.filter(|t| !t.is_empty()) else { return (None, None) };
    let text = text.trim();
    if !text.starts_with("bytes") {
        return (None, None);
    }
    let components: Vec<&str> = text.split('=').collect();
    if components.len() != 2 {
        return (None, None);
    }
    let bounds: Vec<&str> = components[1].split('-').collect();
    let right = bounds.get(1).and_then(|v| py_int(v));
    let left = bounds.first().and_then(|v| py_int(v));
    (left, right)
}

pub async fn range(Path(numbytes): Path<String>, req: Req) -> Response {
    let Some(numbytes) = int_segment(&numbytes) else { return error_page(404) };
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let numbytes = numbytes as i128;
    let etag = format!("range{numbytes}");
    if numbytes <= 0 || numbytes > 100 * 1024 {
        let mut res = response(404, HTML_UTF8, "number of bytes must be in the range (0, 102400]");
        set_header(&mut res, "etag", &etag);
        set_header(&mut res, "accept-ranges", "bytes");
        return res;
    }
    let params = Params::new(&req);
    let Some(chunk) = chunk_size(&params) else { return internal_error() };
    let Some(duration) = py_float(params.get("duration").unwrap_or("0")) else {
        return internal_error();
    };
    let pause_per_byte = duration / numbytes as f64;

    let (first, last) = match parse_request_range(req.env_header("range").as_deref()) {
        (None, None) => (0, numbytes - 1),
        (None, Some(last)) => ((numbytes - last).max(0), numbytes - 1),
        (Some(first), None) => (first, numbytes - 1),
        (Some(first), Some(last)) => (first, last),
    };
    if first > last || !(0..numbytes).contains(&first) || !(0..numbytes).contains(&last) {
        let mut res = response(416, HTML_UTF8, "");
        set_header(&mut res, "etag", &etag);
        set_header(&mut res, "accept-ranges", "bytes");
        set_header(&mut res, "content-range", &format!("bytes */{numbytes}"));
        set_header(&mut res, "content-length", "0");
        return res;
    }

    let data: Vec<u8> = (first..=last).map(|i| b'a' + (i % 26) as u8).collect();
    let chunks: Vec<Bytes> = data.chunks(chunk).map(Bytes::copy_from_slice).collect();
    let body = body_stream(stream::iter(chunks).then(move |c| async move {
        sleep_seconds(pause_per_byte * c.len() as f64).await;
        c
    }));
    let mut res = Response::new(body);
    *res.status_mut() = crate::http::status(if first == 0 && last == numbytes - 1 { 200 } else { 206 });
    set_header(&mut res, "content-type", OCTET_STREAM);
    set_header(&mut res, "etag", &etag);
    set_header(&mut res, "accept-ranges", "bytes");
    set_header(&mut res, "content-length", &(last + 1 - first).to_string());
    set_header(&mut res, "content-range", &format!("bytes {first}-{last}/{numbytes}"));
    res
}
