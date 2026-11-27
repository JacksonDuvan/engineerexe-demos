//! Embedded templates and images, the pages captured from the original
//! (Jinja-rendered templates and flasgger's spec), and Flask's static file
//! serving (`send_from_directory` with conditional and range requests).

use crate::pyfmt::{float_repr, py_int};
use crate::request::{AppError, AppResult, Request};
use crate::response::{get_content_type, Response};
use crate::werkzeug::{http_date, quote_header_value};

macro_rules! tmpl {
    ($p:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../httpbin-py/httpbin/templates/", $p))
    };
}
macro_rules! tmpl_bytes {
    ($p:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../httpbin-py/httpbin/templates/", $p))
    };
}
macro_rules! captured {
    ($p:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/captured/", $p))
    };
}

pub const PIG_PNG: &[u8] = tmpl_bytes!("images/pig_icon.png");
pub const JACKAL_JPG: &[u8] = tmpl_bytes!("images/jackal.jpg");
pub const WOLF_WEBP: &[u8] = tmpl_bytes!("images/wolf_1.webp");
pub const SVG_LOGO: &[u8] = tmpl_bytes!("images/svg_logo.svg");

const MOBY_TEMPLATE: &str = tmpl!("moby.html");
const SAMPLE_XML_TEMPLATE: &str = tmpl!("sample.xml");
const UTF8_TEMPLATE: &str = tmpl!("UTF-8-demo.txt");

/// Jinja drops one trailing newline of a template (keep_trailing_newline
/// is off); these templates have no Jinja syntax.
const fn strip_one_newline(s: &str) -> &str {
    let b = s.as_bytes();
    if !b.is_empty() && b[b.len() - 1] == b'\n' {
        // SAFETY-free: slicing at a char boundary (a newline is one byte)
        match std::str::from_utf8(b.split_at(b.len() - 1).0) {
            Ok(v) => v,
            Err(_) => s,
        }
    } else {
        s
    }
}

pub fn moby_html() -> &'static str {
    strip_one_newline(MOBY_TEMPLATE)
}
pub const SAMPLE_XML: &str = strip_one_newline(SAMPLE_XML_TEMPLATE);
pub const UTF8_HTML: &str = strip_one_newline(UTF8_TEMPLATE);

// Rendered once from the original (templates with url_for / includes, and
// flasgger output).
pub const INDEX_HTML: &str = captured!("index.html");
pub const LEGACY_HTML: &str = captured!("legacy.html");
pub const FORMS_POST_HTML: &str = captured!("forms-post.html");
pub const OAUTH2_REDIRECT_HTML: &str = captured!("oauth2-redirect.html");
pub const SPEC_JSON: &str = captured!("spec.json");
pub const APIDOCS_JSON: &str = captured!("apidocs.json");

/// The httpbin package directory, as Python's os.path.abspath gives it.
fn package_dir() -> String {
    if let Ok(d) = std::env::var("HTTPBIN_PY_PACKAGE_DIR") {
        return d;
    }
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../httpbin-py/httpbin");
    match std::fs::canonicalize(&p) {
        Ok(c) => c.to_string_lossy().into_owned(),
        Err(_) => p.to_string_lossy().into_owned(),
    }
}

pub fn app_static_dir() -> String {
    format!("{}/static", package_dir())
}

pub fn flasgger_static_dir() -> String {
    format!("{}/static/swagger-ui", package_dir())
}

/// posixpath.normpath
fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let initial = if path.starts_with('/') {
        if path.starts_with("//") && !path.starts_with("///") { 2 } else { 1 }
    } else {
        0
    };
    let mut comps: Vec<&str> = Vec::new();
    for c in path.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c != ".." || (initial == 0 && comps.is_empty()) || comps.last() == Some(&"..") {
            comps.push(c);
        } else if !comps.is_empty() {
            comps.pop();
        }
    }
    let mut s = "/".repeat(initial);
    s.push_str(&comps.join("/"));
    if s.is_empty() {
        ".".into()
    } else {
        s
    }
}

