//! Views whose body is the point: random or fixed bytes, slow ones, links and pictures.

use super::{canonical, json_error, number};
use crate::app::App;
use crate::clock::pause;
use crate::forms::MultiMap;
use crate::json;
use crate::media::accepts_any_type;
use crate::pages;
use crate::random::Random;
use crate::request::Request;
use crate::response::{HTML, HttpError, INTERNAL, PLAIN, Reply, Response};
use crate::seconds::parse_seconds;
use crate::text::{Integer, base64_decode, general_format, parse_float};

use super::is_true;
use super::statuses::{fixed, status_response};

const BYTES_LIMIT: i64 = 100 * 1024;
const DRIP_LIMIT: i64 = 10 * 1024 * 1024;
const CHUNK_SIZE: usize = 10 * 1024;
const BINARY: &str = "application/octet-stream";

pub fn stream_messages(_: &App, request: &Request, values: &[&str]) -> Reply {
    let mut facts = request.describe(&["url", "args", "headers", "origin"])?;
    let count = number(values[0]).min(100);
    let headers = vec![("Content-Type", "application/json".to_string())];
    Ok(Response::stream(
        headers,
        Box::new(move |sink| {
            facts.push(("id", json::Json::Null));
            let mut message = json::object(facts);
            for id in 0..count {
                if let json::Json::Object(fields) = &mut message {
                    if let Some(last) = fields.last_mut() {
                        last.1 = json::Json::Number(id.to_string());
                    }
                }
                let mut line = Vec::with_capacity(512);
                message.write_line(&mut line);
                line.push(b'\n');
                sink.write(&line)?;
            }
            Ok(())
        }),
    ))
}

fn whole_milliseconds(seconds: f64) -> Result<f64, HttpError> {
    let milliseconds = seconds * 1000.0;
    if milliseconds.is_finite() { Ok(milliseconds.trunc() / 1000.0) } else { Err(INTERNAL) }
}

fn timing(name: &str, seconds: f64, description: &str) -> String {
    format!("{};dur={:.2};desc=\"{}\"", name, seconds * 1000.0, description)
}

pub fn delay(_: &App, request: &Request, values: &[&str]) -> Reply {
    let seconds = match parse_seconds(values[0]) {
        Ok(seconds) => seconds,
        Err(error) => return Ok(json_error(&format!("invalid duration: {}", error))),
    };
    if seconds < 0.0 {
        return Ok(json_error(&format!(
            "invalid duration: duration {}s shorter than 0s",
            general_format(seconds)
        )));
    }
    let seconds = whole_milliseconds(seconds.min(10.0))?;
    pause(seconds);
    let facts = request.describe(&["url", "args", "form", "data", "origin", "headers", "files"])?;
    Ok(Response::json(&json::object(facts))
        .with_header("Server-Timing", &timing("initial_delay", seconds, "initial delay")))
}

fn float_argument(args: &MultiMap, name: &str, default: f64) -> Result<f64, HttpError> {
    args.get(name).map_or(Ok(default), |value| parse_float(value).ok_or(INTERNAL))
}

/// Rounds half to even, as Python's `round` does.
fn round_half_even(value: f64) -> f64 {
    let rounded = value.round();
    let is_tie = (value - value.trunc()).abs() == 0.5;
    if is_tie && rounded % 2.0 != 0.0 { rounded - value.signum() } else { rounded }
}

