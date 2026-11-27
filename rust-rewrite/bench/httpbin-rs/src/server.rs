//! An HTTP/1.x server that frames requests and responses the way gunicorn
//! 26 (gevent worker, default settings) does: its request parser checks, its
//! error pages, its default response headers and its keep-alive rules.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::pyfmt::{py_bytes_repr, py_repr};
use crate::request::Request;
use crate::response::{Chunk, Finalized, Outcome};
use crate::urls::{unquote_to_bytes, urlsplit};
use crate::werkzeug::{http_date, now_unix};

const LIMIT_REQUEST_LINE: usize = 4094;
const LIMIT_REQUEST_FIELDS: usize = 100;
const LIMIT_REQUEST_FIELD_SIZE: usize = 8190;
const KEEPALIVE: Duration = Duration::from_secs(2);

pub async fn serve(bind: &str) -> std::io::Result<()> {
    let listener = TcpListener::bind(bind).await?;
    let local = listener.local_addr()?;
    loop {
        let (sock, peer) = listener.accept().await?;
        let _ = sock.set_nodelay(true);
        tokio::spawn(async move {
            let _ = handle_connection(sock, peer, local).await;
        });
    }
}

/// A parse failure that gunicorn answers with its own error page.
pub struct ParseError {
    pub status: u16,
    pub reason: &'static str,
    pub mesg: String,
}

fn bad_request(mesg: String) -> ParseError {
    ParseError { status: 400, reason: "Bad Request", mesg }
}

enum ReadOutcome {
    Request(Box<Request>),
    /// The connection is to be closed without a response.
    Close,
    Error(ParseError),
}

fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    if h.len() < n.len() {
        return None;
    }
    h.windows(n.len()).position(|w| w == n)
}

fn is_token(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c))
}

struct Conn {
    sock: TcpStream,
    buf: Vec<u8>,
}

impl Conn {
    /// Read more data; false on EOF.
    async fn fill(&mut self) -> std::io::Result<bool> {
        let mut tmp = [0u8; 8192];
        let n = self.sock.read(&mut tmp).await?;
        if n == 0 {
            return Ok(false);
        }
        self.buf.extend_from_slice(&tmp[..n]);
        Ok(true)
    }
}

async fn handle_connection(sock: TcpStream, peer: SocketAddr, local: SocketAddr) -> std::io::Result<()> {
    let mut conn = Conn { sock, buf: Vec::new() };
    loop {
        let outcome = match tokio::time::timeout(KEEPALIVE, read_head(&mut conn, peer, local)).await {
            Err(_) => return Ok(()),
            Ok(Err(_)) => return Ok(()),
            Ok(Ok(o)) => o,
        };
        let mut req = match outcome {
            ReadOutcome::Close => return Ok(()),
            ReadOutcome::Error(e) => {
                write_error(&mut conn.sock, &e).await;
                return Ok(());
            }
            ReadOutcome::Request(r) => r,
        };
        if req.expect_continue {
            conn.sock.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
        }
        if !read_body(&mut conn, &mut req).await? {
            return Ok(());
        }
        let keep = respond(&mut conn.sock, &req).await? && !req.body_error;
        if !keep {
            let _ = conn.sock.shutdown().await;
            return Ok(());
        }
    }
}

