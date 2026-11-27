//! The request as httpbin's handlers see it (Werkzeug's view of a WSGI
//! request) and response builders that match Flask's defaults.

use std::net::SocketAddr;

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, FromRequest, Request};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, Version};
use axum::response::Response;
use base64::Engine;
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value};

use crate::conn::RawTarget;
use crate::util::{latin1, py_json, quote, title, unquote_iri};

pub const HTML_UTF8: &str = "text/html; charset=utf-8";
pub const TEXT_UTF8: &str = "text/plain; charset=utf-8";

/// Proxy headers hidden from echoes unless `show_env` is in the query.
const ENV_HEADERS: &[&str] = &[
    "X-Varnish", "X-Request-Start", "X-Heroku-Queue-Depth", "X-Real-Ip",
    "X-Forwarded-Proto", "X-Forwarded-Protocol", "X-Forwarded-Ssl",
    "X-Heroku-Queue-Wait-Time", "X-Forwarded-For", "X-Heroku-Dynos-In-Use",
    "X-Forwarded-Port", "X-Request-Id", "Via", "Total-Route-Time", "Connect-Time",
];

pub struct Req {
    pub method: Method,
    pub uri: Uri,
    pub version: Version,
    pub headers: HeaderMap,
    pub body: Bytes,
    pub peer: Option<SocketAddr>,
    /// The request target as sent, before hyper-compatible encoding.
    pub raw_target: Option<String>,
}

impl<S: Send + Sync> FromRequest<S> for Req {
    type Rejection = Response;

    async fn from_request(req: Request, _state: &S) -> Result<Self, Self::Rejection> {
        Req::read(req).await
    }
}

pub struct UploadedFile {
    pub content_type: Option<String>,
    pub data: Vec<u8>,
}

#[derive(Default)]
pub struct Form {
    pub fields: Vec<(String, String)>,
    pub files: Vec<(String, UploadedFile)>,
}