pub fn drip(_: &App, request: &Request, _: &[&str]) -> Reply {
    let args = request.args()?;
    let duration = float_argument(args, "duration", 2.0)?;
    let count = match args.get("numbytes") {
        None => 10,
        Some(value) => Integer::parse(value).ok_or(INTERNAL)?.clamped().min(DRIP_LIMIT),
    };
    let code = Integer::parse(args.get("code").unwrap_or("200")).ok_or(INTERNAL)?;
    if count <= 0 {
        return Ok(Response::new(400, HTML, b"number of bytes must be positive".to_vec()));
    }
    let delay = whole_milliseconds(float_argument(args, "delay", 0.0)?)?;
    let duration = whole_milliseconds(duration)?;
    let step = if count > 1 {
        let nanoseconds = round_half_even(duration * 1e9);
        if !nanoseconds.is_finite() {
            return Err(INTERNAL);
        }
        let gaps = count as i128 - 1;
        // The quotient rounded up, so that the pauses don't end too early.
        -(-(nanoseconds as i128)).div_euclid(gaps) as f64 / 1e9
    } else {
        duration
    };
    pause(delay);

    let timings = [
        timing("total_duration", delay + duration, "total request duration"),
        timing("initial_delay", delay, "initial delay"),
        timing("write_duration", duration, "duration of writes after initial delay"),
        timing("pause_per_write", step, "computed pause between writes"),
    ];
    let mut headers =
        vec![("Content-Type", BINARY.to_string()), ("Server-Timing", timings.join(", "))];
    if !args.get("chunked").map_or(false, is_true) {
        headers.push(("Content-Length", count.to_string()));
    }
    let response = Response::stream(
        headers,
        Box::new(move |sink| {
            if step == 0.0 {
                return sink.write(&vec![b'*'; count as usize]);
            }
            for at in 0..count {
                sink.write(b"*")?;
                if at < count - 1 {
                    pause(step);
                }
            }
            Ok(())
        }),
    );
    Ok(response.with_integer_code(&code))
}

pub fn decode_base64(_: &App, _: &Request, values: &[&str]) -> Reply {
    let encoded = values[0].replace('-', "+").replace('_', "/");
    let decoded = base64_decode(encoded.as_bytes(), false)
        .filter(|decoded| std::str::from_utf8(decoded).is_ok())
        .unwrap_or_else(|| b"Incorrect Base64 data try: SFRUUEJJTiBpcyBhd2Vzb21l".to_vec());
    Ok(Response::new(200, PLAIN, decoded))
}

/// A generator with the `seed` of the query, or with one from the system.
fn generator(args: &MultiMap) -> Result<Random, HttpError> {
    match args.get_any_case("seed") {
        None => Ok(Random::from_system()),
        Some(seed) => Ok(Random::from_seed(&Integer::parse(seed).ok_or(INTERNAL)?.words())),
    }
}

fn chunk_size(args: &MultiMap) -> Result<usize, HttpError> {
    match args.get_any_case("chunk_size") {
        None => Ok(CHUNK_SIZE),
        Some(size) => Ok(Integer::parse(size).ok_or(INTERNAL)?.clamped().max(1) as usize),
    }
}

pub fn random_bytes(_: &App, request: &Request, values: &[&str]) -> Reply {
    let mut random = generator(request.args()?)?;
    let bytes = (0..number(values[0]).min(BYTES_LIMIT)).map(|_| random.byte()).collect();
    Ok(Response::new(200, BINARY, bytes))
}

pub fn stream_random_bytes(_: &App, request: &Request, values: &[&str]) -> Reply {
    let args = request.args()?;
    let mut random = generator(args)?;
    let chunk_size = chunk_size(args)?;
    let count = number(values[0]).min(BYTES_LIMIT) as usize;
    Ok(Response::stream(
        vec![("Content-Type", BINARY.to_string())],
        Box::new(move |sink| {
            let mut left = count;
            while left > 0 {
                let size = left.min(chunk_size);
                let chunk: Vec<u8> = (0..size).map(|_| random.byte()).collect();
                sink.write(&chunk)?;
                left -= size;
            }
            Ok(())
        }),
    ))
}

/// The first and last byte of the header `Range`, as httpbin reads it. They may be out of bounds.
fn requested_range(header: Option<&str>, size: i64) -> (i64, i64) {
    let range = header.map(|header| header.trim()).filter(|header| header.starts_with("bytes"));
    let parts: Vec<&str> = range.unwrap_or("").split('=').collect();
    let (mut first, mut last) = (None, None);
    if let [_, bounds] = parts.as_slice() {
        let mut bounds = bounds.split('-').map(|bound| Integer::parse(bound).map(|n| n.clamped()));
        first = bounds.next().flatten();
        last = bounds.next().flatten();
    }
    match (first, last) {
        (None, None) => (0, size - 1),
        (None, Some(count)) => (0.max(size.saturating_sub(count)), size - 1),
        (Some(first), last) => (first, last.unwrap_or(size - 1)),
    }
}

