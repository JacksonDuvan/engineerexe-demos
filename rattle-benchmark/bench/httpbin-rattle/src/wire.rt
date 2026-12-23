//! Reading requests from a connection, under the same rules and limits as gunicorn.

use crate::text::{from_latin1, python_repr};
use crate::urls;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;

const REQUEST_LINE_LIMIT: usize = 4094;
const FIELD_COUNT_LIMIT: usize = 100;
const FIELD_SIZE_LIMIT: usize = 8190;
const HEAD_LIMIT: usize = FIELD_COUNT_LIMIT * (FIELD_SIZE_LIMIT + 2) + 4;

/// Why there is no request.
pub enum Refusal {
    /// The client is gone, or was quiet for too long.
    Closed,
    /// It gets an error page and the connection ends.
    Invalid { code: u16, reason: &'static str, message: String },
}

pub enum BodyError {
    /// The client left before the end.
    Short,
    /// Its chunks were malformed.
    Broken,
}

pub struct RawRequest {
    pub method: String,
    pub uri: String,
    pub path: String,
    pub query: String,
    pub version: (u8, u8),
    /// Names in upper case, in the order they came.
    pub headers: Vec<(String, String)>,
    pub is_https: bool,
    pub is_closing: bool,
    pub body: Result<Vec<u8>, BodyError>,
}

fn invalid(message: String) -> Refusal {
    Refusal::Invalid { code: 400, reason: "Bad Request", message }
}

fn invalid_header(name: &str) -> Refusal {
    invalid(format!("Invalid HTTP Header: {}", python_repr(name)))
}

fn invalid_name(name: &str) -> Refusal {
    invalid(format!("Invalid HTTP header name: {}", python_repr(name)))
}

fn too_large(what: &str) -> Refusal {
    Refusal::Invalid {
        code: 431,
        reason: "Request Header Fields Too Large",
        message: format!("Error parsing headers: '{}'", what),
    }
}

pub fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(is_token_byte)
}

pub fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

pub struct Connection {
    pub stream: TcpStream,
    /// Bytes that were read but not used yet.
    buffer: Vec<u8>,
    is_trusted: bool,
}

fn find(bytes: &[u8], wanted: &[u8], from: usize) -> Option<usize> {
    let start = from.min(bytes.len());
    bytes[start..].windows(wanted.len()).position(|window| window == wanted).map(|at| start + at)
}

impl Connection {
    /// The headers of proxies only count if they come from this machine.
    pub fn new(stream: TcpStream, is_trusted: bool) -> Connection {
        Connection { stream, buffer: Vec::with_capacity(4096), is_trusted }
    }

    /// Reads more bytes. `false` is the end of the stream, or an error on it.
    fn fill(&mut self, waits: bool) -> bool {
        let mut piece = [0u8; 16384];
        loop {
            match self.stream.read(&mut piece) {
                Ok(count) => {
                    self.buffer.extend_from_slice(&piece[..count]);
                    return count > 0;
                }
                Err(error) => match error.kind() {
                    ErrorKind::Interrupted => {}
                    ErrorKind::WouldBlock | ErrorKind::TimedOut if waits => {}
                    _ => return false,
                },
            }
        }
    }

    pub fn next_request(&mut self) -> Result<RawRequest, Refusal> {
        let line_end = self.find_line_end()?;
        let line = from_latin1(&self.buffer[..line_end]);
        let mut request = parse_request_line(&line)?;
        self.buffer.drain(..line_end + 2);

        let mut searched = 0;
        let head_end = loop {
            if self.buffer.starts_with(b"\r\n") {
                break None;
            }
            if let Some(end) = find(&self.buffer, b"\r\n\r\n", searched) {
                break Some(end);
            }
            searched = self.buffer.len().saturating_sub(3);
            if !self.fill(false) {
                return Err(Refusal::Closed);
            }
            if self.buffer.len() > HEAD_LIMIT {
                return Err(too_large("max buffer headers"));
            }
        };
        let mut expects_continue = false;
        match head_end {
            None => {
                self.buffer.drain(..2);
            }
            Some(end) => {
                let head = self.buffer[..end].to_vec();
                self.buffer.drain(..end + 4);
                request.headers = parse_headers(&head)?;
                expects_continue = self.apply_policy(&mut request)?;
            }
        }
        let framing = framing(&mut request)?;
        if expects_continue {
            let _ = self.stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        }
        request.body = match framing {
            Framing::Length(length) => self.read_length(length),
            Framing::Chunked => self.read_chunked(),
        };
        Ok(request)
    }

    fn find_line_end(&mut self) -> Result<usize, Refusal> {
        let mut searched = 0;
        loop {
            let too_long = |size: usize| {
                invalid(format!("Request Line is too large ({} > {})", size, REQUEST_LINE_LIMIT))
            };
            if let Some(end) = find(&self.buffer, b"\r\n", searched) {
                return if end > REQUEST_LINE_LIMIT { Err(too_long(end)) } else { Ok(end) };
            }
            if self.buffer.len() > REQUEST_LINE_LIMIT + 2 {
                return Err(too_long(self.buffer.len()));
            }
            searched = self.buffer.len().saturating_sub(1);
            if !self.fill(false) {
                return Err(Refusal::Closed);
            }
        }
    }