async fn read_head(conn: &mut Conn, peer: SocketAddr, local: SocketAddr) -> std::io::Result<ReadOutcome> {
    // request line
    if conn.buf.is_empty() && !conn.fill().await? {
        return Ok(ReadOutcome::Close);
    }
    let line_end;
    loop {
        if let Some(idx) = find(&conn.buf, b"\r\n") {
            if idx > LIMIT_REQUEST_LINE {
                return Ok(ReadOutcome::Error(bad_request(format!(
                    "Request Line is too large ({} > {})",
                    idx, LIMIT_REQUEST_LINE
                ))));
            }
            line_end = idx;
            break;
        }
        if conn.buf.len() >= 2 && conn.buf.len() - 2 > LIMIT_REQUEST_LINE {
            return Ok(ReadOutcome::Error(bad_request(format!(
                "Request Line is too large ({} > {})",
                conn.buf.len(),
                LIMIT_REQUEST_LINE
            ))));
        }
        if !conn.fill().await? {
            return Ok(ReadOutcome::Close);
        }
    }
    let line = conn.buf[..line_end].to_vec();
    let rest_start = line_end + 2;
    let mut req = match parse_request_line(&line) {
        Ok(r) => r,
        Err(e) => return Ok(ReadOutcome::Error(e)),
    };
    // headers
    let max_buffer_headers = LIMIT_REQUEST_FIELDS * (LIMIT_REQUEST_FIELD_SIZE + 2) + 4;
    let (header_block, consumed) = loop {
        let data = &conn.buf[rest_start..];
        if data.starts_with(b"\r\n") {
            break (Vec::new(), rest_start + 2);
        }
        if let Some(idx) = find(data, b"\r\n\r\n") {
            break (data[..idx].to_vec(), rest_start + idx + 4);
        }
        if !conn.fill().await? {
            return Ok(ReadOutcome::Close);
        }
        if conn.buf.len() - rest_start > max_buffer_headers {
            return Ok(ReadOutcome::Error(ParseError {
                status: 431,
                reason: "Request Header Fields Too Large",
                mesg: "Error parsing headers: 'max buffer headers'".into(),
            }));
        }
    };
    conn.buf.drain(..consumed);
    let trusted = matches!(peer.ip().to_string().as_str(), "127.0.0.1" | "::1");
    if let Err(e) = parse_headers(&header_block, &mut req, trusted) {
        return Ok(ReadOutcome::Error(e));
    }
    if let Err(e) = set_body_reader(&mut req) {
        return Ok(ReadOutcome::Error(e));
    }
    // gunicorn's wsgi.create: a SCRIPT_NAME header sets SCRIPT_NAME
    let script = req.headers.iter().find(|(n, _)| n == "SCRIPT_NAME").map(|(_, v)| v.clone());
    if let Some(script) = script {
        if !script.is_empty() {
            let raw_path = req.raw_path.clone();
            if !raw_path.starts_with(&script) {
                return Ok(ReadOutcome::Error(ParseError {
                    status: 500,
                    reason: "Bad Request",
                    mesg: format!(
                        "Configuration problem: Request path {} does not start with SCRIPT_NAME {}",
                        py_repr(&raw_path),
                        py_repr(&script)
                    ),
                }));
            }
            req.path_info = latin1(&unquote_to_bytes(raw_path[script.len()..].as_bytes()));
            req.script_name = script;
        }
    }
    req.remote_addr = peer.ip().to_string();
    req.server_name = local.ip().to_string();
    req.server_port = local.port().to_string();
    Ok(ReadOutcome::Request(Box::new(req)))
}

