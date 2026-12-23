//! Pages made from templates, and files served as they are.

use crate::app::App;
use crate::clock::{http_date, parse_http_date};
use crate::hash::adler32;
use crate::json::{self, Json};
use crate::request::Request;
use crate::response::{HttpError, INTERNAL, Reply, Response, error_page};
use crate::templates::{Context, Template};
use crate::text::{float_repr, partition, quote, trim_blanks};
use std::fs;
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

const NOT_FOUND: HttpError = HttpError(404);

pub struct Pages {
    landing: Template,
    documentation: Template,
    form: Template,
    book: Template,
    demo: Template,
    slides: Template,
    has_tracking: bool,
}

impl Pages {
    pub fn load(folder: &Path, has_tracking: bool) -> io::Result<Pages> {
        Ok(Pages {
            landing: Template::load(folder, "index.html")?,
            documentation: Template::load(folder, "flasgger/index.html")?,
            form: Template::load(folder, "forms-post.html")?,
            book: Template::load(folder, "moby.html")?,
            demo: Template::load(folder, "UTF-8-demo.txt")?,
            slides: Template::load(folder, "sample.xml")?,
            has_tracking,
        })
    }

    fn render(&self, template: &Template) -> Response {
        let flags: &[&str] = if self.has_tracking { &["tracking_enabled"] } else { &[] };
        let values = [("title", "httpbin.org"), ("specs[0]['url']", "/spec.json")];
        Response::html(&template.render(&Context { values: &values, flags }))
    }

    pub fn landing(&self) -> Response {
        self.render(&self.landing)
    }

    pub fn form(&self) -> Response {
        self.render(&self.form)
    }

    pub fn book(&self) -> Response {
        self.render(&self.book)
    }

    pub fn demo(&self) -> Response {
        self.render(&self.demo)
    }

    pub fn slides(&self) -> Response {
        self.render(&self.slides).with_header("Content-Type", "application/xml")
    }

    /// The documentation, or with `?json=1` what its page is made from.
    pub fn documentation(&self, request: &Request) -> Reply {
        if request.args()?.get("json").map_or(true, |value| value.is_empty()) {
            return Ok(self.render(&self.documentation));
        }
        let spec = json::object(vec![
            ("url", json::text("/spec.json")),
            ("title", json::text("API Spec 1")),
            ("name", Json::Null),
            ("version", json::text("0.0.1")),
            ("endpoint", json::text("spec")),
        ]);
        Ok(Response::json(&json::object(vec![
            ("specs", Json::List(vec![spec])),
            ("urls", Json::List(Vec::new())),
            ("title", json::text("httpbin.org")),
        ])))
    }
}

/// flasgger's page for the end of an OAuth flow.
pub fn oauth_redirect() -> Response {
    Response::html(include_str!("oauth2-redirect.html").trim_end_matches('\n'))
}

/// A picture, read anew for each request as the original does.
pub fn image(app: &App, name: &str, content_type: &str) -> Reply {
    let content = fs::read(app.folder.join("templates/images").join(name)).map_err(|_| INTERNAL)?;
    Ok(Response::new(200, content_type, content))
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map_or("", |(_, extension)| extension) {
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "ico" => "image/vnd.microsoft.icon",
        _ => "application/octet-stream",
    }
}

/// The path without `.` and `..`, or `None` if it leads out of the folder.
fn safe_path(name: &str) -> Option<String> {
    if name.starts_with('/') || name.contains('\0') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Flask's `send_from_directory`, with its answers to conditional and range requests.
pub fn static_file(request: &Request, folder: &Path, name: &str) -> Reply {
    let path = folder.join(safe_path(name).ok_or(NOT_FOUND)?);
    let metadata = fs::metadata(&path).map_err(|_| NOT_FOUND)?;
    if !metadata.is_file() {
        return Err(NOT_FOUND);
    }
    let content = fs::read(&path).map_err(|_| INTERNAL)?;
    let modified = metadata.modified().map_err(|_| INTERNAL)?;
    let modified = modified.duration_since(UNIX_EPOCH).map_or(0.0, |time| time.as_secs_f64());
    let shown_path = path.to_string_lossy().to_string();
    let file_name = shown_path.rsplit('/').next().unwrap_or("");
    let size = content.len();
    let etag =
        format!("{}-{}-{}", float_repr(modified), size, adler32(shown_path.as_bytes()));

    let is_token = file_name.bytes().all(crate::forms::is_token_char);
    let shown_name = if is_token { file_name.to_string() } else { quote(file_name.as_bytes(), "") };
    let mut response = Response::new(200, content_type(file_name), content);
    response.headers.0.insert(
        0,
        ("Content-Disposition".to_string(), format!("inline; filename={}", shown_name)),
    );
    response.headers.set("Last-Modified", &http_date(modified as u64));
    response.headers.set("Cache-Control", "no-cache");
    response.headers.set("ETag", &format!("\"{}\"", etag));
    if request.method != "GET" && request.method != "HEAD" {
        return Ok(response);
    }

    // It says so even if this request doesn't ask for a range.
    response.headers.set("Accept-Ranges", "bytes");
    let modified = modified as u64;
    let has_same_file =
        request.header("If-Range").is_none() || is_unmodified(request, &etag, modified, true);
    if let (Some(range), true) = (request.header("Range"), has_same_file && size > 0) {
        let Some((start, end)) = parse_range(range, size) else {
            let mut page = error_page(HttpError(416), None);
            page.headers.0.insert(1, ("Content-Range".to_string(), format!("bytes */{}", size)));
            return Ok(page);
        };
        let part = response.full_body()[start..end].to_vec();
        response.set_body(part);
        response.headers.set("Content-Range", &format!("bytes {}-{}/{}", start, end - 1, size));
        return Ok(response.with_code(206));
    }
    if !is_unmodified(request, &etag, modified, false) {
        return Ok(response);
    }
    let has_wanted = !EntityTags::parse(request.header("If-Match")).is_empty();
    Ok(response.with_code(if has_wanted { 412 } else { 304 }))
}

/// The entity tags of a header, or its star for any of them.
#[derive(Default)]
struct EntityTags<'a> {
    is_star: bool,
    strong: Vec<&'a str>,
    weak: Vec<&'a str>,
}