fn guess_type(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase())?;
    Some(match ext.as_str() {
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "txt" => "text/plain",
        "ico" => "image/x-icon",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "xml" => "application/xml",
        "md" => "text/markdown",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => return None,
    })
}

/// werkzeug.http.parse_etags -> (strong, weak, star)
fn parse_etags(value: Option<&str>) -> (Vec<String>, Vec<String>, bool) {
    let mut strong = Vec::new();
    let mut weak = Vec::new();
    let v = match value {
        Some(v) if !v.is_empty() => v,
        _ => return (strong, weak, false),
    };
    let re = regex::Regex::new(r#"^([Ww]/)?(?:"(.*?)"|(.*?))(?:\s*,\s*|$)"#).unwrap();
    let mut pos = 0;
    while pos < v.len() {
        let caps = match re.captures(&v[pos..]) {
            Some(c) => c,
            None => break,
        };
        let is_weak = caps.get(1).is_some();
        let raw = match caps.get(2) {
            Some(q) => q.as_str().to_string(),
            None => caps.get(3).map(|m| m.as_str().to_string()).unwrap_or_default(),
        };
        if caps.get(2).is_none() && raw == "*" {
            return (Vec::new(), Vec::new(), true);
        }
        if is_weak {
            weak.push(raw);
        } else {
            strong.push(raw);
        }
        let end = caps.get(0).unwrap().end();
        if end == 0 {
            break;
        }
        pos += end;
    }
    (strong, weak, false)
}

/// email.utils.parsedate_tz for the IMF-fixdate form only (see PORT_NOTES).
fn parse_http_date(v: &str) -> Option<i64> {
    let re = regex::Regex::new(r"^\s*(?:[A-Za-z]{3},\s*)?(\d{1,2})\s+([A-Za-z]{3})\s+(\d{4})\s+(\d{2}):(\d{2}):(\d{2})\s*(?:GMT|UTC|\+0000)?\s*$").unwrap();
    let c = re.captures(v)?;
    let day: i64 = c[1].parse().ok()?;
    let months = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let mon = months.iter().position(|m| *m == c[2].to_lowercase())? as i64 + 1;
    let year: i64 = c[3].parse().ok()?;
    let (h, mi, s): (i64, i64, i64) = (c[4].parse().ok()?, c[5].parse().ok()?, c[6].parse().ok()?);
    let y = if mon <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mon + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + s)
}

fn plain_int(s: &str) -> Option<i128> {
    let t = s.trim();
    let re = regex::Regex::new(r"^-?[0-9]+$").unwrap();
    if !re.is_match(t) {
        return None;
    }
    py_int(t).map(|v| v.value)
}

/// parse_range_header -> (units, ranges)
fn parse_range_header(value: Option<&str>) -> Option<(String, Vec<(i128, Option<i128>)>)> {
    let value = value?;
    if value.is_empty() || !value.contains('=') {
        return None;
    }
    let (units, rng) = value.split_once('=').unwrap();
    let units = units.trim().to_lowercase();
    let mut ranges = Vec::new();
    let mut last_end: i128 = 0;
    for item in rng.split(',') {
        let item = item.trim();
        if !item.contains('-') {
            return None;
        }
        if item.starts_with('-') {
            if last_end < 0 {
                return None;
            }
            let begin = plain_int(item)?;
            ranges.push((begin, None));
            last_end = -1;
        } else {
            let (b, e) = item.split_once('-').unwrap();
            let begin = plain_int(b.trim())?;
            if begin < last_end || last_end < 0 {
                return None;
            }
            let end = if !e.trim().is_empty() {
                let end = plain_int(e.trim())? + 1;
                if begin >= end {
                    return None;
                }
                Some(end)
            } else {
                None
            };
            last_end = end.unwrap_or(-1);
            ranges.push((begin, end));
        }
    }
    Some((units, ranges))
}

