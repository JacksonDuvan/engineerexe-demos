//! A request as the views see it.

use crate::cookies::parse_cookies;
use crate::forms::{Form, MultiMap, parse_dict_header, parse_multipart, parse_options, parse_query};
use crate::json::{self, Json, ParseError};
use crate::response::{HttpError, INTERNAL};
use crate::text::{base64_decode, base64_encode, partition, quote, title_case, to_latin1, trim_blanks, unquote_bytes};
use crate::urls::{shown_path, shown_query};
use crate::wire::{BodyError, RawRequest};
use std::cell::OnceCell;

/// Headers that proxies add. They are hidden unless the query has `show_env`.
const PROXY_HEADERS: [&str; 15] = [
    "X-Varnish",
    "X-Request-Start",
    "X-Heroku-Queue-Depth",
    "X-Real-Ip",
    "X-Forwarded-Proto",
    "X-Forwarded-Protocol",
    "X-Forwarded-Ssl",
    "X-Heroku-Queue-Wait-Time",
    "X-Forwarded-For",
    "X-Heroku-Dynos-In-Use",
    "X-Forwarded-Port",
    "X-Request-Id",
    "Via",
    "Total-Route-Time",
    "Connect-Time",
];

pub struct Request {
    pub method: String,
    pub raw_uri: String,
    pub version: (u8, u8),
    /// The decoded path, with one slash at its start.
    pub path: String,
    pub query: Vec<u8>,
    pub headers: Vec<(String, String)>,
    /// The host with its port, or nothing if it isn't valid.
    pub host: String,
    pub scheme: &'static str,
    pub peer: String,
    body: Result<Vec<u8>, BodyError>,
    args: OnceCell<Option<MultiMap>>,
    form: OnceCell<Result<ParsedForm, HttpError>>,
}

struct ParsedForm {
    fields: MultiMap,
    files: Form,
    /// Where the part of the body starts that the form didn't use.
    used: usize,
}

/// `Authorization`: a scheme with either parameters or a token.
pub struct Credentials {
    pub scheme: String,
    parameters: Vec<(String, Option<String>)>,
}

impl Credentials {
    /// A parameter's value. The outer option is whether it is there at all.
    pub fn get(&self, name: &str) -> Option<Option<&str>> {
        self.parameters.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_deref())
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.get(name).flatten()
    }
}