impl<'a> EntityTags<'a> {
    /// Werkzeug's `parse_etags`, which skips what isn't well formed.
    fn parse(header: Option<&'a str>) -> EntityTags<'a> {
        let mut tags = EntityTags::default();
        let mut rest = header.unwrap_or("");
        if rest == "*" {
            tags.is_star = true;
            return tags;
        }
        while !rest.is_empty() {
            match parse_tag(rest) {
                Some((tag, is_weak, after)) => {
                    if is_weak {
                        tags.weak.push(tag);
                    } else {
                        tags.strong.push(tag);
                    }
                    rest = after;
                }
                None => rest = partition(rest, ',').2,
            }
        }
        tags
    }

    fn is_empty(&self) -> bool {
        !self.is_star && self.strong.is_empty() && self.weak.is_empty()
    }
}

/// The first tag, whether it is weak, and what follows its comma.
fn parse_tag(text: &str) -> Option<(&str, bool, &str)> {
    let text = trim_blanks(text);
    let bare = text.strip_prefix("W/").or(text.strip_prefix("w/"));
    let start = bare.unwrap_or(text);
    let (tag, after) = match start.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => {
            let end = start.find(|c: char| "\" \t,".contains(c)).unwrap_or(start.len());
            start.split_at(end)
        }
    };
    if tag.is_empty() && !start.starts_with('"') {
        return None;
    }
    let after = trim_blanks(after);
    let after = if after.is_empty() { after } else { after.strip_prefix(',')? };
    Some((tag, bare.is_some(), after))
}

/// Werkzeug's `is_resource_modified`, the other way round. The last of the headers that apply decides,
/// and `If-Match` asks for the opposite: there a match means that the file is sent.
fn is_unmodified(request: &Request, etag: &str, modified: u64, uses_if_range: bool) -> bool {
    let if_range = request.header("If-Range").filter(|header| uses_if_range && !header.is_empty());
    let range_date = if_range.and_then(parse_http_date);
    if let (Some(header), None) = (if_range, range_date) {
        let tag = header.strip_prefix("W/").or(header.strip_prefix("w/")).unwrap_or(header);
        let quoted = tag.strip_prefix('"').and_then(|inner| inner.strip_suffix('"'));
        return quoted.unwrap_or(tag) == etag;
    }
    let since = range_date.or(request.header("If-Modified-Since").and_then(parse_http_date));
    let mut is_unmodified = since.map_or(false, |date| modified <= date);
    let known = EntityTags::parse(request.header("If-None-Match"));
    if !known.is_empty() {
        is_unmodified = known.is_star || known.strong.contains(&etag) || known.weak.contains(&etag);
    }
    let wanted = EntityTags::parse(request.header("If-Match"));
    if !wanted.is_empty() {
        // A star isn't a strong tag for Werkzeug, so it never matches.
        is_unmodified = !wanted.strong.contains(&etag);
    }
    is_unmodified
}

/// The start and end of a single range. `None` is one that can't be served.
fn parse_range(header: &str, size: usize) -> Option<(usize, usize)> {
    let (unit, _, range) = partition(header, '=');
    if trim_blanks(unit).to_ascii_lowercase() != "bytes" {
        return None;
    }
    let (first, has_dash, last) = partition(trim_blanks(range), '-');
    let (first, last) = (trim_blanks(first), trim_blanks(last));
    if !has_dash {
        return None;
    }
    let number = |text: &str| -> Option<usize> {
        if text.bytes().all(|byte| byte.is_ascii_digit()) { text.parse().ok() } else { None }
    };
    let (start, end) = match (first, last) {
        ("", last) => (size.checked_sub(number(last)?)?, size),
        (first, "") => (number(first)?, size),
        (first, last) => (number(first)?, number(last)?.checked_add(1)?),
    };
    if start < end && start < size { Some((start, end.min(size))) } else { None }
}