impl Req {
    pub async fn read(req: Request) -> Result<Self, Response> {
        let (parts, body) = req.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX)
            .await
            .map_err(|_| error_page(400))?;
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| *addr);
        let raw_target = parts.extensions.get::<RawTarget>().map(|t| t.0.clone());
        Ok(Req {
            method: parts.method,
            uri: parts.uri,
            version: parts.version,
            headers: parts.headers,
            body,
            peer,
            raw_target,
        })
    }

    /// A header's value, repeated fields joined with "," as gunicorn does.
    pub fn header(&self, name: &str) -> Option<String> {
        let values: Vec<String> = self
            .headers
            .get_all(name)
            .iter()
            .map(|v| latin1(v.as_bytes()))
            .collect();
        if values.is_empty() {
            None
        } else {
            Some(values.join(","))
        }
    }

    /// Every header as Werkzeug lists them: title-cased names, repeated
    /// fields merged, in the order they arrived.
    pub fn headers_list(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for name in self.headers.keys() {
            if let Some(value) = self.header(name.as_str()) {
                out.push((title(name.as_str()), value));
            }
        }
        out
    }

    /// The query string as sent (gunicorn's QUERY_STRING).
    pub fn query(&self) -> &str {
        match &self.raw_target {
            Some(target) => {
                let before_fragment = target.split('#').next().unwrap_or("");
                before_fragment.split_once('?').map_or("", |(_, q)| q)
            }
            None => self.uri.query().unwrap_or(""),
        }
    }

    /// The request target as sent (gunicorn's RAW_URI).
    pub fn target(&self) -> String {
        match &self.raw_target {
            Some(target) => target.clone(),
            None => self.uri.path_and_query().map_or("/".into(), |pq| pq.as_str().to_string()),
        }
    }

    /// The decoded path, as `request.path`.
    pub fn path(&self) -> String {
        percent_decode_str(self.uri.path()).decode_utf8_lossy().into_owned()
    }

    /// The query string as a multi-dict, in order.
    pub fn args(&self) -> Vec<(String, String)> {
        let bytes: Vec<u8> = self.query().chars().map(|c| c as u32 as u8).collect();
        parse_qs(&bytes)
    }

    pub fn has_arg(&self, name: &str) -> bool {
        self.args().iter().any(|(k, _)| k == name)
    }

    /// The first value of a query parameter, as `request.args.get`.
    pub fn arg(&self, name: &str) -> Option<String> {
        self.args().into_iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }

    /// `request.host`: the Host header.
    pub fn host(&self) -> String {
        self.header("host").unwrap_or_default()
    }

    /// The Content-Type without parameters, lower-cased.
    pub fn mimetype(&self) -> String {
        self.header("content-type")
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
    }

    fn is_form_body(&self) -> bool {
        matches!(
            self.mimetype().as_str(),
            "application/x-www-form-urlencoded" | "multipart/form-data"
        )
    }

    /// `request.form` and `request.files`.
    pub fn form(&self) -> Form {
        match self.mimetype().as_str() {
            "application/x-www-form-urlencoded" => Form {
                fields: parse_qs(&self.body),
                files: Vec::new(),
            },
            "multipart/form-data" => {
                let content_type = self.header("content-type").unwrap_or_default();
                match header_param(&content_type, "boundary") {
                    Some(boundary) => parse_multipart(&self.body, &boundary),
                    None => Form::default(),
                }
            }
            _ => Form::default(),
        }
    }

    /// `request.data`: empty when the body was parsed as a form.
    pub fn data(&self) -> Bytes {
        if self.is_form_body() {
            Bytes::new()
        } else {
            self.body.clone()
        }
    }

    pub fn cookies(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for header in self.headers.get_all("cookie") {
            for part in latin1(header.as_bytes()).split(';') {
                let (key, value) = match part.split_once('=') {
                    Some((k, v)) => (k.trim(), v.trim()),
                    None => continue,
                };
                if key.is_empty() {
                    continue;
                }
                out.push((key.to_string(), unquote_cookie(value)));
            }
        }
        out
    }

    pub fn cookie(&self, name: &str) -> Option<String> {
        self.cookies().into_iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }

    pub fn remote_addr(&self) -> String {
        self.peer.map(|p| p.ip().to_string()).unwrap_or_default()
    }

    /// `X-Forwarded-For`, or the peer address.
    pub fn origin(&self) -> String {
        self.header("x-forwarded-for").unwrap_or_else(|| self.remote_addr())
    }

    /// The protocol the client used, trusting the usual proxy headers.
    fn forwarded_protocol(&self) -> Option<String> {
        let protocol = self
            .header("x-forwarded-proto")
            .filter(|p| !p.is_empty())
            .or_else(|| self.header("x-forwarded-protocol").filter(|p| !p.is_empty()));
        if protocol.is_none() && self.header("x-forwarded-ssl").as_deref() == Some("on") {
            return Some("https".into());
        }
        protocol
    }

    /// Whether cookies get the Secure attribute.
    pub fn secure_cookie(&self) -> bool {
        self.forwarded_protocol().as_deref().unwrap_or("http") == "https"
    }

    /// `request.url`, with the scheme from proxy headers (get_url).
    pub fn url(&self) -> String {
        let scheme = self.forwarded_protocol().unwrap_or_else(|| "http".into());
        let host = self.host();
        let (name, port) = split_host_port(&host);
        let mut url = format!("{}://{}", scheme, name.to_lowercase());
        if let Some(port) = port {
            url.push(':');
            url.push_str(port);
        }
        let path = quote(&self.path(), "!$&'()*+,/:;=@%");
        url.push_str(&unquote_iri(&path, "/?#"));
        let query = self.query();
        if !query.is_empty() {
            url.push('?');
            let quoted = quote(query, "!$&'()*+,/:;=?@%");
            url.push_str(&unquote_iri(&quoted, "&=+#"));
        }
        url
    }

    /// The `get_headers()` dict: proxy headers hidden without show_env.
    pub fn headers_dict(&self) -> Map<String, Value> {
        let show_env = self.has_arg("show_env");
        let mut map = Map::new();
        for (name, value) in self.headers_list() {
            if !show_env && ENV_HEADERS.contains(&name.as_str()) {
                continue;
            }
            map.insert(name, Value::String(value));
        }
        map
    }

    /// A request header from `get_headers()`, case-insensitively.
    pub fn env_header(&self, name: &str) -> Option<String> {
        self.headers_dict()
            .into_iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .and_then(|(_, v)| v.as_str().map(str::to_string))
    }

    /// `get_dict(*keys)`: the parts of the request httpbin echoes.
    pub fn get_dict(&self, keys: &[&str]) -> Map<String, Value> {
        let mut out = Map::new();
        for key in keys {
            let value = match *key {
                "url" => Value::String(self.url()),
                "args" => semiflatten(&self.args()),
                "form" => semiflatten(&self.form().fields),
                "data" => Value::String(json_safe(&self.data(), "application/octet-stream")),
                "origin" => Value::String(self.origin()),
                "headers" => Value::Object(self.headers_dict()),
                "files" => self.files_value(),
                "json" => std::str::from_utf8(&self.data())
                    .ok()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or(Value::Null),
                "method" => Value::String(self.method.to_string()),
                _ => Value::Null,
            };
            out.insert(key.to_string(), value);
        }
        out
    }

    fn files_value(&self) -> Value {
        let mut files = Map::new();
        for (name, file) in self.form().files {
            let content_type = file.content_type.as_deref().unwrap_or("application/octet-stream");
            let value = Value::String(json_safe(&file.data, content_type));
            let existing_is_truthy = files.get(&name).is_some_and(|v| match v {
                Value::String(s) => !s.is_empty(),
                _ => true,
            });
            if existing_is_truthy {
                let entry = files.get_mut(&name).unwrap();
                if !entry.is_array() {
                    *entry = Value::Array(vec![entry.take()]);
                }
                entry.as_array_mut().unwrap().push(value);
            } else {
                files.insert(name, value);
            }
        }
        Value::Object(files)
    }
}

