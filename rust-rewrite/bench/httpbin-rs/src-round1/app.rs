//! The Flask application: routing (Werkzeug's matcher as httpbin's URL map
//! uses it), before/after request hooks and every view in httpbin/core.py.

use std::sync::{Mutex, OnceLock};

use crate::helpers::*;
use crate::mt::PyRandom;
use crate::pyfmt::{format_g, py_float, py_int, py_round, PyInt};
use crate::pyjson::{self, Json};
use crate::request::{md_get, md_items, AppError, AppResult, CiDict, MultiDict, Request};
use crate::response::{finalize, get_content_type, Body, Chunk, Outcome, Response};
use crate::statics;
use crate::werkzeug::{dump_cookie, http_date, now_unix, CookieAttrs};

static GLOBAL_RANDOM: OnceLock<Mutex<PyRandom>> = OnceLock::new();

pub fn with_global_random<T>(f: impl FnOnce(&mut PyRandom) -> T) -> T {
    let m = GLOBAL_RANDOM.get_or_init(|| Mutex::new(PyRandom::from_os()));
    let mut g = m.lock().unwrap();
    f(&mut g)
}

static ALLOWED_REDIRECT_DOMAINS: OnceLock<Vec<String>> = OnceLock::new();

fn allowed_redirect_domains() -> &'static Vec<String> {
    ALLOWED_REDIRECT_DOMAINS.get_or_init(|| parse_allowed_domains(std::env::var("ALLOWED_REDIRECT_DOMAINS").ok().as_deref()))
}

// ---------------------------------------------------------------- routing

const GHO: &[&str] = &["GET", "HEAD", "OPTIONS"];
const BODY_ECHO: &[&str] = &["GET", "POST", "PUT", "DELETE", "PATCH", "TRACE", "QUERY", "HEAD", "OPTIONS"];
const AUTH: &[&str] = &["GET", "POST", "PUT", "DELETE", "PATCH", "TRACE", "HEAD", "OPTIONS"];

// Allow header orders, as the original's sets iterate (see PORT_NOTES.md).
const ALLOW_GHO: &str = "HEAD, OPTIONS, GET";
const ALLOW_BODY_ECHO: &str = "HEAD, QUERY, POST, GET, TRACE, PATCH, PUT, OPTIONS, DELETE";
const ALLOW_AUTH: &str = "HEAD, POST, GET, TRACE, PATCH, PUT, OPTIONS, DELETE";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ep {
    Static,
    FlasggerStatic,
    ApiDocs,
    OAuthRedirect,
    ApiDocsIndex,
    Spec,
    Legacy,
    Html,
    Robots,
    Deny,
    Ip,
    Uuid,
    Headers,
    UserAgent,
    Get,
    DumpRequest,
    Anything,
    Post,
    Put,
    Patch,
    Delete,
    Gzip,
    Deflate,
    Brotli,
    Zstd,
    RedirectN,
    RedirectTo,
    RelativeRedirect,
    AbsoluteRedirect,
    Stream,
    Status,
    ResponseHeaders,
    Cookies,
    FormsPost,
    SetCookie,
    SetCookies,
    DeleteCookies,
    BasicAuth,
    HiddenBasicAuth,
    Bearer,
    DigestAuth,
    Delay,
    Drip,
    Base64,
    Cache,
    Etag,
    CacheControl,
    Encoding,
    Bytes,
    StreamBytes,
    Range,
    LinkPage,
    Links,
    Image,
    ImagePng,
    ImageJpeg,
    ImageWebp,
    ImageSvg,
    Xml,
    Json,
}

#[derive(Clone, Copy)]
enum Seg {
    Lit(&'static str),
    Str,
    Int,
    /// A path converter: the rest of the path.
    Path,
}

struct Rule {
    segs: &'static [Seg],
    ep: Ep,
    methods: &'static [&'static str],
    allow: &'static str,
}

use Seg::*;

