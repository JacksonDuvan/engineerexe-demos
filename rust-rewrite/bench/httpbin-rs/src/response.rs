//! Werkzeug/Flask `Response` objects and the work Werkzeug does when one is
//! sent (`get_wsgi_headers`, `get_app_iter`).

use crate::pyfmt::PyInt;
use crate::request::Request;
use crate::urls::iri_to_uri;
use crate::werkzeug::{exception_body, redirect_body, status_line, Headers};

/// One piece of a streamed body, written after sleeping `delay` seconds.
#[derive(Clone, Debug)]
pub enum Chunk {
    Data { delay: f64, data: Vec<u8> },
    /// The generator raised after the headers were sent: drop the connection.
    Abort,
}

#[derive(Clone, Debug)]
pub enum Body {
    /// `response = [bytes...]`: a sequence, so Werkzeug can set
    /// Content-Length.
    Seq(Vec<u8>),
    /// A generator.
    Stream(Vec<Chunk>),
}

#[derive(Clone, Debug)]
pub struct Response {
    pub status: PyInt,
    pub headers: Headers,
    pub body: Body,
}

impl Response {
    /// `Response(data, status, headers, mimetype=..., content_type=...)`
    /// with a str/bytes body: headers first, then the Content-Type default,
    /// then Content-Length from set_data.
    pub fn new(data: Option<Vec<u8>>, status: i128, headers: Vec<(&str, &str)>, mimetype: Option<&str>, content_type: Option<&str>) -> Response {
        let mut h = Headers::new();
        for (k, v) in headers {
            h.add(k, v);
        }
        let ct: Option<String> = match content_type {
            Some(c) => Some(c.to_string()),
            None => {
                let mt = match mimetype {
                    Some(m) => Some(m.to_string()),
                    None if !h.contains("content-type") => Some("text/html".to_string()),
                    None => None,
                };
                mt.map(|m| get_content_type(&m))
            }
        };
        if let Some(c) = ct {
            h.set("Content-Type", &c);
        }
        let mut r = Response { status: PyInt::from_i128(status), headers: h, body: Body::Seq(Vec::new()) };
        if let Some(d) = data {
            r.set_data(d);
        }
        r
    }

    /// An empty `Response()` (Flask `make_response()`).
    pub fn empty() -> Response {
        Response::new(None, 200, vec![], None, None)
    }

    pub fn html(data: impl Into<Vec<u8>>, status: i128) -> Response {
        Response::new(Some(data.into()), status, vec![], None, None)
    }

    pub fn set_data(&mut self, data: Vec<u8>) {
        self.headers.set("Content-Length", &data.len().to_string());
        self.body = Body::Seq(data);
    }

    pub fn data(&self) -> Vec<u8> {
        match &self.body {
            Body::Seq(d) => d.clone(),
            Body::Stream(chunks) => chunks
                .iter()
                .flat_map(|c| match c {
                    Chunk::Data { data, .. } => data.clone(),
                    Chunk::Abort => Vec::new(),
                })
                .collect(),
        }
    }

    pub fn set_status(&mut self, code: i128) {
        self.status = PyInt::from_i128(code);
    }

    pub fn set_status_int(&mut self, code: PyInt) {
        self.status = code;
    }

    pub fn exception(code: u16) -> Response {
        Response::new(Some(exception_body(code).into_bytes()), code as i128, vec![("Content-Type", "text/html; charset=utf-8")], None, None)
    }

    pub fn method_not_allowed(allow: &str) -> Response {
        Response::new(
            Some(exception_body(405).into_bytes()),
            405,
            vec![("Content-Type", "text/html; charset=utf-8"), ("Allow", allow)],
            None,
            None,
        )
    }

    /// `werkzeug.utils.redirect` / Flask `redirect`.
    pub fn redirect(location: &str, code: i128) -> Response {
        let mut r = Response::new(Some(redirect_body(location).into_bytes()), code, vec![], Some("text/html"), None);
        r.headers.set("Location", location);
        r
    }

