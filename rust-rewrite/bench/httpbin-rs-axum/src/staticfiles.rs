//! /static and /flasgger_static as Flask serves them: `send_from_directory`
//! with Werkzeug's `send_file` headers and `make_conditional`.

use std::path::{Component, Path as FsPath, PathBuf};
use std::time::UNIX_EPOCH;

use axum::extract::{Path, State};
use axum::response::Response;

use crate::http::{check_methods, error_page, response, set_header, Req, GET};
use crate::AppState;

/// `os.path.abspath`: absolute and normalised without resolving links.
pub fn abspath(path: &FsPath) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// `posixpath.normpath`.
fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            p => parts.push(p),
        }
    }
    let joined = parts.join("/");
    match (absolute, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".into(),
        (false, false) => joined,
    }
}

/// Werkzeug's `safe_join`, or None for a path that leaves the directory.
fn safe_join(directory: &FsPath, filename: &str) -> Option<PathBuf> {
    let filename = normpath(filename);
    if filename.starts_with('/') || filename == ".." || filename.starts_with("../") {
        return None;
    }
    Some(directory.join(filename))
}

/// `mimetypes.guess_type` for the types the static folders hold.
fn guess_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "css" => "text/css",
        "js" => "text/javascript",
        "ico" => "image/x-icon",
        "txt" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "xml" => "application/xml",
        "md" => "text/markdown",
        _ => "application/octet-stream",
    }
}

/// Werkzeug's `get_content_type`.
fn content_type(mimetype: &str) -> String {
    const CHARSET_TYPES: &[&str] = &[
        "application/ecmascript", "application/javascript", "application/sql",
        "application/xml", "application/xml-dtd", "application/xml-external-parsed-entity",
    ];
    if mimetype.starts_with("text/") || CHARSET_TYPES.contains(&mimetype) || mimetype.ends_with("+xml") {
        format!("{mimetype}; charset=utf-8")
    } else {
        mimetype.to_string()
    }
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// A float as Python's `repr` writes it.
fn py_float_repr(value: f64) -> String {
    let text = format!("{value}");
    if text.contains('.') || text.contains('e') { text } else { format!("{text}.0") }
}

/// The entity tags of an If-None-Match or If-Match header, unquoted.
fn parse_etags(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .map(|t| t.strip_prefix("W/").unwrap_or(t).trim_matches('"').to_string())
        .collect()
}

/// A single `bytes=` range resolved against the length, or Err for a 416.
fn byte_range(value: &str, length: u64) -> Result<(u64, u64), ()> {
    let (units, ranges) = value.split_once('=').ok_or(())?;
    if units.trim_matches([' ', '\t']).to_lowercase() != "bytes" || ranges.contains(',') {
        return Err(());
    }
    let item = ranges.trim_matches([' ', '\t']);
    let plain = |s: &str| -> Result<u64, ()> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(());
        }
        s.parse().map_err(|_| ())
    };
    let (start, end) = if let Some(suffix) = item.strip_prefix('-') {
        let n = plain(suffix)?;
        if n == 0 {
            return Err(());
        }
        (length.saturating_sub(n), length)
    } else {
        let (begin, end) = item.split_once('-').ok_or(())?;
        let begin = plain(begin.trim_matches([' ', '\t']))?;
        let end = end.trim_matches([' ', '\t']);
        let end = if end.is_empty() { length } else { (plain(end)? + 1).min(length) };
        if begin >= end {
            return Err(());
        }
        (begin, end)
    };
    if start >= length {
        return Err(());
    }
    Ok((start, end))
}

async fn send_from_directory(directory: &FsPath, filename: &str, req: &Req) -> Response {
    if let Some(res) = check_methods(req, GET) {
        return res;
    }
    let Some(path) = safe_join(directory, filename) else { return error_page(404) };
    let Ok(meta) = tokio::fs::metadata(&path).await else { return error_page(404) };
    if !meta.is_file() {
        return error_page(404);
    }
    let Ok(data) = tokio::fs::read(&path).await else { return error_page(404) };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let modified = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    let mtime = modified.as_secs() as f64 + modified.subsec_nanos() as f64 * 1e-9;
    let size = data.len() as u64;
    let path_text = path.to_string_lossy();
    let etag = format!("{}-{}-{}", py_float_repr(mtime), size, adler32(path_text.as_bytes()));
    let last_modified = httpdate::fmt_http_date(UNIX_EPOCH + std::time::Duration::from_secs(modified.as_secs()));

    let mut status = 200;
    let mut body = data;
    let mut content_range = None;
    if let Some(range) = req.header("range") {
        match byte_range(&range, size) {
            Ok((start, end)) => {
                body = body[start as usize..end as usize].to_vec();
                content_range = Some(format!("bytes {}-{}/{}", start, end - 1, size));
                status = 206;
            }
            Err(()) => {
                let mut res = error_page(416);
                set_header(&mut res, "content-range", &format!("bytes */{size}"));
                return res;
            }
        }
    }
    if status != 206 {
        let modified_since = req
            .header("if-modified-since")
            .and_then(|d| httpdate::parse_http_date(&d).ok())
            .and_then(|d| d.duration_since(UNIX_EPOCH).ok())
            .is_some_and(|since| modified.as_secs() <= since.as_secs());
        let none_match = req
            .header("if-none-match")
            .map(|v| parse_etags(&v))
            .is_some_and(|tags| tags.iter().any(|t| t == "*" || *t == etag));
        let unmodified = if req.header("if-none-match").is_some() { none_match } else { modified_since };
        if unmodified {
            status = if req.header("if-match").is_some_and(|v| !parse_etags(&v).is_empty()) { 412 } else { 304 };
        }
    }

    let mut res = response(status, &content_type(guess_type(&name)), body);
    set_header(&mut res, "content-disposition", &format!("inline; filename={}", quote_filename(&name)));
    set_header(&mut res, "last-modified", &last_modified);
    set_header(&mut res, "cache-control", "no-cache");
    set_header(&mut res, "etag", &format!("\"{etag}\""));
    set_header(&mut res, "accept-ranges", "bytes");
    if let Some(range) = content_range {
        set_header(&mut res, "content-range", &range);
    }
    res
}

/// `quote_header_value` for the filename parameter.
fn quote_filename(name: &str) -> String {
    if !name.is_empty() && name.chars().all(crate::status::is_token_char) {
        name.to_string()
    } else {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

pub async fn app_static(State(app): State<AppState>, Path(filename): Path<String>, req: Req) -> Response {
    send_from_directory(&abspath(&app.resources.join("static")), &filename, &req).await
}

pub async fn flasgger_static(State(app): State<AppState>, Path(filename): Path<String>, req: Req) -> Response {
    send_from_directory(&abspath(&app.resources.join("static/swagger-ui")), &filename, &req).await
}