const RULES: &[Rule] = &[
    Rule { segs: &[Lit("static"), Path], ep: Ep::Static, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("flasgger_static"), Path], ep: Ep::FlasggerStatic, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("")], ep: Ep::ApiDocs, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("oauth2-redirect.html")], ep: Ep::OAuthRedirect, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("apidocs"), Lit("index.html")], ep: Ep::ApiDocsIndex, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("spec.json")], ep: Ep::Spec, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("legacy")], ep: Ep::Legacy, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("html")], ep: Ep::Html, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("robots.txt")], ep: Ep::Robots, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("deny")], ep: Ep::Deny, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("ip")], ep: Ep::Ip, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("uuid")], ep: Ep::Uuid, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("headers")], ep: Ep::Headers, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("user-agent")], ep: Ep::UserAgent, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("get")], ep: Ep::Get, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("dump"), Lit("request")], ep: Ep::DumpRequest, methods: BODY_ECHO, allow: ALLOW_BODY_ECHO },
    Rule { segs: &[Lit("anything"), Path], ep: Ep::Anything, methods: BODY_ECHO, allow: ALLOW_BODY_ECHO },
    Rule { segs: &[Lit("anything")], ep: Ep::Anything, methods: BODY_ECHO, allow: ALLOW_BODY_ECHO },
    Rule { segs: &[Lit("post")], ep: Ep::Post, methods: &["POST", "OPTIONS"], allow: "OPTIONS, POST" },
    Rule { segs: &[Lit("put")], ep: Ep::Put, methods: &["PUT", "OPTIONS"], allow: "OPTIONS, PUT" },
    Rule { segs: &[Lit("patch")], ep: Ep::Patch, methods: &["PATCH", "OPTIONS"], allow: "PATCH, OPTIONS" },
    Rule { segs: &[Lit("delete")], ep: Ep::Delete, methods: &["DELETE", "OPTIONS"], allow: "OPTIONS, DELETE" },
    Rule { segs: &[Lit("gzip")], ep: Ep::Gzip, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("deflate")], ep: Ep::Deflate, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("brotli")], ep: Ep::Brotli, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("zstd")], ep: Ep::Zstd, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("redirect"), Int], ep: Ep::RedirectN, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("redirect-to")], ep: Ep::RedirectTo, methods: AUTH, allow: ALLOW_AUTH },
    Rule { segs: &[Lit("relative-redirect"), Int], ep: Ep::RelativeRedirect, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("absolute-redirect"), Int], ep: Ep::AbsoluteRedirect, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("stream"), Int], ep: Ep::Stream, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("status"), Str, Path], ep: Ep::Status, methods: AUTH, allow: ALLOW_AUTH },
    Rule { segs: &[Lit("status"), Str], ep: Ep::Status, methods: AUTH, allow: ALLOW_AUTH },
    Rule { segs: &[Lit("response-headers")], ep: Ep::ResponseHeaders, methods: &["GET", "POST", "HEAD", "OPTIONS"], allow: "HEAD, POST, GET, OPTIONS" },
    Rule { segs: &[Lit("cookies")], ep: Ep::Cookies, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("forms"), Lit("post")], ep: Ep::FormsPost, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("cookies"), Lit("set"), Str, Str], ep: Ep::SetCookie, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("cookies"), Lit("set")], ep: Ep::SetCookies, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("cookies"), Lit("delete")], ep: Ep::DeleteCookies, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("basic-auth"), Str, Str], ep: Ep::BasicAuth, methods: AUTH, allow: ALLOW_AUTH },
    Rule { segs: &[Lit("hidden-basic-auth"), Str, Str], ep: Ep::HiddenBasicAuth, methods: AUTH, allow: ALLOW_AUTH },
    Rule { segs: &[Lit("bearer")], ep: Ep::Bearer, methods: AUTH, allow: ALLOW_AUTH },
    Rule { segs: &[Lit("digest-auth"), Str, Str, Str], ep: Ep::DigestAuth, methods: AUTH, allow: ALLOW_AUTH },
    Rule { segs: &[Lit("digest-auth"), Str, Str, Str, Str], ep: Ep::DigestAuth, methods: AUTH, allow: ALLOW_AUTH },
    Rule { segs: &[Lit("digest-auth"), Str, Str, Str, Str, Str], ep: Ep::DigestAuth, methods: AUTH, allow: ALLOW_AUTH },
    Rule { segs: &[Lit("delay"), Str], ep: Ep::Delay, methods: BODY_ECHO, allow: ALLOW_BODY_ECHO },
    Rule { segs: &[Lit("drip")], ep: Ep::Drip, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("base64"), Str], ep: Ep::Base64, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("cache")], ep: Ep::Cache, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("etag"), Str], ep: Ep::Etag, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("cache"), Int], ep: Ep::CacheControl, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("encoding"), Lit("utf8")], ep: Ep::Encoding, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("bytes"), Int], ep: Ep::Bytes, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("stream-bytes"), Int], ep: Ep::StreamBytes, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("range"), Int], ep: Ep::Range, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("links"), Int, Int], ep: Ep::LinkPage, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("links"), Int], ep: Ep::Links, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("image")], ep: Ep::Image, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("image"), Lit("png")], ep: Ep::ImagePng, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("image"), Lit("jpeg")], ep: Ep::ImageJpeg, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("image"), Lit("webp")], ep: Ep::ImageWebp, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("image"), Lit("svg")], ep: Ep::ImageSvg, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("xml")], ep: Ep::Xml, methods: GHO, allow: ALLOW_GHO },
    Rule { segs: &[Lit("json")], ep: Ep::Json, methods: GHO, allow: ALLOW_GHO },
];

/// Match `path` (starting with "/") against a rule; returns the values.
fn match_rule(rule: &Rule, path: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = path[1..].split('/').collect();
    let mut values = Vec::new();
    let mut i = 0;
    for (k, seg) in rule.segs.iter().enumerate() {
        match seg {
            Lit(s) => {
                if parts.get(i) != Some(s) {
                    return None;
                }
                i += 1;
            }
            Str => {
                let p = parts.get(i)?;
                if p.is_empty() {
                    return None;
                }
                values.push(p.to_string());
                i += 1;
            }
            Int => {
                let p = parts.get(i)?;
                if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || p.len() > 4300 {
                    return None;
                }
                values.push(p.to_string());
                i += 1;
            }
            Path => {
                debug_assert!(k == rule.segs.len() - 1);
                if i >= parts.len() {
                    return None;
                }
                let rest = parts[i..].join("/");
                // [^/].*?\Z where "." does not match a newline
                if rest.is_empty() || rest.starts_with('/') || rest.chars().skip(1).any(|c| c == '\n') {
                    return None;
                }
                values.push(rest);
                return Some(values);
            }
        }
    }
    if i == parts.len() {
        Some(values)
    } else {
        None
    }
}