    /// Flask `jsonify`-style body (already serialised, with trailing newline).
    pub fn json(body: String) -> Response {
        Response::new(Some(body.into_bytes()), 200, vec![], Some("application/json"), None)
    }
}

/// `get_content_type(mimetype, "utf-8")`.
pub fn get_content_type(mimetype: &str) -> String {
    if mimetype.starts_with("text/")
        || mimetype == "application/xml"
        || (mimetype.starts_with("application/") && mimetype.ends_with("+xml"))
        || mimetype == "application/ecmascript"
        || mimetype == "application/javascript"
        || mimetype == "application/sql"
        || mimetype == "application/x-javascript"
    {
        if !mimetype.contains("charset") {
            return format!("{}; charset=utf-8", mimetype);
        }
    }
    mimetype.to_string()
}

/// What the WSGI server receives.
pub struct Finalized {
    pub status: String,
    pub status_code: i128,
    pub headers: Vec<(String, String)>,
    pub body: Vec<Chunk>,
}

pub enum Outcome {
    Response(Finalized),
    /// An exception outside Flask's handler (e.g. in get_wsgi_headers):
    /// gunicorn answers with its own 500.
    ServerError,
}

const ENTITY_HEADERS: [&str; 10] = [
    "allow",
    "content-encoding",
    "content-language",
    "content-length",
    "content-location",
    "content-md5",
    "content-range",
    "content-type",
    "expires",
    "last-modified",
];

/// `response(environ, start_response)`.
pub fn finalize(resp: Response, req: &Request) -> Outcome {
    let mut headers = resp.headers.clone();
    let status = resp.status.value;
    let mut location = None;
    let mut content_location = None;
    let mut content_length = None;
    for (k, v) in &headers.0 {
        match k.to_lowercase().as_str() {
            "location" => location = Some(v.clone()),
            "content-location" => content_location = Some(v.clone()),
            "content-length" => content_length = Some(v.clone()),
            _ => {}
        }
    }
    if let Some(l) = location {
        match iri_to_uri(&l) {
            Ok(u) => headers.set("Location", &u),
            Err(_) => return Outcome::ServerError,
        }
    }
    if let Some(l) = content_location {
        match iri_to_uri(&l) {
            Ok(u) => headers.set("Content-Location", &u),
            Err(_) => return Outcome::ServerError,
        }
    }
    if (100..200).contains(&status) || status == 204 {
        headers.remove("Content-Length");
    } else if status == 304 {
        headers.0.retain(|(k, _)| {
            let l = k.to_lowercase();
            !ENTITY_HEADERS.contains(&l.as_str()) || l == "expires" || l == "content-location"
        });
    }
    let is_seq = matches!(resp.body, Body::Seq(_));
    if is_seq && content_length.is_none() && status != 204 && status != 304 && !(100..200).contains(&status) {
        let n = match &resp.body {
            Body::Seq(d) => d.len(),
            _ => 0,
        };
        headers.set("Content-Length", &n.to_string());
    }
    let body = if req.method == "HEAD" || (100..200).contains(&status) || status == 204 || status == 304 {
        Vec::new()
    } else {
        match resp.body {
            Body::Seq(d) => vec![Chunk::Data { delay: 0.0, data: d }],
            Body::Stream(c) => c,
        }
    };
    Outcome::Response(Finalized {
        status: status_line(&resp.status.text, status),
        status_code: status,
        headers: headers.0,
        body,
    })
}

/// gevent.sleep(seconds): negative is no wait, NaN/inf/huge wait forever.
pub async fn gevent_sleep(seconds: f64) {
    if seconds.is_nan() || seconds > 1e12 {
        std::future::pending::<()>().await;
    }
    if seconds > 0.0 {
        tokio::time::sleep(std::time::Duration::from_secs_f64(seconds)).await;
    }
}