    /// Checks the headers that have a meaning for the server, and drops those with an underscore,
    /// which could pass for others. Returns whether the client waits before it sends the body.
    fn apply_policy(&self, request: &mut RawRequest) -> Result<bool, Refusal> {
        let mut expects_continue = false;
        let mut scheme: Option<bool> = None;
        let mut has_host = false;
        let mut has_type = false;
        for (name, value) in &request.headers {
            let is_repeated = match name.as_str() {
                "HOST" => std::mem::replace(&mut has_host, true),
                "CONTENT-TYPE" => std::mem::replace(&mut has_type, true),
                _ => false,
            };
            if is_repeated {
                return Err(invalid_header(name));
            }
            if name == "EXPECT" {
                if value.to_ascii_lowercase() != "100-continue" {
                    return Err(Refusal::Invalid {
                        code: 417,
                        reason: "Expectation Failed",
                        message: format!("Unable to comply with expectation: {}", python_repr(value)),
                    });
                }
                expects_continue |= request.version >= (1, 1);
            }
            let secure = match name.as_str() {
                "X-FORWARDED-PROTOCOL" => "ssl",
                "X-FORWARDED-PROTO" => "https",
                "X-FORWARDED-SSL" => "on",
                _ => continue,
            };
            if self.is_trusted {
                let is_https = value == secure;
                if scheme.map_or(false, |other| other != is_https) {
                    return Err(invalid("Contradictory scheme headers".to_string()));
                }
                scheme = Some(is_https);
            }
        }
        request.is_https = scheme.unwrap_or(false);
        request.headers.retain(|(name, _)| !name.contains('_'));
        Ok(expects_continue)
    }

    fn read_length(&mut self, length: usize) -> Result<Vec<u8>, BodyError> {
        while self.buffer.len() < length {
            if !self.fill(true) {
                self.buffer.clear();
                return Err(BodyError::Short);
            }
        }
        if self.buffer.len() == length {
            return Ok(std::mem::take(&mut self.buffer));
        }
        Ok(self.buffer.drain(..length).collect())
    }

    /// A line of the chunked coding, without its end.
    fn read_line(&mut self) -> Result<Vec<u8>, BodyError> {
        let mut searched = 0;
        loop {
            if let Some(end) = find(&self.buffer, b"\r\n", searched) {
                let line = self.buffer[..end].to_vec();
                self.buffer.drain(..end + 2);
                return Ok(line);
            }
            searched = self.buffer.len().saturating_sub(1);
            if !self.fill(true) {
                return Err(BodyError::Broken);
            }
        }
    }

    fn read_chunked(&mut self) -> Result<Vec<u8>, BodyError> {
        let mut body = Vec::new();
        loop {
            let line = self.read_line()?;
            let mut parts = line.splitn(2, |&byte| byte == b';');
            let mut digits = parts.next().unwrap_or(&[]);
            if let Some(extension) = parts.next() {
                if extension.contains(&b'\r') {
                    return Err(BodyError::Broken);
                }
                while let [rest @ .., b' ' | b'\t'] = digits {
                    digits = rest;
                }
            }
            let digits = from_latin1(digits);
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(BodyError::Broken);
            }
            let size = usize::from_str_radix(&digits, 16).map_err(|_| BodyError::Broken)?;
            if size == 0 {
                break;
            }
            let end = size.checked_add(2).ok_or(BodyError::Broken)?;
            while self.buffer.len() < end {
                if !self.fill(true) {
                    return Err(BodyError::Broken);
                }
            }
            if !self.buffer[size..].starts_with(b"\r\n") {
                return Err(BodyError::Broken);
            }
            body.extend_from_slice(&self.buffer[..size]);
            self.buffer.drain(..end);
        }
        // The trailers are checked as headers are, and then ignored.
        let mut trailers = Vec::new();
        loop {
            let line = self.read_line()?;
            if line.is_empty() {
                break;
            }
            if !trailers.is_empty() {
                trailers.extend_from_slice(b"\r\n");
            }
            trailers.extend_from_slice(&line);
        }
        if !trailers.is_empty() {
            const FORBIDDEN: [&str; 6] =
                ["HOST", "CONTENT-LENGTH", "TRANSFER-ENCODING", "TRAILER", "AUTHORIZATION", "TE"];
            let fields = parse_headers(&trailers).map_err(|_| BodyError::Broken)?;
            if fields.iter().any(|(name, _)| FORBIDDEN.contains(&name.as_str())) {
                return Err(BodyError::Broken);
            }
        }
        Ok(body)
    }
}

