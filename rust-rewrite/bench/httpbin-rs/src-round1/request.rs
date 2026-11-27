//! The request as the app sees it: gunicorn's WSGI environ plus the Werkzeug
//! `Request` properties derived from it.

use crate::pyjson::{self, Json};
use crate::urls::{parse_qsl, quote, uri_to_iri, urlsplit, urlunsplit};
use crate::werkzeug::{parse_cookie, parse_multipart, parse_options_header, MultipartError, Part};

#[derive(Default, Debug, Clone)]
pub struct Request {
    pub method: String,
    /// RAW_URI (latin-1 text of the request-target).
    pub raw_uri: String,
    /// PATH_INFO as a WSGI (latin-1) string.
    pub path_info: String,
    /// The request path before unquoting (gunicorn's req.path).
    pub raw_path: String,
    /// QUERY_STRING as a WSGI (latin-1) string.
    pub query_string: String,
    pub version: (u8, u8),
    /// Header fields as gunicorn kept them: upper-cased names, in order.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub body_chunked: bool,
    /// The chunked body was malformed: reading it raises (an IOError).
    pub body_error: bool,
    /// SCRIPT_NAME (from a trusted SCRIPT_NAME header), WSGI string.
    pub script_name: String,
    pub body_length: usize,
    pub must_close: bool,
    pub expect_continue: bool,
    pub remote_addr: String,
    pub server_name: String,
    pub server_port: String,
    /// wsgi.url_scheme
    pub scheme: String,
}

/// An error the app raises: the Flask 500 page or an HTTPException.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AppError {
    Internal,
    Http(u16),
}

pub type AppResult<T> = Result<T, AppError>;

/// A MultiDict: ordered (key, value) pairs.
pub type MultiDict = Vec<(String, String)>;

/// MultiDict.items(): first value of each key, in first-seen order.
pub fn md_items(md: &MultiDict) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in md {
        if !out.iter().any(|(ok, _)| ok == k) {
            out.push((k.clone(), v.clone()));
        }
    }
    out
}

pub fn md_get<'a>(md: &'a MultiDict, key: &str) -> Option<&'a str> {
    md.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

pub fn md_getlist(md: &MultiDict, key: &str) -> Vec<String> {
    md.iter().filter(|(k, _)| k == key).map(|(_, v)| v.clone()).collect()
}

/// httpbin's CaseInsensitiveDict built from `request.args.items()`:
/// `in` and `[]` ignore case, `.get()` does not.
pub struct CiDict(pub Vec<(String, String)>);

impl CiDict {
    pub fn contains(&self, key: &str) -> bool {
        let k = key.to_lowercase();
        self.0.iter().any(|(ik, _)| ik.to_lowercase() == k)
    }
    pub fn index(&self, key: &str) -> Option<&str> {
        let k = key.to_lowercase();
        self.0.iter().find(|(ik, _)| ik.to_lowercase() == k).map(|(_, v)| v.as_str())
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(ik, _)| ik == key).map(|(_, v)| v.as_str())
    }
}

fn latin1_bytes(s: &str) -> Vec<u8> {
    s.chars().map(|c| c as u32 as u8).collect()
}

/// Werkzeug's `_wsgi_decoding_dance`.
pub fn wsgi_decode(s: &str) -> String {
    String::from_utf8_lossy(&latin1_bytes(s)).into_owned()
}

pub struct FormData {
    pub form: MultiDict,
    pub files: Vec<(String, Vec<u8>, Option<String>)>,
    /// request.data after form parsing.
    pub data: Vec<u8>,
}

