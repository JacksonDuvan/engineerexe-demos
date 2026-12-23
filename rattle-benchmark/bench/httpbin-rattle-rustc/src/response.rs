//! What a view answers.

use crate::json::Json;
use crate::text::{Integer, escape_html};
use std::io;

/// A failure that turns into one of the framework's error pages.
#[derive(Clone, Copy, Debug)]
pub struct HttpError(pub u16);

/// An exception in the original's code.
pub const INTERNAL: HttpError = HttpError(500);

pub type Reply = Result<Response, HttpError>;

/// Where a body goes that is written piece by piece.
pub trait Sink {
    fn write(&mut self, piece: &[u8]) -> io::Result<()>;
}

pub enum Body {
    Full(Vec<u8>),
    Stream(Box<dyn FnOnce(&mut dyn Sink) -> io::Result<()> + Send>),
}

#[derive(Clone)]
pub struct Headers(pub Vec<(String, String)>);

impl Headers {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    pub fn add(&mut self, name: &str, value: &str) {
        self.0.push((name.to_string(), value.to_string()));
    }

    /// Replaces the first header of this name, and drops the others.
    pub fn set(&mut self, name: &str, value: &str) {
        let mut is_set = false;
        self.0.retain_mut(|field| {
            if !field.0.eq_ignore_ascii_case(name) {
                return true;
            }
            let is_first = !is_set;
            if is_first {
                *field = (name.to_string(), value.to_string());
                is_set = true;
            }
            is_first
        });
        if !is_set {
            self.add(name, value);
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.0.retain(|(key, _)| !key.eq_ignore_ascii_case(name));
    }
}

pub struct Response {
    pub code: i64,
    /// The code as it was given, which may not fit in `code`.
    pub code_text: String,
    pub headers: Headers,
    pub body: Body,
}

pub const HTML: &str = "text/html; charset=utf-8";
pub const PLAIN: &str = "text/plain; charset=utf-8";

impl Response {
    /// A response without a body. Its length is only added at the end, after the other headers.
    pub fn empty() -> Response {
        Response {
            code: 200,
            code_text: "200".to_string(),
            headers: Headers(vec![("Content-Type".to_string(), HTML.to_string())]),
            body: Body::Full(Vec::new()),
        }
    }

    pub fn new(code: i64, content_type: &str, body: Vec<u8>) -> Response {
        let mut response = Response::empty().with_code(code);
        response.headers.set("Content-Type", content_type);
        response.set_body(body);
        response
    }

    pub fn html(text: &str) -> Response {
        Response::new(200, HTML, text.as_bytes().to_vec())
    }

    pub fn json(value: &Json) -> Response {
        let mut body = value.pretty();
        body.push(b'\n');
        Response::new(200, "application/json", body)
    }

    pub fn stream(
        headers: Vec<(&str, String)>,
        body: Box<dyn FnOnce(&mut dyn Sink) -> io::Result<()> + Send>,
    ) -> Response {
        let headers = headers.into_iter().map(|(name, value)| (name.to_string(), value)).collect();
        Response { headers: Headers(headers), body: Body::Stream(body), ..Response::empty() }
    }

    pub fn redirect(code: i64, location: &str) -> Response {
        let shown = escape_html(location);
        let page = format!(
            "<!doctype html>\n<html lang=en>\n<title>Redirecting...</title>\n<h1>Redirecting...</h1>\n\
             <p>You should be redirected automatically to the target URL: \
             <a href=\"{}\">{}</a>. If not, click the link.\n",
            shown, shown
        );
        Response::html(&page).with_code(code).with_header("Location", location)
    }

    pub fn with_code(mut self, code: i64) -> Response {
        self.code = code;
        self.code_text = code.to_string();
        self
    }

    pub fn with_integer_code(self, code: &Integer) -> Response {
        let mut response = self.with_code(code.clamped());
        response.code_text = code.to_string();
        response
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Response {
        self.headers.set(name, value);
        self
    }

    pub fn set_body(&mut self, body: Vec<u8>) {
        self.headers.set("Content-Length", &body.len().to_string());
        self.body = Body::Full(body);
    }

    pub fn full_body(&self) -> &[u8] {
        match &self.body {
            Body::Full(body) => body,
            Body::Stream(_) => &[],
        }
    }
}

/// The page of one of Werkzeug's exceptions.
pub fn error_page(error: HttpError, allow: Option<&str>) -> Response {
    let (name, description) = match error.0 {
        400 => (
            "Bad Request",
            "The browser (or proxy) sent a request that this server could not understand.",
        ),
        404 => (
            "Not Found",
            "The requested URL was not found on the server. If you entered the URL manually please check \
             your spelling and try again.",
        ),
        405 => ("Method Not Allowed", "The method is not allowed for the requested URL."),
        413 => ("Request Entity Too Large", "The data value transmitted exceeds the capacity limit."),
        416 => (
            "Requested Range Not Satisfiable",
            "The server cannot provide the requested range.",
        ),
        _ => (
            "Internal Server Error",
            "The server encountered an internal error and was unable to complete your request. Either the \
             server is overloaded or there is an error in the application.",
        ),
    };
    let page = format!(
        "<!doctype html>\n<html lang=en>\n<title>{} {}</title>\n<h1>{}</h1>\n<p>{}</p>\n",
        error.0, name, name, description
    );
    let mut response = Response::empty().with_code(error.0 as i64);
    if let Some(methods) = allow {
        response.headers.add("Allow", methods);
    }
    response.set_body(page.into_bytes());
    response
}

/// Werkzeug's names for status codes.
pub fn status_name(code: i64) -> Option<&'static str> {
    Some(match code {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        306 => "Switch Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Request Entity Too Large",
        414 => "Request URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Requested Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        449 => "Retry With",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Failed",
        _ => return None,
    })
}