enum Routed {
    Found(&'static Rule, Vec<String>),
    NotFound,
    MethodNotAllowed(&'static str),
    Redirect(String),
}

fn find_rule(path: &str) -> Option<(&'static Rule, Vec<String>)> {
    for rule in RULES {
        if let Some(v) = match_rule(rule, path) {
            return Some((rule, v));
        }
    }
    None
}

fn route(req: &Request, method: &str) -> Routed {
    let path = req.path();
    let script = crate::request::wsgi_decode(&req.script_name);
    let redirect_url = |new_path: &str| {
        let qs = crate::request::wsgi_decode(&req.query_string);
        let host = req.host().to_lowercase();
        let p = format!("{}/{}", script.trim_matches('/'), new_path.trim_start_matches('/'));
        crate::urls::urlunsplit(&req.scheme, &host, &p, &qs, "")
    };
    if req.path_info.is_empty() {
        // MapAdapter.match with an empty path_info: a slash is required
        return Routed::Redirect(redirect_url("/"));
    }
    let mut have_match_for: Option<&'static str> = None;
    if let Some((rule, values)) = find_rule(&path) {
        if rule.methods.contains(&method) {
            return Routed::Found(rule, values);
        }
        have_match_for = Some(rule.allow);
    }
    // merge_slashes
    let re = regex::Regex::new("/{2,}").unwrap();
    let merged = re.replace_all(&path, "/").to_string();
    if let Some((rule, _)) = find_rule(&merged) {
        if rule.methods.contains(&method) {
            if merged == path {
                // cannot happen: the first match would have succeeded
                return Routed::NotFound;
            }
            let new_path = crate::urls::quote(&merged, "!$&'()*+,/:;=@");
            return Routed::Redirect(redirect_url(&new_path));
        }
        if have_match_for.is_none() {
            have_match_for = Some(rule.allow);
        }
    }
    match have_match_for {
        Some(a) => Routed::MethodNotAllowed(a),
        None => Routed::NotFound,
    }
}

// ---------------------------------------------------------------- pipeline

pub async fn run(req: &Request) -> Outcome {
    let resp = full_dispatch(req).await;
    let resp = after_request(req, resp);
    finalize(resp, req)
}

fn error_page(e: AppError) -> Response {
    match e {
        AppError::Internal => Response::exception(500),
        AppError::Http(c) => Response::exception(c),
    }
}

async fn full_dispatch(req: &Request) -> Response {
    // before_request: chunked requests are fine under gunicorn
    if req.path() == "/dump/request" {
        return match request_dump(req) {
            Ok(d) => Response::new(Some(d), 200, vec![], None, Some("text/plain; charset=utf-8")),
            Err(e) => error_page(e),
        };
    }
    match route(req, &req.method) {
        Routed::NotFound => Response::exception(404),
        Routed::MethodNotAllowed(allow) => Response::method_not_allowed(allow),
        Routed::Redirect(url) => Response::redirect(&url, 308),
        Routed::Found(rule, values) => {
            if req.method == "OPTIONS" && rule.ep != Ep::DumpRequest {
                let mut r = Response::empty();
                r.headers.set("Allow", rule.allow);
                return r;
            }
            match dispatch(req, rule.ep, &values).await {
                // Werkzeug refuses header values with CR or LF when they are
                // set (a ValueError, so a 500)
                Ok(r) if r.headers.0.iter().any(|(_, v)| v.contains('\r') || v.contains('\n')) => error_page(AppError::Internal),
                Ok(r) => r,
                Err(e) => error_page(e),
            }
        }
    }
}

fn after_request(req: &Request, mut r: Response) -> Response {
    // set_cors_headers (registered last, runs first)
    let origin = req.header("Origin").unwrap_or_else(|| "*".into());
    r.headers.set("Access-Control-Allow-Origin", &origin);
    r.headers.set("Access-Control-Allow-Credentials", "true");
    r.headers.set("Access-Control-Expose-Headers", "WWW-Authenticate");
    if req.method == "OPTIONS" {
        r.headers.set("Access-Control-Allow-Methods", "GET, POST, PUT, DELETE, PATCH, OPTIONS");
        r.headers.set("Access-Control-Max-Age", "3600");
        if let Some(h) = req.header("Access-Control-Request-Headers") {
            r.headers.set("Access-Control-Allow-Headers", &h);
        }
    }
    // set_nosniff_header
    r.headers.set("X-Content-Type-Options", "nosniff");
    r
}

// ---------------------------------------------------------------- helpers

fn jfy(pairs: Vec<(&str, Json)>) -> Response {
    let mut o = Json::obj();
    for (k, v) in pairs {
        o.set(k, v);
    }
    jsonify(&o)
}

fn uuid4() -> String {
    let mut b = [0u8; 16];
    let _ = getrandom::getrandom(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{:02x}", x)).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn uuid4_hex() -> String {
    uuid4().replace('-', "")
}

fn view_get(req: &Request) -> AppResult<Response> {
    Ok(jsonify(&get_dict(req, &["url", "args", "headers", "origin"], vec![])?))
}

fn str_response(text: &str) -> Response {
    Response::html(text.as_bytes().to_vec(), 200)
}

fn set_cookie(r: &mut Response, key: &str, value: &str, attrs: &CookieAttrs) -> AppResult<()> {
    let c = dump_cookie(key, value, attrs).map_err(|_| AppError::Internal)?;
    r.headers.add("Set-Cookie", &c);
    Ok(())
}

fn simple_cookie(secure: bool) -> CookieAttrs {
    CookieAttrs { secure, ..Default::default() }
}

fn ci_args(args: &MultiDict) -> CiDict {
    CiDict(md_items(args))
}

/// `time.sleep` under gunicorn's gevent worker (monkey-patched to
/// `gevent.sleep`): a negative value returns at once and NaN, infinity or a
/// huge value never return. It never raises.
fn sleep_ok(_seconds: f64) -> bool {
    true
}

async fn py_sleep(seconds: f64) -> AppResult<()> {
    crate::response::gevent_sleep(seconds).await;
    Ok(())
}

fn compress_gzip(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut out = vec![0x1f, 0x8b, 0x08, 0x00];
    let mtime = now_unix() as u32;
    out.extend_from_slice(&mtime.to_le_bytes());
    out.push(0x00); // xfl for compresslevel 4
    out.push(0xff); // OS unknown
    let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(4));
    enc.write_all(data).unwrap();
    out.extend_from_slice(&enc.finish().unwrap());
    let mut crc = crc32fast::Hasher::new();
    crc.update(data);
    out.extend_from_slice(&crc.finalize().to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

fn compress_deflate(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

fn compress_brotli(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let params = brotli::enc::BrotliEncoderParams { quality: 11, lgwin: 22, ..Default::default() };
    let mut input = data;
    brotli::BrotliCompress(&mut input, &mut out, &params).unwrap();
    out
}

fn compress_zstd(data: &[u8]) -> Vec<u8> {
    zstd::bulk::compress(data, 3).unwrap()
}

fn status_with_optional_body(req: &Request, args: &MultiDict, code: PyInt) -> Response {
    let c = code.value;
    let mut response = status_code(code.clone());
    if !is_true_param(md_get(args, "body").unwrap_or("")) || c < 200 || [204, 205, 304, 402, 406, 418].contains(&c) {
        return response;
    }
    let description = status_phrase(c).unwrap_or("Unknown Status");
    response.headers.add("Vary", "Accept");
    let accept: Vec<String> = req.header("Accept").into_iter().collect();
    let body = if prefers_json(&accept) {
        let mut o = Json::obj();
        o.set("code", Json::Int(code.text.clone()));
        o.set("description", Json::s(description));
        response.headers.set("Content-Type", "application/json");
        pyjson::dumps(&o, false, Some(2))
    } else {
        response.headers.set("Content-Type", "text/plain");
        format!("{} {}", code.text, description)
    };
    response.set_data(format!("{}\n", body).into_bytes());
    response
}

fn url_for_external(req: &Request, path: &str, external: bool) -> String {
    if external {
        format!("{}{}", req.url_root_external(), path)
    } else {
        format!("{}{}", req.script_root(), path)
    }
}

fn int_value(text: &str) -> PyInt {
    // `\d+` already matched; int() of it
    py_int(text).unwrap_or(PyInt { text: "0".into(), value: 0 })
}

/// Apply the fixed_content_status decorator around `view`.
fn fixed_status(args: &MultiDict, view: impl FnOnce() -> AppResult<Response>) -> AppResult<Response> {
    let status = match fixed_content_status(args) {
        Err(r) => return Ok(r),
        Ok(s) => s,
    };
    let mut r = view()?;
    if let Some(s) = status {
        if r.status.value == 200 && r.status.text == "200" {
            r.set_status(s);
        }
    }
    Ok(r)
}

fn template_response(text: &str) -> Response {
    str_response(text)
}

fn image_response(data: &[u8], ct: &str) -> Response {
    Response::new(Some(data.to_vec()), 200, vec![("Content-Type", ct)], None, None)
}

// ---------------------------------------------------------------- views

async fn dispatch(req: &Request, ep: Ep, values: &[String]) -> AppResult<Response> {
    let args = || req.args();
    match ep {
        Ep::Static => statics::send_static(req, &statics::app_static_dir(), &values[0]),
        Ep::FlasggerStatic => statics::send_static(req, &statics::flasgger_static_dir(), &values[0]),
        Ep::ApiDocs => {
            let a = args()?;
            if md_get(&a, "json").map(|v| !v.is_empty()).unwrap_or(false) {
                let mut body = statics::APIDOCS_JSON.to_string();
                if !body.ends_with('\n') {
                    body.push('\n');
                }
                return Ok(Response::json(body));
            }
            Ok(template_response(statics::INDEX_HTML))
        }
        Ep::OAuthRedirect => Ok(template_response(statics::OAUTH2_REDIRECT_HTML)),
        Ep::ApiDocsIndex => Ok(Response::redirect(&url_for_external(req, "/", false), 302)),
        Ep::Spec => Ok(Response::json(statics::SPEC_JSON.to_string())),
        Ep::Legacy => Ok(template_response(statics::LEGACY_HTML)),
        Ep::Html => fixed_status(&args()?, || Ok(template_response(statics::moby_html()))),
        Ep::Robots => fixed_status(&args()?, || {
            let mut r = Response::empty();
            r.set_data(ROBOT_TXT.as_bytes().to_vec());
            r.headers.set("Content-Type", "text/plain");
            Ok(r)
        }),
        Ep::Deny => fixed_status(&args()?, || {
            let mut r = Response::empty();
            r.set_data(ANGRY_ASCII.as_bytes().to_vec());
            r.headers.set("Content-Type", "text/plain");
            Ok(r)
        }),
        Ep::Ip => Ok(jfy(vec![("origin", Json::s(&req.header("X-Forwarded-For").unwrap_or_else(|| req.remote_addr.clone())))])),
        Ep::Uuid => Ok(jfy(vec![("uuid", Json::s(&uuid4()))])),
        Ep::Headers => Ok(jsonify(&get_dict(req, &["headers"], vec![])?)),
        Ep::UserAgent => {
            let a = args()?;
            let headers = get_headers(req, &a);
            let ua = ci_get(&headers, "user-agent").map(Json::s).unwrap_or(Json::Null);
            Ok(jfy(vec![("user-agent", ua)]))
        }
        Ep::Get => view_get(req),
        Ep::DumpRequest => Ok(Response::new(Some(request_dump(req)?), 200, vec![], None, Some("text/plain; charset=utf-8"))),
        Ep::Anything => jsonify_checked(&get_dict(req, &["url", "args", "headers", "origin", "method", "form", "data", "files", "json"], vec![])?),
        Ep::Post | Ep::Put | Ep::Patch | Ep::Delete => {
            jsonify_checked(&get_dict(req, &["url", "args", "form", "data", "origin", "headers", "files", "json"], vec![])?)
        }
        Ep::Gzip | Ep::Deflate | Ep::Brotli | Ep::Zstd => {
            let (flag, enc) = match ep {
                Ep::Gzip => ("gzipped", "gzip"),
                Ep::Deflate => ("deflated", "deflate"),
                Ep::Brotli => ("brotli", "br"),
                _ => ("zstd", "zstd"),
            };
            let mut r = jsonify(&get_dict(req, &["origin", "headers"], vec![("method", Json::s(&req.method)), (flag, Json::Bool(true))])?);
            let data = r.data();
            let compressed = match ep {
                Ep::Gzip => compress_gzip(&data),
                Ep::Deflate => compress_deflate(&data),
                Ep::Brotli => compress_brotli(&data),
                _ => compress_zstd(&data),
            };
            let n = compressed.len();
            r.set_data(compressed);
            r.headers.set("Content-Encoding", enc);
            r.headers.set("Content-Length", &n.to_string());
            Ok(r)
        }
        Ep::RedirectN => {
            let n = int_value(&values[0]);
            if n.value <= 0 {
                return Err(AppError::Internal);
            }
            let a = args()?;
            let absolute = md_get(&a, "absolute").unwrap_or("false").to_lowercase() == "true";
            if n.value == 1 && n.text == "1" {
                return Ok(Response::redirect(&url_for_external(req, "/get", absolute), 302));
            }
            let next = decrement_int_text(&n.text);
            let path = if absolute { format!("/absolute-redirect/{}", next) } else { format!("/relative-redirect/{}", next) };
            Ok(Response::redirect(&url_for_external(req, &path, absolute), 302))
        }
        Ep::RedirectTo => {
            let a = args()?;
            let target = redirect_to_arg(req, &a, "url")?;
            if target.is_empty() {
                return Ok(error_response(400, "missing required query parameter: url"));
            }
            if let Some(reason) = unsafe_redirect_target(&target) {
                return Ok(Response::new(
                    Some(format!("Forbidden redirect target: {}\n", reason).into_bytes()),
                    403,
                    vec![],
                    None,
                    Some("text/plain; charset=utf-8"),
                ));
            }
            let allowed = allowed_redirect_domains();
            if !redirect_allowed(&target, allowed) {
                return Ok(Response::new(Some(forbidden_redirect_message(allowed).into_bytes()), 403, vec![], None, Some("text/plain; charset=utf-8")));
            }
            let mut r = str_response("");
            r.set_status(302);
            let status = redirect_to_arg(req, &a, "status_code")?;
            if !status.is_empty() {
                match parse_integer(&status) {
                    Err(e) => return Ok(error_response(400, &format!("invalid status code: {}", e))),
                    Ok(code) => {
                        if (300..400).contains(&code) {
                            r.set_status(code as i128);
                        }
                    }
                }
            }
            r.headers.set("Location", &target);
            Ok(r)
        }
        Ep::RelativeRedirect => {
            let n = int_value(&values[0]);
            if n.value <= 0 {
                return Err(AppError::Internal);
            }
            let mut r = str_response("");
            r.set_status(302);
            if n.value == 1 && n.text == "1" {
                r.headers.set("Location", &url_for_external(req, "/get", false));
            } else {
                r.headers.set("Location", &url_for_external(req, &format!("/relative-redirect/{}", decrement_int_text(&n.text)), false));
            }
            Ok(r)
        }
        Ep::AbsoluteRedirect => {
            let n = int_value(&values[0]);
            if n.value <= 0 {
                return Err(AppError::Internal);
            }
            if n.value == 1 && n.text == "1" {
                return Ok(Response::redirect(&url_for_external(req, "/get", true), 302));
            }
            let path = format!("/absolute-redirect/{}", decrement_int_text(&n.text));
            Ok(Response::redirect(&url_for_external(req, &path, true), 302))
        }
        Ep::Stream => {
            let n = int_value(&values[0]).value.min(100);
            let mut d = get_dict(req, &["url", "args", "headers", "origin"], vec![])?;
            let mut chunks = Vec::new();
            for i in 0..n {
                d.set("id", Json::int(i));
                chunks.push(Chunk::Data { delay: 0.0, data: (pyjson::dumps(&d, false, None) + "\n").into_bytes() });
            }
            let mut r = Response::new(None, 200, vec![("Content-Type", "application/json")], None, None);
            r.body = Body::Stream(chunks);
            Ok(r)
        }
        Ep::Status => {
            let a = args()?;
            let codes = &values[0];
            if !codes.contains(',') {
                return match py_int(codes) {
                    None => Ok(Response::html(b"Invalid status code".to_vec(), 400)),
                    Some(code) => Ok(status_with_optional_body(req, &a, code)),
                };
            }
            let mut choices = Vec::new();
            for choice in codes.split(',') {
                let (code, weight) = if !choice.contains(':') {
                    (choice.to_string(), "1".to_string())
                } else {
                    let parts: Vec<&str> = choice.split(':').collect();
                    if parts.len() != 2 {
                        return Err(AppError::Internal);
                    }
                    (parts[0].to_string(), parts[1].to_string())
                };
                let c = py_int(&code);
                let w = if weight == "1" && !choice.contains(':') { Some(1.0) } else { py_float(&weight) };
                match (c, w) {
                    (Some(c), Some(w)) => choices.push((c, w)),
                    _ => return Ok(Response::html(b"Invalid status code".to_vec(), 400)),
                }
            }
            let code = weighted_choice(&choices)?;
            Ok(status_with_optional_body(req, &a, code))
        }
        Ep::ResponseHeaders => view_response_headers(req),
        Ep::Cookies => {
            let a = args()?;
            let mut cookies: Vec<(String, String)> = Vec::new();
            for (k, v) in req.cookies() {
                if !cookies.iter().any(|(ck, _)| *ck == k) {
                    cookies.push((k, v));
                }
            }
            if md_get(&a, "show_env").is_none() {
                const ENV_COOKIES: [&str; 8] = [
                    "_gauges_unique",
                    "_gauges_unique_year",
                    "_gauges_unique_month",
                    "_gauges_unique_day",
                    "_gauges_unique_hour",
                    "__utmz",
                    "__utma",
                    "__utmb",
                ];
                cookies.retain(|(k, _)| !ENV_COOKIES.contains(&k.as_str()));
            }
            let mut o = Json::obj();
            for (k, v) in cookies {
                o.set(&k, Json::s(&v));
            }
            Ok(jfy(vec![("cookies", o)]))
        }
        Ep::FormsPost => Ok(template_response(statics::FORMS_POST_HTML)),
        Ep::SetCookie => {
            let mut r = Response::redirect(&url_for_external(req, "/cookies", false), 302);
            set_cookie(&mut r, &values[0], &values[1], &simple_cookie(secure_cookie(req)))?;
            Ok(r)
        }
        Ep::SetCookies | Ep::DeleteCookies => {
            let a = args()?;
            if let Some(e) = cookie_domain_error(req, &a) {
                return Ok(error_response(400, &e));
            }
            let attrs = cookie_attributes(req, &a);
            let mut r = Response::redirect(&url_for_external(req, "/cookies", false), 302);
            for (k, v) in md_items(&a) {
                if cookie_attribute_name(&k).is_some() {
                    continue;
                }
                let mut ca = CookieAttrs {
                    path: attrs.path.clone(),
                    domain: attrs.domain.clone(),
                    secure: attrs.secure,
                    httponly: attrs.httponly,
                    samesite: attrs.samesite.clone(),
                    expires: None,
                    max_age: None,
                };
                if ep == Ep::SetCookies {
                    set_cookie(&mut r, &k, &v, &ca)?;
                } else {
                    ca.expires = Some(http_date(0));
                    ca.max_age = Some(0);
                    set_cookie(&mut r, &k, "", &ca)?;
                }
            }
            Ok(r)
        }
        Ep::BasicAuth | Ep::HiddenBasicAuth => {
            if !check_basic_auth(req, &values[0], &values[1])? {
                return Ok(status_code(PyInt::from_i128(if ep == Ep::BasicAuth { 401 } else { 404 })));
            }
            Ok(jfy(vec![("authenticated", Json::Bool(true)), ("user", Json::s(&values[0]))]))
        }
        Ep::Bearer => {
            let auth = req.header("Authorization");
            match auth {
                Some(a) if a.starts_with("Bearer ") => Ok(jfy(vec![("authenticated", Json::Bool(true)), ("token", Json::s(&a[7..]))])),
                _ => {
                    let mut r = str_response("");
                    r.headers.set("WWW-Authenticate", "Bearer");
                    r.set_status(401);
                    Ok(r)
                }
            }
        }
        Ep::DigestAuth => {
            let qop = values[0].as_str();
            let user = values[1].as_str();
            let passwd = values[2].as_str();
            let algorithm = values.get(3).map(|s| s.as_str()).unwrap_or("MD5");
            let stale_after = values.get(4).map(|s| s.as_str()).unwrap_or("never");
            view_digest_auth(req, qop, user, passwd, algorithm, stale_after)
        }
        Ep::Delay => {
            let delay = match parse_seconds(&values[0]) {
                Err(e) => return Ok(error_response(400, &format!("invalid duration: {}", e))),
                Ok(d) => d,
            };
            if delay < 0.0 {
                return Ok(error_response(400, &format!("invalid duration: duration {}s shorter than 0s", format_g(delay))));
            }
            let delay = whole_milliseconds(delay.min(10.0))?;
            py_sleep(delay).await?;
            let mut r = jsonify(&get_dict(req, &["url", "args", "form", "data", "origin", "headers", "files"], vec![])?);
            r.headers.set("Server-Timing", &server_timing(&[("initial_delay", delay, "initial delay")]));
            Ok(r)
        }
        Ep::Drip => view_drip(req).await,
        Ep::Base64 => {
            let bytes = crate::werkzeug::a2b_base64(
                &values[0].as_bytes().iter().map(|&b| match b {
                    b'-' => b'+',
                    b'_' => b'/',
                    b => b,
                }).collect::<Vec<u8>>(),
                false,
            );
            let decoded = match bytes.ok().and_then(|b| String::from_utf8(b).ok()) {
                Some(s) => s,
                None => "Incorrect Base64 data try: SFRUUEJJTiBpcyBhd2Vzb21l".to_string(),
            };
            Ok(Response::new(Some(decoded.into_bytes()), 200, vec![], None, Some("text/plain; charset=utf-8")))
        }
        Ep::Cache => {
            let ims = req.header("If-Modified-Since");
            let inm = req.header("If-None-Match");
            // `a or b` on str values: "" is falsy
            let is_conditional = match ims {
                Some(v) if !v.is_empty() => Some(v),
                _ => inm,
            };
            if is_conditional.is_none() {
                let mut r = view_get(req)?;
                r.headers.set("Last-Modified", &http_date(now_unix() as i64));
                r.headers.set("ETag", &format!("\"{}\"", uuid4_hex()));
                Ok(r)
            } else {
                Ok(status_code(PyInt::from_i128(304)))
            }
        }
        Ep::Etag => {
            let etag = &values[0];
            let inm = parse_multi_value_header(req.header("If-None-Match").as_deref());
            let im = parse_multi_value_header(req.header("If-Match").as_deref());
            if !inm.is_empty() {
                if inm.iter().any(|e| e == etag || e == "*") {
                    let mut r = status_code(PyInt::from_i128(304));
                    r.headers.set("ETag", etag);
                    return Ok(r);
                }
            } else if !im.is_empty() && !im.iter().any(|e| e == etag || e == "*") {
                return Ok(status_code(PyInt::from_i128(412)));
            }
            let mut r = view_get(req)?;
            r.headers.set("ETag", etag);
            Ok(r)
        }
        Ep::CacheControl => {
            let v = int_value(&values[0]);
            let mut r = view_get(req)?;
            r.headers.set("Cache-Control", &format!("public, max-age={}", v.text));
            Ok(r)
        }
        Ep::Encoding => fixed_status(&args()?, || Ok(template_response(statics::UTF8_HTML))),
        Ep::Bytes => {
            let n = int_value(&values[0]).value.min(100 * 1024) as usize;
            let params = ci_args(&args()?);
            let mut rng = match params.contains("seed") {
                true => {
                    let s = params.index("seed").unwrap_or("");
                    let v = py_int(s).ok_or(AppError::Internal)?;
                    PyRandom::from_int_text(&v.text)
                }
                false => PyRandom::from_os(),
            };
            let data: Vec<u8> = (0..n).map(|_| rng.randint(0, 255) as u8).collect();
            let mut r = Response::empty();
            r.set_data(data);
            r.headers.set("Content-Type", "application/octet-stream");
            Ok(r)
        }
        Ep::StreamBytes => {
            let n = int_value(&values[0]).value.min(100 * 1024) as usize;
            let params = ci_args(&args()?);
            let mut rng = match params.contains("seed") {
                true => {
                    let v = py_int(params.index("seed").unwrap_or("")).ok_or(AppError::Internal)?;
                    PyRandom::from_int_text(&v.text)
                }
                false => PyRandom::from_os(),
            };
            let chunk_size = if params.contains("chunk_size") {
                let v = py_int(params.index("chunk_size").unwrap_or("")).ok_or(AppError::Internal)?;
                v.value.max(1) as usize
            } else {
                10 * 1024
            };
            let data: Vec<u8> = (0..n).map(|_| rng.randint(0, 255) as u8).collect();
            let chunks = data.chunks(chunk_size.max(1)).map(|c| Chunk::Data { delay: 0.0, data: c.to_vec() }).collect();
            let mut r = Response::new(None, 200, vec![("Content-Type", "application/octet-stream")], None, None);
            r.body = Body::Stream(chunks);
            Ok(r)
        }
        Ep::Range => view_range(req, int_value(&values[0])),
        Ep::LinkPage => {
            let n = int_value(&values[0]).value.clamp(1, 200);
            let offset = int_value(&values[1]).value;
            let mut html = String::from("<html><head><title>Links</title></head><body>");
            for i in 0..n {
                if i == offset {
                    html.push_str(&format!("{} ", i));
                } else {
                    html.push_str(&format!("<a href='{}/links/{}/{}'>{}</a> ", req.script_root(), n, i, i));
                }
            }
            html.push_str("</body></html>");
            Ok(str_response(&html))
        }
        Ep::Links => {
            let n = int_value(&values[0]);
            Ok(Response::redirect(&url_for_external(req, &format!("/links/{}/0", n.text), false), 302))
        }
        Ep::Image => {
            let a = args()?;
            fixed_status(&a, || {
                let headers = get_headers(req, &a);
                let accept = match ci_get(&headers, "accept") {
                    None => return Ok(image_response(statics::PIG_PNG, "image/png")),
                    Some(v) => v.to_lowercase(),
                };
                if accept.contains("image/webp") {
                    Ok(image_response(statics::WOLF_WEBP, "image/webp"))
                } else if accept.contains("image/svg+xml") {
                    Ok(image_response(statics::SVG_LOGO, "image/svg+xml"))
                } else if accept.contains("image/jpeg") {
                    Ok(image_response(statics::JACKAL_JPG, "image/jpeg"))
                } else if accept.contains("image/png") || accept.contains("image/*") || accepts_any_type(&accept) {
                    Ok(image_response(statics::PIG_PNG, "image/png"))
                } else {
                    Ok(status_code(PyInt::from_i128(406)))
                }
            })
        }
        Ep::ImagePng => fixed_status(&args()?, || Ok(image_response(statics::PIG_PNG, "image/png"))),
        Ep::ImageJpeg => fixed_status(&args()?, || Ok(image_response(statics::JACKAL_JPG, "image/jpeg"))),
        Ep::ImageWebp => fixed_status(&args()?, || Ok(image_response(statics::WOLF_WEBP, "image/webp"))),
        Ep::ImageSvg => fixed_status(&args()?, || Ok(image_response(statics::SVG_LOGO, "image/svg+xml"))),
        Ep::Xml => fixed_status(&args()?, || {
            let mut r = str_response(statics::SAMPLE_XML);
            r.headers.set("Content-Type", "application/xml");
            Ok(r)
        }),
        Ep::Json => fixed_status(&args()?, || {
            let mut slides = Vec::new();
            let mut s1 = Json::obj();
            s1.set("type", Json::s("all"));
            s1.set("title", Json::s("Wake up to WonderWidgets!"));
            slides.push(s1);
            let mut s2 = Json::obj();
            s2.set("type", Json::s("all"));
            s2.set("title", Json::s("Overview"));
            s2.set("items", Json::List(vec![Json::s("Why <em>WonderWidgets</em> are great"), Json::s("Who <em>buys</em> WonderWidgets")]));
            slides.push(s2);
            let mut show = Json::obj();
            show.set("title", Json::s("Sample Slide Show"));
            show.set("date", Json::s("date of publication"));
            show.set("author", Json::s("Yours Truly"));
            show.set("slides", Json::List(slides));
            Ok(jfy(vec![("slideshow", show)]))
        }),
    }
}

fn view_response_headers(req: &Request) -> AppResult<Response> {
    let args = req.args()?;
    let (status, status_error) = response_headers_status(&args);
    if let Some(e) = status_error {
        return Ok(Response::new(Some(format!("{}\n", e).into_bytes()), 400, vec![], None, Some("text/plain; charset=utf-8")));
    }
    let pairs: Vec<(String, String)> = args.iter().filter(|(k, _)| !(status.is_some() && k == "status")).cloned().collect();
    let cts: Vec<String> = pairs.iter().filter(|(k, _)| k.to_lowercase() == "content-type").map(|(_, v)| v.clone()).collect();
    if let Some(refusal) = content_type_refusal(&cts) {
        return Ok(Response::new(Some(format!("{}\n", refusal).into_bytes()), 400, vec![], None, Some("text/plain; charset=utf-8")));
    }
    let host = request_cookie_host(req);
    for (k, v) in &pairs {
        if k.to_lowercase() == "set-cookie" {
            if let Some(e) = set_cookie_error(v, &host) {
                return Ok(error_response(400, &e));
            }
        }
    }
    let headers: Vec<(String, String)> = pairs
        .iter()
        .filter(|(k, _)| !caller_may_not_set(k))
        .map(|(k, v)| (if k.to_lowercase() == "content-type" { "Content-Type".to_string() } else { k.clone() }, v.clone()))
        .collect();
    // header values with CR or LF make Werkzeug raise (a 500)
    if headers.iter().any(|(_, v)| v.contains('\r') || v.contains('\n')) {
        return Err(AppError::Internal);
    }
    // jsonify(list(headers.lists()))
    let mut keys: Vec<&String> = Vec::new();
    for (k, _) in &headers {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let lists = Json::List(
        keys.iter()
            .map(|k| Json::List(vec![Json::s(k), Json::List(headers.iter().filter(|(hk, _)| hk == *k).map(|(_, v)| Json::s(v)).collect())]))
            .collect(),
    );
    let mut response = jsonify(&lists);
    let escape = !headers.iter().filter(|(k, _)| k.to_lowercase() == "content-type").all(|(_, v)| is_inert_media_type(v));
    loop {
        let original = response.data();
        let mut d = Json::obj();
        for (key, _) in response.headers.0.clone() {
            let mut value = response.headers.get_all(&key);
            let mut key = key;
            if escape {
                key = escape_html(&key);
                value = value.iter().map(|v| escape_html(v)).collect();
            }
            let jv = if value.len() == 1 { Json::s(&value[0]) } else { Json::List(value.iter().map(|v| Json::s(v)).collect()) };
            d.set(&key, jv);
        }
        response = jsonify(&d);
        for (k, v) in &headers {
            if k == "Content-Type" {
                response.headers.set(k, v);
            } else {
                response.headers.add(k, v);
            }
        }
        if response.data() == original {
            break;
        }
    }
    if let Some(s) = status {
        response.set_status(s);
    }
    Ok(response)
}

fn view_digest_auth(req: &Request, qop: &str, user: &str, passwd: &str, algorithm: &str, stale_after: &str) -> AppResult<Response> {
    let args = req.args()?;
    let require_cookie = ["1", "t", "true"].contains(&md_get(&args, "require-cookie").unwrap_or("").to_lowercase().as_str());
    let algorithm = if ["MD5", "SHA-256", "SHA-512"].contains(&algorithm) { algorithm } else { "MD5" };
    let qop: Option<&str> = if qop == "none" {
        Some("")
    } else if qop == "auth" || qop == "auth-int" {
        Some(qop)
    } else {
        None
    };
    let secure = secure_cookie(req);
    let authorization = req.header("Authorization").filter(|a| !a.is_empty());
    let credentials = match &authorization {
        Some(a) => parse_authorization_header(a)?,
        None => None,
    };
    let cookies = req.cookies();
    let cookie = |name: &str| cookies.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let has_cookie_header = req.header("Cookie").is_some();
    let creds = match credentials {
        Some(c) if authorization.is_some() && c.kind.to_lowercase() == "digest" && !(require_cookie && !has_cookie_header) => c,
        _ => {
            let mut r = digest_challenge_response(req, qop, algorithm, false);
            set_cookie(&mut r, "stale_after", stale_after, &simple_cookie(secure))?;
            set_cookie(&mut r, "fake", "fake_value", &simple_cookie(secure))?;
            return Ok(r);
        }
    };
    if require_cookie && cookie("fake").as_deref() != Some("fake_value") {
        let mut r = jfy(vec![("errors", Json::List(vec![Json::s("missing cookie set on challenge")]))]);
        set_cookie(&mut r, "fake", "fake_value", &simple_cookie(secure))?;
        r.set_status(403);
        return Ok(r);
    }
    let current_nonce = creds.get("nonce").map(|s| s.to_string());
    let stale_after_value = cookie("stale_after");
    let last_nonce = cookie("last_nonce");
    let nonce_cookie = || -> AppResult<String> { current_nonce.clone().ok_or(AppError::Internal) };
    if (last_nonce.is_some() && current_nonce == last_nonce) || stale_after_value.as_deref() == Some("0") {
        let mut r = digest_challenge_response(req, qop, algorithm, true);
        set_cookie(&mut r, "stale_after", stale_after, &simple_cookie(secure))?;
        set_cookie(&mut r, "last_nonce", &nonce_cookie()?, &simple_cookie(secure))?;
        set_cookie(&mut r, "fake", "fake_value", &simple_cookie(secure))?;
        return Ok(r);
    }
    if !check_digest_auth(req, user, passwd)? {
        let mut r = digest_challenge_response(req, qop, algorithm, false);
        set_cookie(&mut r, "stale_after", stale_after, &simple_cookie(secure))?;
        set_cookie(&mut r, "last_nonce", &nonce_cookie()?, &simple_cookie(secure))?;
        set_cookie(&mut r, "fake", "fake_value", &simple_cookie(secure))?;
        return Ok(r);
    }
    let mut r = jfy(vec![("authenticated", Json::Bool(true)), ("user", Json::s(user))]);
    set_cookie(&mut r, "fake", "fake_value", &simple_cookie(secure))?;
    if let Some(v) = stale_after_value.filter(|v| !v.is_empty()) {
        set_cookie(&mut r, "stale_after", &next_stale_after_value(&v), &simple_cookie(secure))?;
    }
    Ok(r)
}

async fn view_drip(req: &Request) -> AppResult<Response> {
    let a = req.args()?;
    let args = ci_args(&a);
    let duration = match args.get("duration") {
        Some(v) => py_float(v).ok_or(AppError::Internal)?,
        None => 2.0,
    };
    let numbytes = match args.get("numbytes") {
        Some(v) => py_int(v).ok_or(AppError::Internal)?.value,
        None => 10,
    }
    .min(10 * 1024 * 1024);
    let code = match args.get("code") {
        Some(v) => py_int(v).ok_or(AppError::Internal)?,
        None => PyInt::from_i128(200),
    };
    if numbytes <= 0 {
        return Ok(Response::html(b"number of bytes must be positive".to_vec(), 400));
    }
    let delay = match args.get("delay") {
        Some(v) => py_float(v).ok_or(AppError::Internal)?,
        None => 0.0,
    };
    let delay = whole_milliseconds(delay)?;
    let duration = whole_milliseconds(duration)?;
    let pause = if numbytes > 1 {
        let r = py_round(duration * 1e9).ok_or(AppError::Internal)?;
        let m = (numbytes - 1) as f64;
        let q = if r.abs() < 1.7e38 {
            let ri = r as i128;
            let mi = numbytes as i128 - 1;
            // -(-r // m): ceiling division
            let neg = -ri;
            let fl = neg.div_euclid(mi);
            (-fl) as f64
        } else {
            (r / m).ceil()
        };
        q / 1e9
    } else {
        duration
    };
    if delay > 0.0 {
        py_sleep(delay).await?;
    }
    let n = numbytes as usize;
    let mut chunks = Vec::new();
    if pause == 0.0 {
        chunks.push(Chunk::Data { delay: 0.0, data: vec![b'*'; n] });
    } else {
        for i in 0..n {
            let d = if i == 0 { 0.0 } else { pause };
            if i > 0 && !sleep_ok(pause) {
                chunks.push(Chunk::Abort);
                break;
            }
            chunks.push(Chunk::Data { delay: d, data: vec![b'*'] });
        }
    }
    let timing = server_timing(&[
        ("total_duration", delay + duration, "total request duration"),
        ("initial_delay", delay, "initial delay"),
        ("write_duration", duration, "duration of writes after initial delay"),
        ("pause_per_write", pause, "computed pause between writes"),
    ]);
    let mut headers = vec![("Content-Type", "application/octet-stream"), ("Server-Timing", timing.as_str())];
    let n_str = n.to_string();
    if !is_true_param(args.get("chunked").unwrap_or("")) {
        headers.push(("Content-Length", n_str.as_str()));
    }
    let mut r = Response::new(None, 200, headers, None, None);
    r.body = Body::Stream(chunks);
    r.set_status_int(code);
    Ok(r)
}

fn view_range(req: &Request, numbytes: PyInt) -> AppResult<Response> {
    let nb = numbytes.value;
    if nb <= 0 || nb > 100 * 1024 {
        let etag = format!("range{}", numbytes.text);
        let mut r = Response::new(None, 404, vec![("ETag", etag.as_str()), ("Accept-Ranges", "bytes")], None, None);
        r.set_data(b"number of bytes must be in the range (0, 102400]".to_vec());
        return Ok(r);
    }
    let a = req.args()?;
    let params = ci_args(&a);
    let chunk_size: i128 = if params.contains("chunk_size") {
        py_int(params.index("chunk_size").unwrap_or("")).ok_or(AppError::Internal)?.value.max(1)
    } else {
        10 * 1024
    };
    let duration = match params.get("duration") {
        Some(v) => py_float(v).ok_or(AppError::Internal)?,
        None => 0.0,
    };
    let pause_per_byte = duration / nb as f64;
    let headers = get_headers(req, &a);
    let (first, last) = get_request_range(ci_get(&headers, "range"), nb);
    let range_length = (last + 1) - first;
    let etag = format!("range{}", nb);
    if first > last || !(0..nb).contains(&first) || !(0..nb).contains(&last) {
        let cr = format!("bytes */{}", nb);
        let r = Response::new(
            None,
            416,
            vec![("ETag", etag.as_str()), ("Accept-Ranges", "bytes"), ("Content-Range", cr.as_str()), ("Content-Length", "0")],
            None,
            None,
        );
        return Ok(r);
    }
    let mut chunks = Vec::new();
    let mut buf = Vec::new();
    let mut pending_delay = 0.0;
    let mut aborted = false;
    for i in first..=last {
        buf.push(b'a' + (i % 26) as u8);
        if buf.len() as i128 == chunk_size {
            chunks.push(Chunk::Data { delay: pending_delay, data: std::mem::take(&mut buf) });
            let s = pause_per_byte * chunk_size as f64;
            if !sleep_ok(s) {
                chunks.push(Chunk::Abort);
                aborted = true;
                break;
            }
            pending_delay = s;
        }
    }
    if !aborted {
        if !buf.is_empty() {
            let s = pause_per_byte * buf.len() as f64;
            if !sleep_ok(s) {
                chunks.push(Chunk::Data { delay: pending_delay, data: Vec::new() });
                chunks.push(Chunk::Abort);
            } else {
                chunks.push(Chunk::Data { delay: pending_delay + s, data: buf });
            }
        } else if pending_delay > 0.0 {
            chunks.push(Chunk::Data { delay: pending_delay, data: Vec::new() });
        }
    }
    let cl = range_length.to_string();
    let cr = format!("bytes {}-{}/{}", first, last, nb);
    let mut r = Response::new(
        None,
        200,
        vec![
            ("Content-Type", "application/octet-stream"),
            ("ETag", etag.as_str()),
            ("Accept-Ranges", "bytes"),
            ("Content-Length", cl.as_str()),
            ("Content-Range", cr.as_str()),
        ],
        None,
        None,
    );
    r.body = Body::Stream(chunks);
    if first == 0 && last == nb - 1 {
        r.set_status(200);
    } else {
        r.set_status(206);
    }
    let _ = get_content_type;
    Ok(r)
}