fn parse_request_line(line: &[u8]) -> Result<Request, ParseError> {
    let line_s = latin1(line);
    let invalid_line = || bad_request(format!("Invalid Request Line '{}'", format_args!("Invalid HTTP request line: {}", py_repr(&line_s))));
    let bits: Vec<&str> = line_s.splitn(3, ' ').collect();
    if bits.len() != 3 {
        return Err(invalid_line());
    }
    let method = bits[0];
    let bad_method = || bad_request(format!("Invalid Method '{}'", format_args!("Invalid HTTP method: {}", py_repr(method))));
    if method.chars().any(|c| c.is_ascii_lowercase() || c == '#') {
        return Err(bad_method());
    }
    let mlen = method.chars().count();
    if !(3..=20).contains(&mlen) {
        return Err(bad_method());
    }
    if !is_token(method) {
        return Err(bad_method());
    }
    let uri = bits[1];
    if uri.is_empty() {
        return Err(invalid_line());
    }
    if uri == "*" && method != "OPTIONS" {
        return Err(invalid_line());
    }
    if method != "CONNECT" && uri != "*" && !uri.starts_with('/') && !uri.contains("://") {
        return Err(invalid_line());
    }
    let parts = if let Some(stripped) = uri.strip_prefix("//") {
        let _ = stripped;
        urlsplit(&format!(".{}", uri)).map(|mut p| {
            p.path = p.path[1..].to_string();
            p
        })
    } else {
        urlsplit(uri)
    };
    let parts = parts.map_err(|_| invalid_line())?;
    let version_s = bits[2];
    let vb = version_s.as_bytes();
    let version_ok = vb.len() == 8 && version_s.starts_with("HTTP/") && vb[5].is_ascii_digit() && vb[6] == b'.' && vb[7].is_ascii_digit();
    if !version_ok {
        return Err(bad_request(format!("Invalid HTTP Version '{}'", format_args!("Invalid HTTP Version: {}", py_repr(version_s)))));
    }
    let version = (vb[5] - b'0', vb[7] - b'0');
    if !(version >= (1, 0) && version < (2, 0)) {
        return Err(bad_request(format!(
            "Invalid HTTP Version '{}'",
            format_args!("Invalid HTTP Version: ({}, {})", version.0, version.1)
        )));
    }
    let mut req = Request::default();
    req.method = method.to_string();
    req.raw_uri = uri.to_string();
    // PATH_INFO = unquote_to_bytes(path as UTF-8).decode('latin-1')
    req.path_info = latin1(&unquote_to_bytes(parts.path.as_bytes()));
    req.raw_path = parts.path.clone();
    req.query_string = parts.query.clone();
    req.version = version;
    req.scheme = "http".into();
    Ok(req)
}

fn parse_headers(data: &[u8], req: &mut Request, trusted: bool) -> Result<(), ParseError> {
    if data.is_empty() {
        return Ok(());
    }
    let text = latin1(data);
    let mut lines: std::collections::VecDeque<&str> = text.split("\r\n").collect();
    let mut scheme_set = false;
    let mut seen: Vec<String> = Vec::new();
    while let Some(curr) = lines.pop_front() {
        if req.headers.len() >= LIMIT_REQUEST_FIELDS {
            return Err(ParseError {
                status: 431,
                reason: "Request Header Fields Too Large",
                mesg: "Error parsing headers: 'limit request headers fields'".into(),
            });
        }
        let header_length = curr.len() + 2;
        let colon = curr.find(':');
        if colon.map(|i| i == 0).unwrap_or(true) {
            return Err(bad_request(format!("Invalid HTTP Header: {}", py_repr(curr))));
        }
        let (name, value) = curr.split_at(colon.unwrap());
        let value = &value[1..];
        if !is_token(name) {
            return Err(bad_request(format!("Invalid HTTP header name: {}", py_repr(name))));
        }
        let name = name.to_uppercase();
        let value = value.trim_matches(|c| c == ' ' || c == '\t').to_string();
        if let Some(next) = lines.front() {
            if next.starts_with(' ') || next.starts_with('\t') {
                return Err(bad_request(format!("Obsolete line folding is unacceptable: {}", py_repr(&name))));
            }
        }
        if value.chars().any(|c| (c as u32) < 0x20 && c != '\t' || c as u32 == 0x7f) {
            return Err(bad_request(format!("Invalid HTTP Header: {}", py_repr(&name))));
        }
        if header_length > LIMIT_REQUEST_FIELD_SIZE {
            return Err(ParseError {
                status: 431,
                reason: "Request Header Fields Too Large",
                mesg: "Error parsing headers: 'limit request headers fields size'".into(),
            });
        }
        // _apply_header_policy
        if name == "HOST" || name == "CONTENT-TYPE" {
            if seen.contains(&name) {
                return Err(bad_request(format!("Invalid HTTP Header: {}", py_repr(&name))));
            }
            seen.push(name.clone());
        }
        if name == "EXPECT" {
            if value.to_lowercase() == "100-continue" {
                if req.version >= (1, 1) {
                    req.expect_continue = true;
                }
            } else {
                return Err(ParseError {
                    status: 417,
                    reason: "Expectation Failed",
                    mesg: format!("Unable to comply with expectation: {}", py_repr(&value)),
                });
            }
        }
        if trusted {
            let secure = match name.as_str() {
                "X-FORWARDED-PROTOCOL" => Some(value == "ssl"),
                "X-FORWARDED-PROTO" => Some(value == "https"),
                "X-FORWARDED-SSL" => Some(value == "on"),
                _ => None,
            };
            if let Some(secure) = secure {
                let scheme = if secure { "https" } else { "http" };
                if scheme_set {
                    if scheme != req.scheme {
                        return Err(bad_request("Contradictory scheme headers".into()));
                    }
                } else {
                    scheme_set = true;
                    req.scheme = scheme.into();
                }
            }
        }
        if name.contains('_') && !(trusted && (name == "SCRIPT_NAME" || name == "PATH_INFO")) {
            continue;
        }
        req.headers.push((name, value));
    }
    Ok(())
}