fn split_host_port(host: &str) -> (&str, Option<&str>) {
    if let Some(rest) = host.strip_prefix('[') {
        if let Some((addr, after)) = rest.split_once(']') {
            let port = after.strip_prefix(':').filter(|p| !p.is_empty());
            return (&host[..addr.len() + 2], port);
        }
    }
    match host.rsplit_once(':') {
        Some((name, port)) if !name.contains(':') => (name, Some(port).filter(|p| !p.is_empty())),
        _ => (host, None),
    }
}

/// A urlencoded string as a multi-dict: "+" is a space, invalid UTF-8 is
/// replaced and blank values are kept.
pub fn parse_qs(input: &[u8]) -> Vec<(String, String)> {
    form_urlencoded::parse(input)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

/// A multi-dict as a JSON object: one value as a string, more as a list.
pub fn semiflatten(pairs: &[(String, String)]) -> Value {
    let mut map: Map<String, Value> = Map::new();
    for (k, v) in pairs {
        match map.get_mut(k) {
            None => {
                map.insert(k.clone(), Value::String(v.clone()));
            }
            Some(existing) => {
                if !existing.is_array() {
                    *existing = Value::Array(vec![existing.take()]);
                }
                existing.as_array_mut().unwrap().push(Value::String(v.clone()));
            }
        }
    }
    Value::Object(map)
}

/// UTF-8 text as is, anything else as a base64 data URL.
pub fn json_safe(data: &[u8], content_type: &str) -> String {
    match std::str::from_utf8(data) {
        Ok(s) => s.to_string(),
        Err(_) => format!(
            "data:{};base64,{}",
            content_type,
            base64::engine::general_purpose::STANDARD.encode(data)
        ),
    }
}

/// One parameter of a header such as `multipart/form-data; boundary=x`.
pub fn header_param(value: &str, name: &str) -> Option<String> {
    value.split(';').skip(1).find_map(|part| {
        let (k, v) = part.split_once('=')?;
        if k.trim().eq_ignore_ascii_case(name) {
            let v = v.trim();
            Some(v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v).to_string())
        } else {
            None
        }
    })
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// A multipart/form-data body. A part with a filename is a file; a
/// delimiter may follow CRLF, LF or CR, as Werkzeug's parser allows.
fn parse_multipart(body: &[u8], boundary: &str) -> Form {
    let mut form = Form::default();
    let delimiter = format!("--{}", boundary).into_bytes();
    let Some(mut pos) = find(body, &delimiter, 0) else {
        return form;
    };
    loop {
        pos += delimiter.len();
        if body[pos..].starts_with(b"--") {
            break;
        }
        // Skip the rest of the delimiter line.
        let Some(line_end) = find(body, b"\n", pos) else { break };
        let headers_start = line_end + 1;
        let (headers_end, content_start) = match find(body, b"\r\n\r\n", headers_start) {
            Some(i) if find(body, b"\n\n", headers_start).is_none_or(|j| i < j) => (i, i + 4),
            _ => match find(body, b"\n\n", headers_start) {
                Some(j) => (j, j + 2),
                None => break,
            },
        };
        let Some(next) = find(body, &delimiter, content_start) else { break };
        let mut content_end = next;
        if content_end > content_start && body[content_end - 1] == b'\n' {
            content_end -= 1;
        }
        if content_end > content_start && body[content_end - 1] == b'\r' {
            content_end -= 1;
        }
        let headers = latin1(&body[headers_start..headers_end]);
        let mut name = None;
        let mut filename = None;
        let mut content_type = None;
        for line in headers.lines() {
            let Some((key, value)) = line.split_once(':') else { continue };
            let value = value.trim();
            if key.trim().eq_ignore_ascii_case("content-disposition") {
                name = header_param(value, "name");
                filename = header_param(value, "filename");
            } else if key.trim().eq_ignore_ascii_case("content-type") {
                content_type = Some(value.to_string());
            }
        }
        let data = body[content_start..content_end.max(content_start)].to_vec();
        if let Some(name) = name {
            if filename.is_some() {
                form.files.push((name, UploadedFile { content_type, data }));
            } else {
                form.fields.push((name, String::from_utf8_lossy(&data).into_owned()));
            }
        }
        pos = next;
    }
    form
}

/// A cookie value without its quotes and backslash escapes.
fn unquote_cookie(value: &str) -> String {
    let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
        return value.to_string();
    };
    let bytes = inner.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 4 <= bytes.len()
            && bytes[i + 1..i + 4].iter().all(|b| (b'0'..=b'7').contains(b))
        {
            let v = u8::from_str_radix(&inner[i + 1..i + 4], 8).unwrap_or(b'?');
            out.push(v);
            i += 4;
        } else if bytes[i] == b'\\' && i + 1 < bytes.len() {
            out.push(bytes[i + 1]);
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

/// Werkzeug's reason phrases, used in error bodies.
pub fn werkzeug_phrase(code: u16) -> Option<&'static str> {
    Some(match code {
        100 => "Continue", 101 => "Switching Protocols", 102 => "Processing", 103 => "Early Hints",
        200 => "OK", 201 => "Created", 202 => "Accepted", 203 => "Non Authoritative Information",
        204 => "No Content", 205 => "Reset Content", 206 => "Partial Content", 207 => "Multi Status",
        208 => "Already Reported", 226 => "IM Used",
        300 => "Multiple Choices", 301 => "Moved Permanently", 302 => "Found", 303 => "See Other",
        304 => "Not Modified", 305 => "Use Proxy", 306 => "Switch Proxy", 307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request", 401 => "Unauthorized", 402 => "Payment Required", 403 => "Forbidden",
        404 => "Not Found", 405 => "Method Not Allowed", 406 => "Not Acceptable",
        407 => "Proxy Authentication Required", 408 => "Request Timeout", 409 => "Conflict",
        410 => "Gone", 411 => "Length Required", 412 => "Precondition Failed",
        413 => "Request Entity Too Large", 414 => "Request URI Too Long",
        415 => "Unsupported Media Type", 416 => "Requested Range Not Satisfiable",
        417 => "Expectation Failed", 418 => "I'm a teapot", 421 => "Misdirected Request",
        422 => "Unprocessable Entity", 423 => "Locked", 424 => "Failed Dependency",
        425 => "Too Early", 426 => "Upgrade Required", 428 => "Precondition Required",
        429 => "Too Many Requests", 431 => "Request Header Fields Too Large", 449 => "Retry With",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error", 501 => "Not Implemented", 502 => "Bad Gateway",
        503 => "Service Unavailable", 504 => "Gateway Timeout", 505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates", 507 => "Insufficient Storage", 508 => "Loop Detected",
        510 => "Not Extended", 511 => "Network Authentication Failed",
        _ => return None,
    })
}

/// httpbin's STATUS_PHRASES: Werkzeug's, with the ones httpbin.org spells
/// differently, and 306 and 449 left out.
pub fn status_phrase(code: u16) -> &'static str {
    match code {
        203 => "Non-Authoritative Information",
        207 => "Multi-Status",
        511 => "Network Authentication Required",
        306 | 449 => "Unknown Status",
        _ => werkzeug_phrase(code).unwrap_or("Unknown Status"),
    }
}

