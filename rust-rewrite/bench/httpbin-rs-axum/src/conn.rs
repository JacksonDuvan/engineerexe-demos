//! The connection layer: what gunicorn does around the WSGI app.
//!
//! - gunicorn accepts request targets the `http` crate refuses (raw `<`,
//!   `>`, `` ` ``, non-ASCII bytes...). `TargetFixer` sits between the socket
//!   and hyper, percent-encodes those bytes in each request line so hyper
//!   can parse it, and keeps the target as sent for the handlers
//!   (`RawTarget`). It follows Content-Length and chunked framing to find
//!   where each request line starts.
//! - `finalize` applies Werkzeug's `get_wsgi_headers` and gunicorn's
//!   `process_headers` to every response, and turns a 1xx final status into
//!   a dropped connection, as a client of gunicorn sees it.

use std::collections::VecDeque;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use axum::body::Body;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// The request target exactly as the client sent it (bytes as Latin-1).
#[derive(Clone)]
pub struct RawTarget(pub String);

/// Request targets in arrival order, shared with the per-connection service.
#[derive(Clone, Default)]
pub struct RawTargets(Arc<Mutex<VecDeque<String>>>);

impl RawTargets {
    pub fn pop(&self) -> Option<String> {
        self.0.lock().ok()?.pop_front()
    }

    fn push(&self, target: String) {
        if let Ok(mut q) = self.0.lock() {
            q.push_back(target);
        }
    }
}

const MAX_HEAD: usize = 64 * 1024;

enum State {
    Head,
    Length(u64),
    ChunkSize(Vec<u8>),
    ChunkData(u64),
    Trailer(Vec<u8>),
    Passthrough,
}

pub struct TargetFixer<S> {
    inner: S,
    targets: RawTargets,
    state: State,
    head: Vec<u8>,
    out: VecDeque<u8>,
}

impl<S> TargetFixer<S> {
    pub fn new(inner: S, targets: RawTargets) -> Self {
        TargetFixer { inner, targets, state: State::Head, head: Vec::new(), out: VecDeque::new() }
    }

    fn feed(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            match &mut self.state {
                State::Passthrough => {
                    self.out.extend(data);
                    return;
                }
                State::Head => {
                    self.head.extend_from_slice(data);
                    data = &[];
                    if let Some(end) = head_end(&self.head) {
                        let rest = self.head.split_off(end);
                        let head = std::mem::take(&mut self.head);
                        self.process_head(&head);
                        // The bytes after the head go through the body state.
                        self.feed(&rest);
                        return;
                    }
                    if self.head.len() > MAX_HEAD {
                        self.out.extend(self.head.drain(..));
                        self.state = State::Passthrough;
                    }
                }
                State::Length(remaining) => {
                    let n = (*remaining).min(data.len() as u64) as usize;
                    self.out.extend(&data[..n]);
                    *remaining -= n as u64;
                    data = &data[n..];
                    if *remaining == 0 {
                        self.state = State::Head;
                    }
                }
                State::ChunkSize(line) => {
                    let Some(pos) = data.iter().position(|&b| b == b'\n') else {
                        line.extend_from_slice(data);
                        self.out.extend(data);
                        return;
                    };
                    line.extend_from_slice(&data[..=pos]);
                    self.out.extend(&data[..=pos]);
                    data = &data[pos + 1..];
                    let text = String::from_utf8_lossy(line);
                    let size = text.trim().split(';').next().unwrap_or("").trim().to_string();
                    self.state = match u64::from_str_radix(&size, 16) {
                        Ok(0) => State::Trailer(Vec::new()),
                        Ok(n) => State::ChunkData(n + 2),
                        Err(_) => State::Passthrough,
                    };
                }
                State::ChunkData(remaining) => {
                    let n = (*remaining).min(data.len() as u64) as usize;
                    self.out.extend(&data[..n]);
                    *remaining -= n as u64;
                    data = &data[n..];
                    if *remaining == 0 {
                        self.state = State::ChunkSize(Vec::new());
                    }
                }
                State::Trailer(line) => {
                    let Some(pos) = data.iter().position(|&b| b == b'\n') else {
                        line.extend_from_slice(data);
                        self.out.extend(data);
                        return;
                    };
                    line.extend_from_slice(&data[..=pos]);
                    self.out.extend(&data[..=pos]);
                    data = &data[pos + 1..];
                    let empty = line.iter().all(|&b| b == b'\r' || b == b'\n');
                    self.state = if empty { State::Head } else { State::Trailer(Vec::new()) };
                }
            }
        }
    }

    /// Rewrites the request line of a complete head and sets the body state.
    fn process_head(&mut self, head: &[u8]) {
        // Empty lines before a request line are skipped, as httparse does.
        let start = head.iter().position(|&b| b != b'\r' && b != b'\n').unwrap_or(head.len());
        let line_end = head[start..].iter().position(|&b| b == b'\n').map_or(head.len(), |p| start + p);
        let line = &head[start..line_end];
        let parts: Vec<&[u8]> = line.splitn(3, |&b| b == b' ').collect();
        self.out.extend(&head[..start]);
        if parts.len() == 3 {
            self.targets.push(parts[1].iter().map(|&b| b as char).collect());
            self.out.extend(parts[0]);
            self.out.push_back(b' ');
            self.out.extend(encode_target(parts[1]));
            self.out.push_back(b' ');
            self.out.extend(parts[2]);
        } else {
            self.out.extend(line);
        }
        self.out.extend(&head[line_end..]);

        let mut length = 0u64;
        let mut chunked = false;
        let mut upgrade = parts.first() == Some(&&b"CONNECT"[..]);
        for header in head[line_end..].split(|&b| b == b'\n') {
            let text = String::from_utf8_lossy(header);
            let Some((name, value)) = text.split_once(':') else { continue };
            let (name, value) = (name.trim().to_ascii_lowercase(), value.trim().to_ascii_lowercase());
            match name.as_str() {
                "content-length" => length = value.parse().unwrap_or(0),
                "transfer-encoding" => chunked = value.split(',').any(|v| v.trim() == "chunked"),
                "upgrade" => upgrade = true,
                _ => {}
            }
        }
        self.state = if upgrade {
            State::Passthrough
        } else if chunked {
            State::ChunkSize(Vec::new())
        } else if length > 0 {
            State::Length(length)
        } else {
            State::Head
        };
    }
}