impl Request {
    /// gunicorn's environ entries for the headers, in insertion order:
    /// ("HTTP_X_Y" or "CONTENT_TYPE"/"CONTENT_LENGTH", value).
    pub fn merged(&self) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = Vec::new();
        for (name, value) in &self.headers {
            if name == "HOST" {
                // HOST is kept as HTTP_HOST too
            } else if name == "SCRIPT_NAME" {
                // used as SCRIPT_NAME, also kept as HTTP_SCRIPT_NAME
            } else if name == "CONTENT-TYPE" {
                set_env(&mut env, "CONTENT_TYPE", value.clone());
                continue;
            } else if name == "CONTENT-LENGTH" {
                set_env(&mut env, "CONTENT_LENGTH", value.clone());
                continue;
            }
            let key = format!("HTTP_{}", name.replace('-', "_"));
            if let Some(e) = env.iter_mut().find(|(k, _)| *k == key) {
                e.1 = format!("{},{}", e.1, value);
            } else {
                env.push((key, value.clone()));
            }
        }
        env
    }

    /// `request.headers.get(name)`.
    pub fn header(&self, name: &str) -> Option<String> {
        let k = name.to_uppercase().replace('-', "_");
        let key = if k == "CONTENT_TYPE" || k == "CONTENT_LENGTH" { k } else { format!("HTTP_{}", k) };
        self.merged().into_iter().find(|(ek, _)| *ek == key).map(|(_, v)| v)
    }

    /// `dict(request.headers.items())`: (Title-Cased name, value) in environ
    /// order, empty CONTENT_* skipped.
    pub fn header_items(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (k, v) in self.merged() {
            if let Some(rest) = k.strip_prefix("HTTP_") {
                if k == "HTTP_CONTENT_TYPE" || k == "HTTP_CONTENT_LENGTH" {
                    continue;
                }
                out.push((crate::pyfmt::py_title(&rest.replace('_', "-")), v));
            } else if (k == "CONTENT_TYPE" || k == "CONTENT_LENGTH") && !v.is_empty() {
                out.push((crate::pyfmt::py_title(&k.replace('_', "-")), v));
            }
        }
        out
    }

    /// request.script_root
    pub fn script_root(&self) -> String {
        wsgi_decode(&self.script_name).trim_end_matches('/').to_string()
    }

    /// request.path
    pub fn path(&self) -> String {
        format!("/{}", wsgi_decode(&self.path_info).trim_start_matches('/'))
    }

    /// request.args; Err when the query string is not UTF-8 (Python raises
    /// UnicodeDecodeError, a 500).
    pub fn args(&self) -> AppResult<MultiDict> {
        let bytes = latin1_bytes(&self.query_string);
        let text = String::from_utf8(bytes).map_err(|_| AppError::Internal)?;
        Ok(parse_qsl(&text))
    }

    /// request.host
    pub fn host(&self) -> String {
        let host = match self.header("Host") {
            Some(h) => h,
            None => {
                let mut h = self.server_name.clone();
                if h.contains(':') && !h.starts_with('[') {
                    h = format!("[{}]", h);
                }
                format!("{}:{}", h, self.server_port)
            }
        };
        let host = if self.scheme == "http" || self.scheme == "ws" {
            host.strip_suffix(":80").map(|s| s.to_string()).unwrap_or(host)
        } else if self.scheme == "https" || self.scheme == "wss" {
            host.strip_suffix(":443").map(|s| s.to_string()).unwrap_or(host)
        } else {
            host
        };
        if host_is_trusted(&host) {
            host
        } else {
            String::new()
        }
    }

    /// request.url
    pub fn url(&self) -> String {
        let mut url = format!("{}://{}", self.scheme, self.host());
        url.push_str(&quote(self.script_root().trim_end_matches('/'), "!$&'()*+,/:;=@%"));
        url.push('/');
        url.push_str(&quote(self.path().trim_start_matches('/'), "!$&'()*+,/:;=@%"));
        let qs = latin1_bytes(&self.query_string);
        if !qs.is_empty() {
            url.push('?');
            url.push_str(&crate::urls::quote_bytes(&qs, "!$&'()*+,/:;=?@%"));
        }
        uri_to_iri(&url)
    }

    /// url_for(..., _external=True) prefix: scheme://host (lower-cased host
    /// as the URL adapter is bound).
    pub fn url_root_external(&self) -> String {
        format!("{}://{}{}", self.scheme, self.host().to_lowercase(), self.script_root())
    }

    /// request.cookies (pairs in order).
    pub fn cookies(&self) -> Vec<(String, String)> {
        // headers.getlist("Cookie") holds the one merged environ value
        let raw = self.header("Cookie").unwrap_or_default();
        parse_cookie(&raw)
    }

    pub fn content_type(&self) -> Option<String> {
        self.header("Content-Type")
    }

    /// request.mimetype
    pub fn mimetype(&self) -> String {
        let ct = self.content_type().unwrap_or_default();
        parse_options_header(Some(&ct)).0.to_lowercase()
    }

    /// Parse the body as Werkzeug's form parser would, Flask defaults
    /// (MAX_FORM_MEMORY_SIZE 500000, MAX_FORM_PARTS 1000).
    pub fn form_data(&self) -> AppResult<FormData> {
        if self.body_error {
            return Err(AppError::Internal);
        }
        let ct = self.environ_content_type();
        let empty = FormData { form: Vec::new(), files: Vec::new(), data: self.body.clone() };
        if ct.as_deref().map(|c| c.is_empty()).unwrap_or(true) {
            return Ok(empty);
        }
        let (mimetype, options) = parse_options_header(ct.as_deref());
        let mimetype_l = mimetype.to_lowercase();
        if mimetype_l == "multipart/form-data" {
            let boundary = crate::werkzeug::opt(&options, "boundary").unwrap_or("").to_string();
            if boundary.is_empty() || !boundary.is_ascii() {
                // ValueError before the body is read: the stream stays unread
                return Ok(empty);
            }
            match parse_multipart(&self.body, boundary.as_bytes(), 500_000, 1000) {
                Ok(parts) => {
                    let mut form = Vec::new();
                    let mut files = Vec::new();
                    for p in parts {
                        match p {
                            Part::Field(n, v) => form.push((n, v)),
                            Part::File(n, d, ct) => files.push((n, d, ct)),
                        }
                    }
                    Ok(FormData { form, files, data: Vec::new() })
                }
                Err(MultipartError::Value(consumed)) => {
                    // the stream keeps what the parser had not read yet
                    Ok(FormData { form: Vec::new(), files: Vec::new(), data: self.body[consumed.min(self.body.len())..].to_vec() })
                }
                Err(MultipartError::TooLarge) => Err(AppError::Http(413)),
            }
        } else if mimetype_l == "application/x-www-form-urlencoded" {
            match String::from_utf8(self.body.clone()) {
                Ok(text) => Ok(FormData { form: parse_qsl(&text), files: Vec::new(), data: Vec::new() }),
                Err(_) => Ok(FormData { form: Vec::new(), files: Vec::new(), data: Vec::new() }),
            }
        } else {
            Ok(empty)
        }
    }

    /// The CONTENT_TYPE environ value (parse_options_header uses the
    /// case-sensitive mimetype check here: Werkzeug compares the parsed
    /// value as given, see `FormDataParser.parse`).
    fn environ_content_type(&self) -> Option<String> {
        self.header("Content-Type")
    }

    /// request.get_json(silent) as httpbin's get_dict computes `json`.
    pub fn json(&self, data: &[u8]) -> AppResult<Json> {
        match std::str::from_utf8(data) {
            Err(_) => Ok(Json::Null),
            Ok(text) => match pyjson::loads(text) {
                Ok(v) => Ok(v),
                Err(pyjson::LoadError::Value) => Ok(Json::Null),
                Err(pyjson::LoadError::Recursion) => Err(AppError::Internal),
            },
        }
    }

    /// request.url with the scheme replaced (httpbin's get_url).
    pub fn url_with_scheme(&self, scheme: &str) -> String {
        let url = self.url();
        match urlsplit(&url) {
            Ok(p) => {
                // urlparse/urlunparse: params split off and rejoined
                urlunsplit(scheme, &p.netloc, &p.path, &p.query, &p.fragment)
            }
            Err(_) => url,
        }
    }
}

fn set_env(env: &mut Vec<(String, String)>, key: &str, value: String) {
    if let Some(e) = env.iter_mut().find(|(k, _)| k == key) {
        e.1 = value;
    } else {
        env.push((key.to_string(), value));
    }
}

/// `host_is_trusted(host, None)`: the characters of host[:port].
pub fn host_is_trusted(host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    let re = regex::Regex::new(r"(?i)^([a-z0-9.\-]+|\[[a-f0-9]*:[a-f0-9.:]+\])(?::([1-9][0-9]{0,4}))?$").unwrap();
    match re.captures(host) {
        None => false,
        Some(c) => match c.get(2) {
            Some(p) => {
                let v: u32 = p.as_str().parse().unwrap();
                (1..=65535).contains(&v)
            }
            None => true,
        },
    }
}