pub fn status(code: u16) -> StatusCode {
    StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

pub fn response(code: u16, content_type: &str, body: impl Into<Body>) -> Response {
    let mut res = Response::new(body.into());
    *res.status_mut() = status(code);
    set_header(&mut res, "content-type", content_type);
    res
}

/// A str returned from a Flask view: 200, text/html.
pub fn html(body: impl Into<Body>) -> Response {
    response(200, HTML_UTF8, body)
}

/// Flask's jsonify: sorted keys, indent 2, a trailing newline.
pub fn jsonify(value: &Value) -> Response {
    response(200, "application/json", json_body(value))
}

pub fn json_body(value: &Value) -> String {
    let mut body = py_json(value, true, true);
    body.push('\n');
    body
}

/// Werkzeug's HTML error page for an HTTPException.
pub fn error_page(code: u16) -> Response {
    let description = match code {
        400 => "The browser (or proxy) sent a request that this server could not understand.",
        404 => "The requested URL was not found on the server. If you entered the URL manually please check your spelling and try again.",
        405 => "The method is not allowed for the requested URL.",
        501 => "The server does not support the action requested by the browser.",
        _ => "The server encountered an internal error and was unable to complete your request. Either the server is overloaded or there is an error in the application.",
    };
    let name = werkzeug_phrase(code).unwrap_or("Unknown Error");
    let body = format!(
        "<!doctype html>\n<html lang=en>\n<title>{code} {name}</title>\n<h1>{name}</h1>\n<p>{description}</p>\n"
    );
    response(code, HTML_UTF8, body)
}

pub fn internal_error() -> Response {
    error_page(500)
}

/// A JSON error in httpbin.org's format.
pub fn error_response(code: u16, detail: &str) -> Response {
    let mut map = Map::new();
    map.insert("status_code".into(), Value::from(code));
    map.insert("error".into(), Value::from(werkzeug_phrase(code).unwrap_or("Unknown")));
    map.insert("detail".into(), Value::from(detail));
    let mut body = py_json(&Value::Object(map), true, false);
    body.push('\n');
    response(code, "application/json", body)
}

fn header_value(value: &str) -> Option<HeaderValue> {
    // Werkzeug sends header values as Latin-1; other characters as UTF-8.
    if value.chars().all(|c| (c as u32) < 256) {
        let bytes: Vec<u8> = value.chars().map(|c| c as u8).collect();
        HeaderValue::from_bytes(&bytes).ok()
    } else {
        HeaderValue::from_bytes(value.as_bytes()).ok()
    }
}

/// Replaces a header. Names or values hyper cannot send are skipped.
pub fn set_header(res: &mut Response, name: &str, value: &str) {
    if let (Ok(n), Some(v)) = (HeaderName::from_bytes(name.as_bytes()), header_value(value)) {
        res.headers_mut().insert(n, v);
    }
}

/// Adds a header, keeping any with the same name.
pub fn add_header(res: &mut Response, name: &str, value: &str) {
    if let (Ok(n), Some(v)) = (HeaderName::from_bytes(name.as_bytes()), header_value(value)) {
        res.headers_mut().append(n, v);
    }
}

/// Flask's method handling for a rule: OPTIONS gets the automatic answer,
/// HEAD is allowed with GET, anything else not listed is a 405.
pub fn check_methods(req: &Req, allowed: &[&str]) -> Option<Response> {
    let method = req.method.as_str();
    if allowed.contains(&method) || (method == "HEAD" && allowed.contains(&"GET")) {
        return None;
    }
    let mut methods: Vec<&str> = allowed.to_vec();
    if allowed.contains(&"GET") {
        methods.push("HEAD");
    }
    methods.push("OPTIONS");
    methods.sort_unstable();
    let allow = methods.join(", ");
    let mut res = if method == "OPTIONS" {
        html("")
    } else {
        error_page(405)
    };
    set_header(&mut res, "allow", &allow);
    Some(res)
}

pub const GET: &[&str] = &["GET"];

/// Options for `dump_cookie`.
#[derive(Default, Clone)]
pub struct CookieOptions {
    pub domain: Option<String>,
    pub path: Option<String>,
    pub secure: bool,
    pub httponly: bool,
    pub samesite: Option<String>,
}

impl CookieOptions {
    pub fn secure(secure: bool) -> Self {
        CookieOptions { path: Some("/".into()), secure, ..Default::default() }
    }
}

/// A Set-Cookie value as Werkzeug's `dump_cookie` writes it.
pub fn dump_cookie(key: &str, value: &str, options: &CookieOptions, delete: bool) -> String {
    // A non-ASCII key goes out as its UTF-8 bytes ("mojibake" in Werkzeug).
    let key = latin1(key.as_bytes());
    let mut parts = vec![format!("{}={}", key, quote_cookie_value(value))];
    if let Some(domain) = options.domain.as_deref().filter(|d| !d.is_empty()) {
        let domain = domain.split(':').next().unwrap_or("").trim_start_matches('.');
        parts.push(format!("Domain={}", domain.to_lowercase()));
    }
    if delete {
        parts.push("Expires=Thu, 01 Jan 1970 00:00:00 GMT".into());
        parts.push("Max-Age=0".into());
    }
    if options.secure {
        parts.push("Secure".into());
    }
    if options.httponly {
        parts.push("HttpOnly".into());
    }
    if let Some(path) = &options.path {
        parts.push(format!("Path={}", quote(path, "%!$&'()*+,/:=@")));
    }
    if let Some(samesite) = &options.samesite {
        parts.push(format!("SameSite={}", samesite));
    }
    parts.join("; ")
}

fn quote_cookie_value(value: &str) -> String {
    let plain = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || "!#$%&'()*+-./:<=>?@[]^`{|}~".contains(c));
    if plain {
        return value.to_string();
    }
    let mut out = String::from("\"");
    for &b in value.as_bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x00..=0x1f | b',' | b';' | 0x7f..=0xff => out.push_str(&format!("\\{:03o}", b)),
            _ => out.push(b as char),
        }
    }
    out.push('"');
    out
}

/// Werkzeug's `redirect()`: a 302 with the small HTML body.
pub fn redirect(location: &str) -> Response {
    let escaped = crate::util::escape_markup(location);
    let body = format!(
        "<!doctype html>\n<html lang=en>\n<title>Redirecting...</title>\n<h1>Redirecting...</h1>\n<p>You should be redirected automatically to the target URL: <a href=\"{escaped}\">{escaped}</a>. If not, click the link.\n"
    );
    let mut res = response(302, HTML_UTF8, body);
    set_header(&mut res, "location", location);
    res
}

/// `url_for(..., _external=True)`: the Host header and the request scheme
/// (no proxy headers, as Flask does without ProxyFix).
pub fn external_url(req: &Req, path: &str) -> String {
    format!("http://{}{}", req.host(), path)
}