/// End of a request head: after CRLFCRLF or LFLF (leading blank lines
/// excluded).
fn head_end(buf: &[u8]) -> Option<usize> {
    let start = buf.iter().position(|&b| b != b'\r' && b != b'\n')?;
    let body = &buf[start..];
    let crlf = body.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
    let lf = body.windows(2).position(|w| w == b"\n\n").map(|p| p + 2);
    match (crlf, lf) {
        (Some(a), Some(b)) => Some(start + a.min(b)),
        (a, b) => a.or(b).map(|p| start + p),
    }
}

/// Percent-encodes the bytes the `http` crate refuses in a path or query.
fn encode_target(target: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(target.len());
    let mut in_query = false;
    for &b in target {
        let valid = match b {
            b'#' => true,
            b'?' => {
                in_query = true;
                true
            }
            0x21 | 0x24..=0x3B | 0x3D | 0x40..=0x5F | 0x61..=0x7A | 0x7C | 0x7E => true,
            b'"' | b'{' | b'}' if !in_query => true,
            0x3F..=0x7E if in_query => true,
            _ => false,
        };
        if valid {
            out.push(b);
        } else {
            out.extend(format!("%{:02X}", b).bytes());
        }
    }
    out
}

impl<S: AsyncRead + Unpin> AsyncRead for TargetFixer<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if !this.out.is_empty() {
                let n = this.out.len().min(buf.remaining());
                let chunk: Vec<u8> = this.out.drain(..n).collect();
                buf.put_slice(&chunk);
                return Poll::Ready(Ok(()));
            }
            let mut tmp = [0u8; 16 * 1024];
            let mut tmp_buf = ReadBuf::new(&mut tmp);
            match Pin::new(&mut this.inner).poll_read(cx, &mut tmp_buf) {
                Poll::Ready(Ok(())) => {
                    let filled = tmp_buf.filled();
                    if filled.is_empty() {
                        // EOF: hand over any partial head as is.
                        if this.head.is_empty() {
                            return Poll::Ready(Ok(()));
                        }
                        let head = std::mem::take(&mut this.head);
                        this.out.extend(head);
                        this.state = State::Passthrough;
                        continue;
                    }
                    let data = filled.to_vec();
                    this.feed(&data);
                }
                other => return other,
            }
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for TargetFixer<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }

    fn poll_write_vectored(self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}

// ---------------------------------------------------------------------------
// Responses as gunicorn sends them
// ---------------------------------------------------------------------------

