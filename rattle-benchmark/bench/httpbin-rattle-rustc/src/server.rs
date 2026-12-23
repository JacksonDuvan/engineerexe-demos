//! The HTTP server: one thread for each connection, and responses in gunicorn's form.

use crate::app::App;
use crate::clock::{http_date, now};
use crate::request::Request;
use crate::response::{Body, Response, Sink, status_name};
use crate::text::{escape_html_stdlib, python_repr, to_latin1, trim_blanks};
use crate::wire::{Connection, Refusal, is_token};
use std::io::{self, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// How long a connection may wait for its next request.
const KEEP_ALIVE: Duration = Duration::from_secs(2);
/// Deeply nested JSON takes some stack.
const STACK_SIZE: usize = 2 * 1024 * 1024;

pub fn run(address: &str, app: App) -> io::Result<()> {
    let listener = TcpListener::bind(address)?;
    let app = Arc::new(app);
    loop {
        let Ok((stream, peer)) = listener.accept() else {
            // Most likely there are too many open files. Some connection has to end first.
            thread::sleep(Duration::from_millis(10));
            continue;
        };
        let app = Arc::clone(&app);
        let peer = peer.ip().to_string();
        // Without a thread the connection is dropped, and the server goes on.
        let _ = thread::Builder::new().stack_size(STACK_SIZE).spawn(move || {
            let _ = serve(&app, stream, &peer);
        });
    }
}

fn serve(app: &App, stream: TcpStream, peer: &str) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(KEEP_ALIVE))?;
    let server = stream.local_addr()?.to_string();
    let is_trusted = peer == "127.0.0.1" || peer == "::1";
    let mut connection = Connection::new(stream, is_trusted);
    loop {
        let raw = match connection.next_request() {
            Ok(raw) => raw,
            Err(Refusal::Closed) => return Ok(()),
            Err(Refusal::Invalid { code, reason, message }) => {
                return write_error(&mut connection.stream, code, reason, &message);
            }
        };
        let is_closing = raw.is_closing || raw.body.is_err();
        let request = Request::new(raw, peer.to_string(), &server);
        let Some(response) = app.handle(&request) else {
            return write_error(&mut connection.stream, 500, "Internal Server Error", "");
        };
        if !respond(&mut connection.stream, &request, response, is_closing)? {
            let _ = connection.stream.shutdown(Shutdown::Write);
            return Ok(());
        }
    }
}

/// The server's own error page, after which the connection ends.
fn write_error(stream: &mut TcpStream, code: u16, reason: &str, message: &str) -> io::Result<()> {
    let page = format!(
        "<html>\n  <head>\n    <title>{}</title>\n  </head>\n  <body>\n    <h1><p>{}</p></h1>\n    {}\n  \
         </body>\n</html>\n",
        reason,
        reason,
        escape_html_stdlib(message)
    );
    let mut body = Vec::new();
    if !to_latin1(&page, &mut body) {
        return Ok(());
    }
    let mut out = format!(
        "HTTP/1.1 {} {}\r\nConnection: close\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n",
        code,
        reason,
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(&body);
    stream.write_all(&out)?;
    stream.shutdown(Shutdown::Write)
}

/// Headers that only the server may send.
fn is_hop_by_hop(name: &str) -> bool {
    const NAMES: [&str; 10] = [
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailers",
        "transfer-encoding",
        "upgrade",
        "server",
        "date",
    ];
    NAMES.iter().any(|other| other.eq_ignore_ascii_case(name))
}

/// Why a header can't be sent.
fn invalid_header(name: &str, value: &str) -> Option<String> {
    if !is_token(name) {
        return Some(format!("Invalid HTTP header name: {}", python_repr(&python_repr(name))));
    }
    let is_sendable = |c: char| c == '\t' || (' '..='~').contains(&c) || ('\u{80}'..='\u{ff}').contains(&c);
    if !value.chars().all(is_sendable) {
        return Some(format!("Invalid HTTP Header: {}", python_repr(&python_repr(value))));
    }
    None
}

/// Sends a response. Returns whether the connection stays open.
fn respond(
    stream: &mut TcpStream,
    request: &Request,
    response: Response,
    is_closing: bool,
) -> io::Result<bool> {
    let code = response.code;
    let omits_body = request.method == "HEAD" || matches!(code, 100..=199 | 204 | 304);
    let mut length: Option<usize> = None;
    let mut fields = Vec::with_capacity(512);
    for (name, value) in &response.headers.0 {
        if let Some(message) = invalid_header(name, value) {
            write_error(stream, 400, "Bad Request", &message)?;
            return Ok(false);
        }
        let value = trim_blanks(value);
        if name.eq_ignore_ascii_case("Content-Length") {
            length = value.parse().ok();
        } else if is_hop_by_hop(name) {
            continue;
        }
        fields.extend_from_slice(name.as_bytes());
        fields.extend_from_slice(b": ");
        to_latin1(value, &mut fields);
        fields.extend_from_slice(b"\r\n");
    }
    let is_chunked = length.is_none() && !omits_body && request.version > (1, 0);
    let has_end = length.is_some() || is_chunked || request.method == "HEAD" || code < 200 || omits_body;
    let stays_open = !is_closing && has_end;

    let name = status_name(code).map_or("UNKNOWN".to_string(), |name| name.to_uppercase());
    let mut head = format!(
        "HTTP/{}.{} {} {}\r\nServer: gunicorn\r\nDate: {}\r\nConnection: {}\r\n",
        request.version.0,
        request.version.1,
        response.code_text,
        name,
        http_date(now() as u64),
        if stays_open { "keep-alive" } else { "close" }
    )
    .into_bytes();
    if is_chunked {
        head.extend_from_slice(b"Transfer-Encoding: chunked\r\n");
    }
    head.extend_from_slice(&fields);
    head.extend_from_slice(b"\r\n");

    if omits_body {
        stream.write_all(&head)?;
        return Ok(stays_open);
    }
    let mut writer = Writer { stream, head, is_chunked, left: length };
    match response.body {
        Body::Full(body) => writer.write(&body)?,
        Body::Stream(produce) => produce(&mut writer)?,
    }
    writer.finish()?;
    Ok(stays_open)
}

/// Writes a body, with the head before its first piece.
struct Writer<'a> {
    stream: &'a mut TcpStream,
    head: Vec<u8>,
    is_chunked: bool,
    /// How much of the promised length is still to come.
    left: Option<usize>,
}

impl<'a> Sink for Writer<'a> {
    fn write(&mut self, piece: &[u8]) -> io::Result<()> {
        let mut piece = piece;
        if let Some(left) = &mut self.left {
            piece = &piece[..piece.len().min(*left)];
            *left -= piece.len();
        }
        if piece.is_empty() {
            return Ok(());
        }
        let mut out = std::mem::take(&mut self.head);
        if self.is_chunked {
            out.extend_from_slice(format!("{:X}\r\n", piece.len()).as_bytes());
            out.extend_from_slice(piece);
            out.extend_from_slice(b"\r\n");
        } else if out.is_empty() {
            return self.stream.write_all(piece);
        } else {
            out.extend_from_slice(piece);
        }
        self.stream.write_all(&out)
    }
}

impl<'a> Writer<'a> {
    fn finish(&mut self) -> io::Result<()> {
        let mut out = std::mem::take(&mut self.head);
        if self.is_chunked {
            out.extend_from_slice(b"0\r\n\r\n");
        }
        if out.is_empty() { Ok(()) } else { self.stream.write_all(&out) }
    }
}