pub fn range(_: &App, request: &Request, values: &[&str]) -> Reply {
    let size = number(values[0]);
    let tag = format!("range{}", canonical(values[0]));
    let mut headers = vec![("ETag", tag), ("Accept-Ranges", "bytes".to_string())];
    let empty = |headers: Vec<(&str, String)>, code: i64| {
        let mut response = Response::empty().with_code(code);
        let content_type = std::mem::take(&mut response.headers.0);
        response.headers.0 =
            headers.into_iter().map(|(name, value)| (name.to_string(), value)).collect();
        response.headers.0.extend(content_type);
        response
    };
    if size <= 0 || size > BYTES_LIMIT {
        let mut response = empty(headers, 404);
        response.set_body(b"number of bytes must be in the range (0, 102400]".to_vec());
        return Ok(response);
    }
    let args = request.args()?;
    let chunk_size = chunk_size(args)?;
    let pause_per_byte = float_argument(args, "duration", 0.0)? / size as f64;
    let (first, last) = requested_range(request.header("Range"), size);
    if first > last || !(0..size).contains(&first) || !(0..size).contains(&last) {
        headers.push(("Content-Range", format!("bytes */{}", size)));
        headers.push(("Content-Length", "0".to_string()));
        return Ok(empty(headers, 416));
    }
    headers.insert(0, ("Content-Type", BINARY.to_string()));
    headers.push(("Content-Length", (last + 1 - first).to_string()));
    headers.push(("Content-Range", format!("bytes {}-{}/{}", first, last, size)));
    let code = if first == 0 && last == size - 1 { 200 } else { 206 };
    let response = Response::stream(
        headers,
        Box::new(move |sink| {
            let bytes: Vec<u8> = (first..=last).map(|at| b'a' + (at % 26) as u8).collect();
            for chunk in bytes.chunks(chunk_size) {
                // Only a chunk that isn't full waits before it is sent.
                let wait = pause_per_byte * chunk.len() as f64;
                if chunk.len() < chunk_size {
                    pause(wait);
                    sink.write(chunk)?;
                } else {
                    sink.write(chunk)?;
                    pause(wait);
                }
            }
            Ok(())
        }),
    );
    Ok(response.with_code(code))
}

pub fn link_page(_: &App, _: &Request, values: &[&str]) -> Reply {
    let count = number(values[0]).clamp(1, 200);
    let current = number(values[1]);
    let mut page = String::from("<html><head><title>Links</title></head><body>");
    for at in 0..count {
        if at == current {
            page.push_str(&format!("{} ", at));
        } else {
            page.push_str(&format!("<a href='/links/{}/{}'>{}</a> ", count, at, at));
        }
    }
    page.push_str("</body></html>");
    Ok(Response::html(&page))
}

pub fn png(app: &App) -> Reply {
    pages::image(app, "pig_icon.png", "image/png")
}

pub fn jpeg(app: &App) -> Reply {
    pages::image(app, "jackal.jpg", "image/jpeg")
}

pub fn webp(app: &App) -> Reply {
    pages::image(app, "wolf_1.webp", "image/webp")
}

pub fn svg(app: &App) -> Reply {
    pages::image(app, "svg_logo.svg", "image/svg+xml")
}

/// The picture in the first of its formats that the client accepts.
pub fn image(app: &App, request: &Request, _: &[&str]) -> Reply {
    fixed(request, || {
        let Some(accept) = request.header("Accept") else { return png(app) };
        let accept = accept.to_lowercase();
        if accept.contains("image/webp") {
            webp(app)
        } else if accept.contains("image/svg+xml") {
            svg(app)
        } else if accept.contains("image/jpeg") {
            jpeg(app)
        } else if accept.contains("image/png") || accept.contains("image/*") || accepts_any_type(&accept) {
            png(app)
        } else {
            Ok(status_response(406))
        }
    })
}