fn range_for_length(units: &str, ranges: &[(i128, Option<i128>)], length: i128) -> Option<(i128, i128)> {
    if units != "bytes" || ranges.len() != 1 {
        return None;
    }
    let (mut start, end) = ranges[0];
    let end = end.unwrap_or(length);
    if start < 0 {
        start += length;
    }
    if start >= end || !(0 <= start && start < length) {
        return None;
    }
    Some((start, end.min(length)))
}

/// Flask's static view: send_from_directory(directory, filename).
pub fn send_static(req: &Request, directory: &str, filename: &str) -> AppResult<Response> {
    let part = normpath(filename);
    if part.starts_with('/') || part == ".." || part.starts_with("../") {
        return Err(AppError::Http(404));
    }
    let path = if part == "." { directory.to_string() } else { format!("{}/{}", directory, part) };
    let meta = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => m,
        _ => return Err(AppError::Http(404)),
    };
    let data = std::fs::read(&path).map_err(|_| AppError::Http(404))?;
    let size = meta.len() as i128;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as f64 + d.subsec_nanos() as f64 * 1e-9)
        .unwrap_or(0.0);
    let download_name = path.rsplit('/').next().unwrap_or("").to_string();
    let mimetype = guess_type(&download_name).unwrap_or("application/octet-stream");
    let cd = format!("inline; filename={}", quote_header_value(&download_name, true));
    let mut r = Response::new(None, 200, vec![("Content-Disposition", cd.as_str())], Some(mimetype), None);
    let _ = get_content_type;
    r.body = crate::response::Body::Seq(data.clone());
    r.headers.set("Content-Length", &size.to_string());
    let last_modified = http_date(mtime as i64);
    r.headers.set("Last-Modified", &last_modified);
    r.headers.set("Cache-Control", "no-cache");
    let check = adler2::adler32_slice(path.as_bytes());
    let etag = format!("{}-{}-{}", float_repr(mtime), size, check);
    r.headers.set("ETag", &format!("\"{}\"", etag));
    // make_conditional
    if req.method == "GET" || req.method == "HEAD" {
        r.headers.set("Accept-Ranges", "bytes");
        let mut is206 = false;
        let range = req.header("Range");
        let if_range_ok = req.header("If-Range").is_none();
        if size > 0 && if_range_ok && range.is_some() {
            match parse_range_header(range.as_deref()) {
                None => return Ok(range_not_satisfiable(size)),
                Some((units, ranges)) => match range_for_length(&units, &ranges, size) {
                    None => return Ok(range_not_satisfiable(size)),
                    Some((start, end)) => {
                        r.headers.set("Content-Length", &(end - start).to_string());
                        r.headers.set("Content-Range", &format!("{} {}-{}/{}", units, start, end - 1, size));
                        r.set_status(206);
                        r.body = crate::response::Body::Seq(data[start as usize..end as usize].to_vec());
                        is206 = true;
                    }
                },
            }
        }
        if !is206 {
            // is_resource_modified
            let mut unmodified = false;
            if let Some(ims) = req.header("If-Modified-Since").and_then(|v| parse_http_date(&v)) {
                if (mtime as i64) <= ims {
                    unmodified = true;
                }
            }
            let (strong, weak, star) = parse_etags(req.header("If-None-Match").as_deref());
            if star || !strong.is_empty() || !weak.is_empty() {
                unmodified = star || strong.contains(&etag) || weak.contains(&etag);
            }
            let (m_strong, m_weak, m_star) = parse_etags(req.header("If-Match").as_deref());
            if m_star || !m_strong.is_empty() || !m_weak.is_empty() {
                unmodified = !(m_star || m_strong.contains(&etag));
            }
            if unmodified {
                if m_star || !m_strong.is_empty() || !m_weak.is_empty() {
                    r.set_status(412);
                } else {
                    r.set_status(304);
                }
            }
        }
    }
    Ok(r)
}

fn range_not_satisfiable(size: i128) -> Response {
    let mut r = Response::exception(416);
    r.headers.0.insert(1, ("Content-Range".into(), format!("bytes */{}", size)));
    r
}
