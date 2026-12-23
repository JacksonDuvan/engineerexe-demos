//! Views that answer with the request itself.

use crate::app::App;
use crate::compress;
use crate::json::{self, Json};
use crate::random::uuid4;
use crate::request::Request;
use crate::response::{PLAIN, Reply, Response};
use crate::text::to_latin1;

type Facts = Vec<(&'static str, Json)>;

fn answer(facts: Facts) -> Response {
    Response::json(&json::object(facts))
}

pub fn ip(_: &App, request: &Request, _: &[&str]) -> Reply {
    Ok(answer(vec![("origin", json::text(request.origin()))]))
}

pub fn uuid(_: &App, _: &Request, _: &[&str]) -> Reply {
    Ok(answer(vec![("uuid", json::text(&uuid4()))]))
}

pub fn headers(_: &App, request: &Request, _: &[&str]) -> Reply {
    Ok(answer(request.describe(&["headers"])?))
}

pub fn user_agent(_: &App, request: &Request, _: &[&str]) -> Reply {
    request.args()?;
    let agent = request.header("User-Agent").map_or(Json::Null, json::text);
    Ok(answer(vec![("user-agent", agent)]))
}

pub fn get(_: &App, request: &Request, _: &[&str]) -> Reply {
    Ok(answer(request.describe(&["url", "args", "headers", "origin"])?))
}

pub fn anything(_: &App, request: &Request, _: &[&str]) -> Reply {
    let facts = request.describe(&[
        "url", "args", "headers", "origin", "method", "form", "data", "files", "json",
    ])?;
    Ok(answer(facts))
}

pub fn with_body(_: &App, request: &Request, _: &[&str]) -> Reply {
    let facts =
        request.describe(&["url", "args", "form", "data", "origin", "headers", "files", "json"])?;
    Ok(answer(facts))
}

/// Answers with a flag that names the coding, in that coding.
fn encoded(request: &Request, flag: &'static str, coding: &str, encode: fn(&[u8]) -> Vec<u8>) -> Reply {
    let mut facts = request.describe(&["origin", "headers", "method"])?;
    facts.push((flag, Json::Bool(true)));
    let mut response = answer(facts);
    let packed = encode(response.full_body());
    response.set_body(packed);
    Ok(response.with_header("Content-Encoding", coding))
}

pub fn gzip(_: &App, request: &Request, _: &[&str]) -> Reply {
    encoded(request, "gzipped", "gzip", compress::gzip)
}

pub fn deflate(_: &App, request: &Request, _: &[&str]) -> Reply {
    encoded(request, "deflated", "deflate", compress::zlib)
}

pub fn brotli(_: &App, request: &Request, _: &[&str]) -> Reply {
    encoded(request, "brotli", "br", compress::brotli)
}

pub fn zstd(_: &App, request: &Request, _: &[&str]) -> Reply {
    encoded(request, "zstd", "zstd", compress::zstd)
}

fn canonical_name(name: &str) -> String {
    let words: Vec<String> = name
        .split('-')
        .map(|word| {
            let (first, rest) = word.split_at(word.len().min(1));
            first.to_ascii_uppercase() + &rest.to_ascii_lowercase()
        })
        .collect();
    words.join("-")
}

/// The request as it came, with its headers in order.
pub fn dump_request(_: &App, request: &Request, _: &[&str]) -> Reply {
    let mut lines = vec![
        format!(
            "{} {} HTTP/{}.{}",
            request.method, request.raw_uri, request.version.0, request.version.1
        ),
        format!("Host: {}", request.host),
    ];
    let is_chunked = request.is_chunked();
    if is_chunked {
        lines.push("Transfer-Encoding: chunked".to_string());
    }
    let mut headers: Vec<(String, &str)> = request
        .headers
        .iter()
        .map(|(name, value)| (canonical_name(name), value.as_str()))
        .filter(|(name, _)| !["Host", "Transfer-Encoding", "Trailer"].contains(&name.as_str()))
        .collect();
    headers.sort_by(|a, b| a.0.cmp(&b.0));
    lines.extend(headers.iter().map(|(name, value)| format!("{}: {}", name, value)));

    let mut dump = Vec::new();
    to_latin1(&lines.join("\r\n"), &mut dump);
    dump.extend_from_slice(b"\r\n\r\n");
    let body = request.whole_body()?;
    if is_chunked {
        if !body.is_empty() {
            dump.extend_from_slice(format!("{:x}\r\n", body.len()).as_bytes());
            dump.extend_from_slice(body);
            dump.extend_from_slice(b"\r\n");
        }
        dump.extend_from_slice(b"0\r\n\r\n");
    } else {
        dump.extend_from_slice(body);
    }
    Ok(Response::new(200, PLAIN, dump))
}