impl Request {
    pub fn new(raw: RawRequest, peer: String, server: &str) -> Request {
        let mut headers: Vec<(String, String)> = Vec::with_capacity(raw.headers.len());
        for (name, value) in raw.headers {
            match headers.iter_mut().find(|(known, _)| *known == name) {
                Some((_, known)) => {
                    known.push(',');
                    known.push_str(&value);
                }
                None => headers.push((name, value)),
            }
        }
        headers.retain(|(name, value)| {
            !value.is_empty() || name != "CONTENT-TYPE" && name != "CONTENT-LENGTH"
        });
        for (name, _) in headers.iter_mut() {
            *name = title_case(name);
        }
        let mut path_bytes = Vec::new();
        to_latin1(&raw.path, &mut path_bytes);
        let path = String::from_utf8_lossy(&unquote_bytes(&path_bytes)).to_string();
        let mut query = Vec::new();
        to_latin1(&raw.query, &mut query);
        let scheme = if raw.is_https { "https" } else { "http" };
        let host = headers.iter().find(|(name, _)| name == "Host").map_or(server, |(_, host)| host);
        Request {
            host: valid_host(host, scheme),
            method: raw.method,
            raw_uri: raw.uri,
            version: raw.version,
            path: format!("/{}", path.trim_start_matches('/')),
            query,
            headers,
            scheme,
            peer,
            body: raw.body,
            args: OnceCell::new(),
            form: OnceCell::new(),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn is_chunked(&self) -> bool {
        self.header("Transfer-Encoding").map_or(false, |coding| coding.eq_ignore_ascii_case("chunked"))
    }

    /// The query's fields. A query that isn't UTF-8 is an exception.
    pub fn args(&self) -> Result<&MultiMap, HttpError> {
        self.args
            .get_or_init(|| {
                let query = std::str::from_utf8(&self.query).ok()?;
                Some(MultiMap::new(parse_query(query)))
            })
            .as_ref()
            .ok_or(INTERNAL)
    }

    fn body(&self) -> Result<&[u8], HttpError> {
        match &self.body {
            Ok(body) => Ok(body),
            Err(BodyError::Short) => Err(HttpError(400)),
            Err(BodyError::Broken) => Err(INTERNAL),
        }
    }

    pub fn media_type(&self) -> String {
        parse_options(self.header("Content-Type").unwrap_or("")).0.to_lowercase()
    }

    fn parsed_form(&self) -> Result<&ParsedForm, HttpError> {
        self.form.get_or_init(|| self.parse_form()).as_ref().map_err(|error| *error)
    }

    fn parse_form(&self) -> Result<ParsedForm, HttpError> {
        let mut parsed = ParsedForm { fields: MultiMap::default(), files: Form::default(), used: 0 };
        let Some(content_type) = self.header("Content-Type") else { return Ok(parsed) };
        let (media_type, options) = parse_options(content_type);
        match media_type.to_lowercase().as_str() {
            "application/x-www-form-urlencoded" => {
                let body = self.body()?;
                parsed.used = body.len();
                if let Ok(text) = std::str::from_utf8(body) {
                    parsed.fields = MultiMap::new(parse_query(text));
                }
            }
            "multipart/form-data" => {
                let boundary = options.get("boundary").map_or("", |boundary| boundary.as_str());
                if !boundary.is_empty() && boundary.is_ascii() {
                    let (mut form, used) = parse_multipart(self.body()?, boundary)?;
                    parsed.fields = MultiMap::new(std::mem::take(&mut form.fields));
                    parsed.files = form;
                    parsed.used = used;
                }
            }
            _ => {}
        }
        Ok(parsed)
    }

    pub fn form(&self) -> Result<&MultiMap, HttpError> {
        Ok(&self.parsed_form()?.fields)
    }

    /// The body, unless it was read as a form.
    pub fn data(&self) -> Result<&[u8], HttpError> {
        let used = self.parsed_form()?.used;
        Ok(&self.body()?[used..])
    }

    /// The whole body, as the views that don't look at forms get it.
    pub fn whole_body(&self) -> Result<&[u8], HttpError> {
        self.body()
    }

    /// Uploaded files as text, or as a `data:` URL if they aren't UTF-8.
    fn files(&self) -> Result<Json, HttpError> {
        let mut files: Vec<(Vec<u8>, Json)> = Vec::new();
        for file in &self.parsed_form()?.files.files {
            let content_type = match file.content_type.as_deref() {
                None | Some("") => "application/octet-stream",
                Some(content_type) => content_type,
            };
            let value = Json::Text(printable(&file.content, content_type));
            match files.iter_mut().find(|(name, _)| name == file.name.as_bytes()) {
                None => files.push((file.name.as_bytes().to_vec(), value)),
                Some((_, known)) => {
                    *known = match std::mem::replace(known, Json::Null) {
                        // An empty file is taken for none.
                        Json::Text(text) if text.is_empty() => value,
                        Json::List(mut values) => {
                            values.push(value);
                            Json::List(values)
                        }
                        other => Json::List(vec![other, value]),
                    };
                }
            }
        }
        Ok(Json::Object(files))
    }

    pub fn cookies(&self) -> Result<Vec<(String, String)>, HttpError> {
        let mut bytes = Vec::new();
        to_latin1(self.header("Cookie").unwrap_or(""), &mut bytes);
        let header = std::str::from_utf8(&bytes).map_err(|_| INTERNAL)?;
        Ok(parse_cookies(header))
    }

    pub fn credentials(&self) -> Result<Option<Credentials>, HttpError> {
        let header = self.header("Authorization").unwrap_or("");
        if header.is_empty() {
            return Ok(None);
        }
        let (scheme, _, rest) = partition(header, ' ');
        let scheme = scheme.to_lowercase();
        let rest = trim_blanks(rest);
        if scheme == "basic" {
            if !rest.is_ascii() {
                return Err(INTERNAL);
            }
            let decoded = base64_decode(rest.as_bytes(), true).unwrap_or(vec![0xff]);
            let Ok(account) = std::str::from_utf8(&decoded) else { return Ok(None) };
            let (user, _, password) = partition(account, ':');
            let parameters = [("username", user), ("password", password)]
                .iter()
                .map(|(key, value)| (key.to_string(), Some(value.to_string())))
                .collect();
            return Ok(Some(Credentials { scheme, parameters }));
        }
        let has_parameters = rest.trim_end_matches('=').contains('=');
        let parameters = if has_parameters { parse_dict_header(rest) } else { Vec::new() };
        Ok(Some(Credentials { scheme, parameters }))
    }

    fn shown_url(&self) -> String {
        let path = quote(self.path.trim_start_matches('/').as_bytes(), "!$&'()*+,/:;=@%");
        let mut url = format!("{}/{}", self.host.to_lowercase(), shown_path(&path));
        if !self.query.is_empty() {
            url.push('?');
            url.push_str(&shown_query(&quote(&self.query, "!$&'()*+,/:;=?@%")));
        }
        url
    }

    /// The scheme that a proxy says the client used.
    fn forwarded_scheme(&self) -> Option<&str> {
        let named = match self.header("X-Forwarded-Proto") {
            None | Some("") => self.header("X-Forwarded-Protocol"),
            named => named,
        };
        let is_ssl = named.is_none() && self.header("X-Forwarded-Ssl") == Some("on");
        if is_ssl { Some("https") } else { named }
    }

    fn url(&self) -> String {
        match self.forwarded_scheme().unwrap_or(self.scheme) {
            "" => format!("//{}", self.shown_url()),
            scheme => format!("{}://{}", scheme, self.shown_url()),
        }
    }

    /// Whether cookies should be marked `Secure`.
    pub fn is_secure(&self) -> bool {
        let scheme = match self.forwarded_scheme() {
            Some("") if self.header("X-Forwarded-Ssl") == Some("on") => "https",
            None | Some("") => self.scheme,
            Some(scheme) => scheme,
        };
        scheme == "https"
    }

    /// The host of a cookie: without the port, in lower case.
    pub fn cookie_host(&self) -> String {
        let host = self.host.to_lowercase();
        let end = match host.strip_prefix('[') {
            Some(address) => return address.split(']').next().unwrap_or("").to_string(),
            None => host.find(':').unwrap_or(host.len()),
        };
        host[..end].to_string()
    }

    pub fn origin(&self) -> &str {
        self.header("X-Forwarded-For").unwrap_or(&self.peer)
    }

    /// The headers without those of proxies, unless the query asks for them.
    pub fn visible_headers(&self) -> Result<Vec<(&str, &str)>, HttpError> {
        let shows_all = !self.args()?.get_all("show_env").is_empty();
        Ok(self
            .headers
            .iter()
            .filter(|(name, _)| shows_all || !PROXY_HEADERS.contains(&name.as_str()))
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect())
    }

    /// httpbin's `get_dict`: the named facts about the request.
    pub fn describe(&self, keys: &[&'static str]) -> Result<Vec<(&'static str, Json)>, HttpError> {
        // The original reads the body in any case, so that an oversized form always fails.
        let data = self.data()?;
        let mut facts = Vec::with_capacity(keys.len() + 2);
        for &key in keys {
            let value = match key {
                "url" => json::text(&self.url()),
                "args" => json::grouped(&self.args()?.groups),
                "form" => json::grouped(&self.form()?.groups),
                "data" => Json::Text(printable(data, "application/octet-stream")),
                "origin" => json::text(self.origin()),
                "headers" => json::object(
                    self.visible_headers()?
                        .into_iter()
                        .map(|(name, value)| (name, json::text(value)))
                        .collect(),
                ),
                "files" => self.files()?,
                "method" => json::text(&self.method),
                "json" => match std::str::from_utf8(data).map(json::parse) {
                    Ok(Ok(value)) => value,
                    Ok(Err(ParseError::TooDeep)) => return Err(INTERNAL),
                    _ => Json::Null,
                },
                _ => Json::Null,
            };
            facts.push((key, value));
        }
        Ok(facts)
    }
}

fn printable(content: &[u8], content_type: &str) -> Vec<u8> {
    if std::str::from_utf8(content).is_ok() {
        return content.to_vec();
    }
    format!("data:{};base64,{}", content_type, base64_encode(content)).into_bytes()
}

/// `get_host`: the host without the scheme's own port, or nothing if it can't be one.
fn valid_host(host: &str, scheme: &str) -> String {
    let own_port = if scheme == "https" { ":443" } else { ":80" };
    let host = host.strip_suffix(own_port).unwrap_or(host);
    let (name, port) = match host.rfind(']') {
        Some(end) => host.split_at(end + 1),
        None => host.split_at(host.find(':').unwrap_or(host.len())),
    };
    let is_name = match name.strip_prefix('[').and_then(|inner| inner.strip_suffix(']')) {
        Some(inner) => {
            let (before, has_colon, after) = partition(inner, ':');
            has_colon
                && !after.is_empty()
                && before.bytes().all(|byte| byte.is_ascii_hexdigit())
                && after.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.')
        }
        None => {
            !name.is_empty()
                && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
        }
    };
    let is_port = match port.strip_prefix(':') {
        None => port.is_empty(),
        Some(digits) => {
            !digits.starts_with('0')
                && digits.bytes().all(|byte| byte.is_ascii_digit())
                && digits.parse::<u16>().is_ok()
        }
    };
    if is_name && is_port { host.to_string() } else { String::new() }
}