fn parse_request_line(line: &str) -> Result<RawRequest, Refusal> {
    let bad_line =
        || invalid(format!("Invalid Request Line 'Invalid HTTP request line: {}'", python_repr(line)));
    let bad_version =
        |shown: String| invalid(format!("Invalid HTTP Version 'Invalid HTTP Version: {}'", shown));
    let bits: Vec<&str> = line.splitn(3, ' ').collect();
    let [method, uri, version] = bits.as_slice() else { return Err(bad_line()) };
    let has_bad_letter = method.bytes().any(|byte| byte.is_ascii_lowercase() || byte == b'#');
    if has_bad_letter || !(3..=20).contains(&method.chars().count()) || !is_token(method) {
        return Err(invalid(format!(
            "Invalid Method 'Invalid HTTP method: {}'",
            python_repr(method)
        )));
    }
    let is_target = match (*uri, *method) {
        ("*", method) => method == "OPTIONS",
        ("", _) => false,
        (_, "CONNECT") => true,
        (uri, _) => uri.starts_with('/') || uri.contains("://"),
    };
    if !is_target {
        return Err(bad_line());
    }
    // A path that starts with two slashes isn't a host.
    let dotted = if uri.starts_with("//") { format!(".{}", uri) } else { uri.to_string() };
    let parts = urls::split(&dotted).ok_or_else(bad_line)?;
    let path = if uri.starts_with("//") { parts.path[1..].to_string() } else { parts.path };
    let numbers = match version.as_bytes() {
        [b'H', b'T', b'T', b'P', b'/', major @ b'0'..=b'9', b'.', minor @ b'0'..=b'9'] => {
            (major - b'0', minor - b'0')
        }
        _ => return Err(bad_version(python_repr(version))),
    };
    if numbers.0 != 1 {
        return Err(bad_version(format!("({}, {})", numbers.0, numbers.1)));
    }
    Ok(RawRequest {
        method: method.to_string(),
        uri: uri.to_string(),
        path,
        query: parts.query,
        version: numbers,
        headers: Vec::new(),
        is_https: false,
        is_closing: false,
        body: Ok(Vec::new()),
    })
}

fn parse_headers(head: &[u8]) -> Result<Vec<(String, String)>, Refusal> {
    let text = from_latin1(head);
    let mut headers = Vec::new();
    let mut lines = text.split("\r\n").peekable();
    while let Some(line) = lines.next() {
        if headers.len() >= FIELD_COUNT_LIMIT {
            return Err(too_large("limit request headers fields"));
        }
        let (name, value) = match line.split_once(':') {
            Some((name, value)) if !name.is_empty() => (name, value),
            _ => return Err(invalid_header(line)),
        };
        if !is_token(name) {
            return Err(invalid_name(name));
        }
        let name = name.to_ascii_uppercase();
        if lines.peek().map_or(false, |next| next.starts_with(' ') || next.starts_with('\t')) {
            return Err(invalid(format!(
                "Obsolete line folding is unacceptable: {}",
                python_repr(&name)
            )));
        }
        let value = crate::text::trim_blanks(value);
        if value.bytes().any(|byte| byte < 0x20 && byte != b'\t' || byte == 0x7f) {
            return Err(invalid_header(&name));
        }
        if line.chars().count() + 2 > FIELD_SIZE_LIMIT {
            return Err(too_large("limit request headers fields size"));
        }
        headers.push((name, value.to_string()));
    }
    Ok(headers)
}

enum Framing {
    Length(usize),
    Chunked,
}

/// How the body is sent, and whether the connection ends after this request.
fn framing(request: &mut RawRequest) -> Result<Framing, Refusal> {
    let mut length: Option<&str> = None;
    let mut is_chunked = false;
    let mut must_close = false;
    let mut connection: Option<String> = None;
    for (name, value) in &request.headers {
        match name.as_str() {
            "CONTENT-LENGTH" => {
                if length.is_some() {
                    return Err(invalid_header(name));
                }
                length = Some(value);
            }
            "TRANSFER-ENCODING" => {
                for coding in value.split(',') {
                    let coding = coding.trim().to_ascii_lowercase();
                    let is_known =
                        ["chunked", "identity", "compress", "deflate", "gzip"].contains(&coding.as_str());
                    if !is_known {
                        return Err(Refusal::Invalid {
                            code: 501,
                            reason: "Bad Request",
                            message: format!("Unsupported transfer coding: {}", python_repr(value)),
                        });
                    }
                    if is_chunked {
                        return Err(invalid_header(name));
                    }
                    is_chunked = coding == "chunked";
                    must_close |= !is_chunked && coding != "identity";
                }
            }
            "CONNECTION" if connection.is_none() => connection = Some(value.to_ascii_lowercase()),
            _ => {}
        }
    }
    request.is_closing = must_close
        || match connection.as_deref() {
            Some("close") => true,
            Some("keep-alive") => false,
            _ => request.version <= (1, 0),
        };
    if is_chunked {
        if request.version < (1, 1) {
            return Err(invalid_header("TRANSFER-ENCODING"));
        }
        if length.is_some() {
            return Err(invalid_header("CONTENT-LENGTH"));
        }
        return Ok(Framing::Chunked);
    }
    let Some(length) = length else { return Ok(Framing::Length(0)) };
    if length.is_empty() || !length.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid_header("CONTENT-LENGTH"));
    }
    length.parse().map(Framing::Length).map_err(|_| invalid_header("CONTENT-LENGTH"))
}