/// An error gunicorn answers itself (`util.write_error`), without the
/// app's headers. Handlers attach it as a response extension.
#[derive(Clone)]
pub struct ServerError {
    pub status: u16,
    pub reason: &'static str,
    pub message: String,
}

impl ServerError {
    pub fn bad_request(message: String) -> Self {
        ServerError { status: 400, reason: "Bad Request", message }
    }

    pub fn internal() -> Self {
        ServerError { status: 500, reason: "Internal Server Error", message: String::new() }
    }

    /// A placeholder response carrying the error, for handlers.
    pub fn into_marker(self) -> Response {
        let mut res = Response::new(Body::empty());
        res.extensions_mut().insert(self);
        res
    }

    fn response(&self) -> Response {
        let body = format!(
            "<html>\n  <head>\n    <title>{reason}</title>\n  </head>\n  <body>\n    <h1><p>{reason}</p></h1>\n    {message}\n  </body>\n</html>\n",
            reason = self.reason,
            message = html_escape(&self.message),
        );
        let mut res = Response::new(Body::from(body));
        *res.status_mut() = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let headers = res.headers_mut();
        headers.insert("connection", HeaderValue::from_static("close"));
        headers.insert("content-type", HeaderValue::from_static("text/html"));
        res
    }
}

/// Python's `html.escape(text, quote=True)`.
fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// The connection is closed without a response.
#[derive(Debug)]
pub struct DropConnection;

impl std::fmt::Display for DropConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("connection dropped as gunicorn does after a 1xx final status")
    }
}

impl std::error::Error for DropConnection {}

/// Headers gunicorn drops from every response (`util.hop_headers`); it
/// adds its own Date. Upgrade is kept only for websockets.
const HOP_HEADERS: &[&str] = &[
    "connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailers",
    "transfer-encoding", "upgrade", "server", "date",
];

/// Werkzeug's entity headers, removed from a 304 (Expires and
/// Content-Location are kept).
const ENTITY_HEADERS_304: &[&str] = &[
    "allow", "content-encoding", "content-language", "content-length", "content-md5",
    "content-range", "content-type", "last-modified",
];

/// Werkzeug's `get_wsgi_headers` plus gunicorn's header processing.
pub fn finalize(mut res: Response) -> Result<Response, DropConnection> {
    if let Some(error) = res.extensions_mut().remove::<ServerError>() {
        return Ok(error.response());
    }
    let status = res.status().as_u16();
    if status < 200 {
        return Err(DropConnection);
    }
    let headers = res.headers_mut();
    // Werkzeug converts the last Location and sets it as the only one.
    if let Some(location) = headers.get_all("location").iter().last().cloned() {
        // Header values go out as Latin-1 when they can, else as UTF-8
        // (http::header_value); read them back the same way.
        let location = match std::str::from_utf8(location.as_bytes()) {
            Ok(text) if !text.is_ascii() && text.chars().any(|c| c as u32 > 0xff) => text.to_string(),
            _ => location.as_bytes().iter().map(|&b| b as char).collect(),
        };
        match crate::urls::iri_to_uri(&location) {
            Some(uri) => {
                if let Ok(v) = HeaderValue::from_str(&uri) {
                    headers.insert("location", v);
                }
            }
            None => return Ok(ServerError::internal().response()),
        }
    }
    if status == 304 {
        for name in ENTITY_HEADERS_304 {
            headers.remove(*name);
        }
    }
    if status == 204 {
        headers.remove("content-length");
    }
    for name in HOP_HEADERS {
        let keep = *name == "upgrade"
            && headers.get(*name).is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"));
        if !keep {
            headers.remove(*name);
        }
    }
    // RFC 9110 5.5: gunicorn strips spaces and tabs around values.
    let names: Vec<HeaderName> = headers.keys().cloned().collect();
    for name in names {
        let values: Vec<HeaderValue> = headers.get_all(&name).iter().cloned().collect();
        if values.iter().any(|v| v.as_bytes().starts_with(b" ") || v.as_bytes().ends_with(b" ")
            || v.as_bytes().starts_with(b"\t") || v.as_bytes().ends_with(b"\t"))
        {
            headers.remove(&name);
            for v in values {
                let trimmed = v.as_bytes().trim_ascii();
                if let Ok(v) = HeaderValue::from_bytes(trimmed) {
                    headers.append(name.clone(), v);
                }
            }
        }
    }
    Ok(res)
}