fn set_body_reader(req: &mut Request) -> Result<(), ParseError> {
    let mut chunked = false;
    let mut content_length: Option<String> = None;
    for (name, value) in &req.headers {
        if name == "CONTENT-LENGTH" {
            if content_length.is_some() {
                return Err(bad_request("Invalid HTTP Header: 'CONTENT-LENGTH'".into()));
            }
            content_length = Some(value.clone());
        } else if name == "TRANSFER-ENCODING" {
            for val in value.split(',') {
                let v = val.trim().to_lowercase();
                if v == "chunked" {
                    if chunked {
                        return Err(bad_request("Invalid HTTP Header: 'TRANSFER-ENCODING'".into()));
                    }
                    chunked = true;
                } else if v == "identity" {
                    if chunked {
                        return Err(bad_request("Invalid HTTP Header: 'TRANSFER-ENCODING'".into()));
                    }
                } else if v == "compress" || v == "deflate" || v == "gzip" {
                    if chunked {
                        return Err(bad_request("Invalid HTTP Header: 'TRANSFER-ENCODING'".into()));
                    }
                    req.must_close = true;
                } else {
                    return Err(ParseError {
                        status: 501,
                        reason: "Bad Request",
                        mesg: format!("Unsupported transfer coding: {}", py_repr(value)),
                    });
                }
            }
        }
    }
    if chunked {
        if req.version < (1, 1) {
            return Err(bad_request("Invalid HTTP Header: 'TRANSFER-ENCODING'".into()));
        }
        if content_length.is_some() {
            return Err(bad_request("Invalid HTTP Header: 'CONTENT-LENGTH'".into()));
        }
        req.body_chunked = true;
    } else if let Some(cl) = content_length {
        if cl.is_empty() || !cl.chars().all(|c| c.is_ascii_digit()) {
            return Err(bad_request("Invalid HTTP Header: 'CONTENT-LENGTH'".into()));
        }
        req.body_length = cl.trim_start_matches('0').parse::<usize>().unwrap_or(0);
        if cl.trim_start_matches('0').len() > 18 {
            req.body_length = usize::MAX;
        }
    }
    Ok(())
}

/// Read the request body; false if the connection must be dropped.
async fn read_body(conn: &mut Conn, req: &mut Request) -> std::io::Result<bool> {
    if req.body_chunked {
        let mut body = Vec::new();
        loop {
            // chunk size line
            let idx = loop {
                if let Some(i) = find(&conn.buf, b"\r\n") {
                    break i;
                }
                if !conn.fill().await? {
                    return Ok(false);
                }
            };
            let line = conn.buf[..idx].to_vec();
            conn.buf.drain(..idx + 2);
            let mut size_part: &[u8] = &line;
            if let Some(semi) = line.iter().position(|&c| c == b';') {
                if line[semi + 1..].contains(&b'\r') {
                    req.body_error = true;
                    break;
                }
                size_part = &line[..semi];
                while let Some((&last, rest)) = size_part.split_last() {
                    if last == b' ' || last == b'\t' {
                        size_part = rest;
                    } else {
                        break;
                    }
                }
            }
            if size_part.is_empty() || !size_part.iter().all(|c| c.is_ascii_hexdigit()) {
                req.body_error = true;
                break;
            }
            let size = match usize::from_str_radix(std::str::from_utf8(size_part).unwrap(), 16) {
                Ok(s) => s,
                Err(_) => {
                    req.body_error = true;
                    break;
                }
            };
            if size == 0 {
                // trailers: up to an empty line
                loop {
                    if conn.buf.starts_with(b"\r\n") {
                        conn.buf.drain(..2);
                        break;
                    }
                    if let Some(i) = find(&conn.buf, b"\r\n\r\n") {
                        conn.buf.drain(..i + 4);
                        break;
                    }
                    if !conn.fill().await? {
                        return Ok(false);
                    }
                }
                break;
            }
            while conn.buf.len() < size + 2 {
                if !conn.fill().await? {
                    if conn.buf.len() < size {
                        return Ok(false);
                    }
                    break;
                }
            }
            body.extend_from_slice(&conn.buf[..size]);
            if conn.buf.len() < size + 2 || &conn.buf[size..size + 2] != b"\r\n" {
                req.body_error = true;
                break;
            }
            conn.buf.drain(..size + 2);
        }
        req.body = body;
    } else {
        let n = req.body_length;
        while conn.buf.len() < n {
            if !conn.fill().await? {
                return Ok(false);
            }
        }
        req.body = conn.buf[..n].to_vec();
        conn.buf.drain(..n);
    }
    Ok(true)
}

fn html_escape_quote(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#x27;")
}

/// gunicorn's `util.write_error`.
pub fn error_bytes(e: &ParseError) -> Option<Vec<u8>> {
    let html = format!(
        "<html>\n  <head>\n    <title>{}</title>\n  </head>\n  <body>\n    <h1><p>{}</p></h1>\n    {}\n  </body>\n</html>\n",
        e.reason,
        e.reason,
        html_escape_quote(&e.mesg)
    );
    let http = format!(
        "HTTP/1.1 {} {}\r\nConnection: close\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{}",
        e.status,
        e.reason,
        html.chars().count(),
        html
    );
    // encoded as latin-1; a character beyond U+00FF makes the write fail
    if http.chars().any(|c| c as u32 > 0xff) {
        return None;
    }
    Some(http.chars().map(|c| c as u8).collect())
}

async fn write_error(sock: &mut TcpStream, e: &ParseError) {
    if let Some(b) = error_bytes(e) {
        let _ = sock.write_all(&b).await;
    }
    let _ = sock.shutdown().await;
}

fn is_hoppish(name: &str) -> bool {
    matches!(
        name.trim().to_lowercase().as_str(),
        "connection" | "keep-alive" | "proxy-authenticate" | "proxy-authorization" | "te" | "trailers" | "transfer-encoding" | "upgrade" | "server" | "date"
    )
}

fn req_should_close(req: &Request) -> bool {
    if req.must_close {
        return true;
    }
    for (h, v) in &req.headers {
        if h == "CONNECTION" {
            let v = v.to_lowercase();
            let v = v.trim_matches(|c| c == ' ' || c == '\t');
            if v == "close" {
                return true;
            } else if v == "keep-alive" {
                return false;
            }
            break;
        }
    }
    req.version <= (1, 0)
}

/// Run the app and write its response; returns whether to keep the
/// connection open.
async fn respond(sock: &mut TcpStream, req: &Request) -> std::io::Result<bool> {
    let fin: Finalized = match crate::app::run(req).await {
        Outcome::Response(f) => f,
        Outcome::ServerError => {
            let e = ParseError { status: 500, reason: "Internal Server Error", mesg: String::new() };
            write_error(sock, &e).await;
            return Ok(false);
        }
    };
    // gunicorn process_headers
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut response_length: Option<u64> = None;
    for (name, value) in &fin.headers {
        if !is_token(name) {
            let e = bad_request(format!("Invalid HTTP header name: {}", py_repr(&py_repr(name))));
            write_error(sock, &e).await;
            return Ok(false);
        }
        if !value.chars().all(|c| c == ' ' || c == '\t' || (0x21..=0x7e).contains(&(c as u32)) || (0x80..=0xff).contains(&(c as u32))) {
            let e = bad_request(format!("Invalid HTTP Header: {}", py_repr(&py_repr(value))));
            write_error(sock, &e).await;
            return Ok(false);
        }
        let value = value.trim_matches(|c| c == ' ' || c == '\t').to_string();
        let lname = name.to_lowercase();
        if lname == "content-length" {
            response_length = value.parse::<u64>().ok();
        } else if is_hoppish(name) {
            continue;
        }
        headers.push((name.clone(), value));
    }
    let status_code = fin.status_code;
    let omits_body = req.method == "HEAD" || status_code == 204 || status_code == 304 || (100..200).contains(&status_code);
    if omits_body && (status_code == 204 || (100..200).contains(&status_code)) {
        headers.retain(|(k, _)| k.to_lowercase() != "content-length");
        response_length = None;
    }
    let chunked = response_length.is_none() && req.version > (1, 0) && !omits_body;
    let should_close = if req_should_close(req) {
        true
    } else if response_length.is_some() || chunked {
        false
    } else if req.method == "HEAD" {
        false
    } else {
        !(status_code < 200 || status_code == 204 || status_code == 304)
    };
    let mut head = String::new();
    head.push_str(&format!("HTTP/{}.{} {}\r\n", req.version.0, req.version.1, fin.status));
    head.push_str("Server: gunicorn\r\n");
    head.push_str(&format!("Date: {}\r\n", http_date(now_unix() as i64)));
    head.push_str(&format!("Connection: {}\r\n", if should_close { "close" } else { "keep-alive" }));
    if chunked {
        head.push_str("Transfer-Encoding: chunked\r\n");
    }
    for (k, v) in &headers {
        head.push_str(&format!("{}: {}\r\n", k, v));
    }
    head.push_str("\r\n");
    let head_bytes: Vec<u8> = head.chars().map(|c| c as u32 as u8).collect();
    sock.write_all(&head_bytes).await?;
    let mut sent: u64 = 0;
    let mut aborted = false;
    for item in fin.body {
        match item {
            Chunk::Abort => {
                aborted = true;
                break;
            }
            Chunk::Data { delay, data } => {
                crate::response::gevent_sleep(delay).await;
                if omits_body {
                    continue;
                }
                let mut data = data;
                if let Some(limit) = response_length {
                    if sent >= limit {
                        continue;
                    }
                    let tosend = (limit - sent).min(data.len() as u64) as usize;
                    data.truncate(tosend);
                }
                if data.is_empty() {
                    continue;
                }
                sent += data.len() as u64;
                if chunked {
                    let mut c = format!("{:X}\r\n", data.len()).into_bytes();
                    c.extend_from_slice(&data);
                    c.extend_from_slice(b"\r\n");
                    sock.write_all(&c).await?;
                } else {
                    sock.write_all(&data).await?;
                }
            }
        }
    }
    if aborted {
        let _ = sock.shutdown().await;
        return Ok(false);
    }
    if chunked {
        sock.write_all(b"0\r\n\r\n").await?;
    }
    sock.flush().await?;
    let _ = py_bytes_repr;
    Ok(!should_close)
}
