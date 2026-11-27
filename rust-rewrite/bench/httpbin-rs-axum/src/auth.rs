//! Basic, bearer and digest authentication.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::Path;
use axum::response::Response;
use base64::engine::{general_purpose::GeneralPurpose, DecodePaddingMode, GeneralPurposeConfig};
use base64::Engine;
use md5::{Digest, Md5};
use serde_json::json;
use sha2::{Sha256, Sha512};

use crate::http::{
    add_header, check_methods, dump_cookie, html, internal_error, jsonify, set_header,
    CookieOptions, Req,
};
use crate::status::{is_token_char, split_outside_quotes, status_code};

/// httpbin.org answers auth routes whatever the method.
const AUTH_METHODS: &[&str] = &["GET", "POST", "PUT", "DELETE", "PATCH", "TRACE"];

/// A parsed Authorization header, as Werkzeug's `Authorization`.
struct Authorization {
    scheme: String,
    params: HashMap<String, Option<String>>,
}

impl Authorization {
    fn get(&self, key: &str) -> Option<&str> {
        self.params.get(key).and_then(|v| v.as_deref())
    }

    fn has(&self, key: &str) -> bool {
        self.params.contains_key(key)
    }
}

fn unquote_header_value(value: &str) -> String {
    match value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\\", "\\").replace("\\\"", "\""),
        None => value.to_string(),
    }
}

/// Werkzeug's `parse_dict_header`.
fn parse_dict_header(value: &str) -> HashMap<String, Option<String>> {
    let mut out = HashMap::new();
    for item in split_outside_quotes(value, ',') {
        let item = item.trim();
        let (key, value) = match item.split_once('=') {
            Some((k, v)) => (k.trim_matches([' ', '\t']), Some(v.trim_matches([' ', '\t']))),
            None => (item, None),
        };
        if key.is_empty() {
            continue;
        }
        out.insert(key.to_string(), value.map(unquote_header_value));
    }
    out
}

/// `Authorization.from_header`.
fn parse_authorization(value: &str) -> Option<Authorization> {
    if value.is_empty() {
        return None;
    }
    let (scheme, rest) = value.split_once(' ').unwrap_or((value, ""));
    let scheme = scheme.to_lowercase();
    let rest = rest.trim_matches([' ', '\t']);
    if scheme == "basic" {
        let engine = GeneralPurpose::new(
            &base64::alphabet::STANDARD,
            GeneralPurposeConfig::new()
                .with_decode_allow_trailing_bits(true)
                .with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
        );
        let decoded = String::from_utf8(engine.decode(rest).ok()?).ok()?;
        let (username, password) = decoded.split_once(':').unwrap_or((&decoded, ""));
        let mut params = HashMap::new();
        params.insert("username".to_string(), Some(username.to_string()));
        params.insert("password".to_string(), Some(password.to_string()));
        return Some(Authorization { scheme, params });
    }
    let params = if rest.trim_end_matches('=').contains('=') {
        parse_dict_header(rest)
    } else {
        HashMap::new()
    };
    Some(Authorization { scheme, params })
}

/// Digest credentials missing a required parameter count as absent.
fn parse_authorization_header(value: &str) -> Option<Authorization> {
    let auth = parse_authorization(value)?;
    if auth.scheme != "digest" {
        return Some(auth);
    }
    if ["username", "realm", "nonce", "uri", "response"].iter().any(|k| !auth.has(k)) {
        return None;
    }
    if auth.has("qop")
        && (auth.get("nc").unwrap_or("").is_empty() || auth.get("cnonce").unwrap_or("").is_empty())
    {
        return None;
    }
    Some(auth)
}

fn check_basic_auth(req: &Req, user: &str, passwd: &str) -> bool {
    req.header("authorization")
        .and_then(|v| parse_authorization(&v))
        .is_some_and(|auth| auth.get("username") == Some(user) && auth.get("password") == Some(passwd))
}

fn authenticated(user: &str) -> Response {
    jsonify(&json!({ "authenticated": true, "user": user }))
}

pub async fn basic_auth(Path((user, passwd)): Path<(String, String)>, req: Req) -> Response {
    check_methods(&req, AUTH_METHODS).unwrap_or_else(|| {
        if check_basic_auth(&req, &user, &passwd) {
            authenticated(&user)
        } else {
            status_code(401)
        }
    })
}

pub async fn hidden_basic_auth(Path((user, passwd)): Path<(String, String)>, req: Req) -> Response {
    check_methods(&req, AUTH_METHODS).unwrap_or_else(|| {
        if check_basic_auth(&req, &user, &passwd) {
            authenticated(&user)
        } else {
            status_code(404)
        }
    })
}

pub async fn bearer(req: Req) -> Response {
    if let Some(res) = check_methods(&req, AUTH_METHODS) {
        return res;
    }
    match req.header("authorization").as_deref().and_then(|a| a.strip_prefix("Bearer ")) {
        Some(token) => jsonify(&json!({ "authenticated": true, "token": token })),
        None => {
            let mut res = html("");
            *res.status_mut() = crate::http::status(401);
            set_header(&mut res, "WWW-Authenticate", "Bearer");
            res
        }
    }
}

/// H(data) for the digest algorithm; anything unknown is MD5.
fn hash(data: &[u8], algorithm: Option<&str>) -> String {
    match algorithm {
        Some("SHA-256") => hex::encode(Sha256::digest(data)),
        Some("SHA-512") => hex::encode(Sha512::digest(data)),
        _ => hex::encode(Md5::digest(data)),
    }
}

/// The response hash the client should have sent; None where httpbin's
/// helper raises (an unknown qop or missing parameters).
fn expected_response(credentials: &Authorization, password: &str, method: &str, uri: &str, body: &[u8]) -> Option<String> {
    let algorithm = credentials.get("algorithm");
    let ha1 = hash(
        format!(
            "{}:{}:{}",
            credentials.get("username").unwrap_or(""),
            credentials.get("realm").unwrap_or(""),
            password
        )
        .as_bytes(),
        algorithm,
    );
    let qop = credentials.get("qop");
    let ha2 = match qop {
        None | Some("auth") => hash(format!("{method}:{uri}").as_bytes(), algorithm),
        Some("auth-int") => {
            let a2 = format!("{method}:{uri}:{}", hash(body, algorithm));
            hash(a2.as_bytes(), algorithm)
        }
        Some(_) => return None,
    };
    match qop {
        None => Some(hash(
            format!("{ha1}:{}:{ha2}", credentials.get("nonce").unwrap_or("")).as_bytes(),
            algorithm,
        )),
        Some(qop) => {
            let nonce = credentials.get("nonce")?;
            let nc = credentials.get("nc")?;
            let cnonce = credentials.get("cnonce")?;
            Some(hash(format!("{ha1}:{nonce}:{nc}:{cnonce}:{qop}:{ha2}").as_bytes(), algorithm))
        }
    }
}

fn check_digest_auth(req: &Req, credentials: &Authorization, user: &str, passwd: &str) -> Option<bool> {
    if credentials.get("username") != Some(user) {
        return Some(false);
    }
    let mut uri = req.path();
    if !req.query().is_empty() {
        uri.push('?');
        uri.push_str(req.query());
    }
    let expected = expected_response(credentials, passwd, req.method.as_str(), &uri, &req.data())?;
    Some(credentials.get("response") == Some(expected.as_str()))
}

fn quote_header_value(value: &str, allow_token: bool) -> String {
    if allow_token && !value.is_empty() && value.chars().all(is_token_char) {
        return value.to_string();
    }
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn digest_challenge(req: &Req, qop: Option<&str>, algorithm: &str, stale: bool) -> Response {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
    let mut seed = format!("{}:{}:", req.remote_addr(), now).into_bytes();
    seed.extend_from_slice(&rand::random::<[u8; 10]>());
    let nonce = hash(&seed, Some(algorithm));
    let opaque = hash(&rand::random::<[u8; 10]>(), Some(algorithm));
    let mut params: Vec<(&str, String, bool)> = vec![
        ("realm", "me@kennethreitz.com".into(), false),
        ("nonce", nonce, false),
    ];
    match qop {
        None => params.push(("qop", "auth, auth-int".into(), false)),
        Some("") => {}
        Some(q) => params.push(("qop", q.into(), false)),
    }
    params.push(("opaque", opaque, false));
    params.push(("algorithm", algorithm.into(), true));
    params.push(("stale", if stale { "TRUE" } else { "FALSE" }.into(), true));
    let value = params
        .iter()
        .map(|(k, v, allow_token)| format!("{k}={}", quote_header_value(v, *allow_token)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut res = html("");
    *res.status_mut() = crate::http::status(401);
    set_header(&mut res, "WWW-Authenticate", &format!("Digest {value}"));
    res
}

fn add_cookie(res: &mut Response, req: &Req, name: &str, value: &str) {
    let options = CookieOptions::secure(req.secure_cookie());
    add_header(res, "set-cookie", &dump_cookie(name, value, &options, false));
}

fn next_stale_after_value(stale_after: &str) -> String {
    match crate::util::py_int(stale_after) {
        Some(n) => (n - 1).to_string(),
        None => "never".into(),
    }
}

/// /digest-auth/:qop/:user/:passwd[/:algorithm[/:stale_after]]
pub async fn digest_auth(Path(segments): Path<Vec<String>>, req: Req) -> Response {
    if let Some(res) = check_methods(&req, AUTH_METHODS) {
        return res;
    }
    let qop = segments[0].as_str();
    let (user, passwd) = (segments[1].as_str(), segments[2].as_str());
    let algorithm = segments.get(3).map_or("MD5", String::as_str);
    let stale_after = segments.get(4).map_or("never", String::as_str);

    let require_cookie = matches!(
        req.arg("require-cookie").unwrap_or_default().to_lowercase().as_str(),
        "1" | "t" | "true"
    );
    let algorithm = if matches!(algorithm, "MD5" | "SHA-256" | "SHA-512") { algorithm } else { "MD5" };
    let qop = match qop {
        "none" => Some(""),
        "auth" | "auth-int" => Some(qop),
        _ => None,
    };

    let authorization = req.header("authorization").unwrap_or_default();
    let credentials = parse_authorization_header(&authorization);
    let credentials = match credentials {
        Some(c) if c.scheme == "digest" && !(require_cookie && req.header("cookie").is_none()) => c,
        _ => {
            let mut res = digest_challenge(&req, qop, algorithm, false);
            add_cookie(&mut res, &req, "stale_after", stale_after);
            add_cookie(&mut res, &req, "fake", "fake_value");
            return res;
        }
    };

    if require_cookie && req.cookie("fake").as_deref() != Some("fake_value") {
        let mut res = jsonify(&json!({ "errors": ["missing cookie set on challenge"] }));
        add_cookie(&mut res, &req, "fake", "fake_value");
        *res.status_mut() = crate::http::status(403);
        return res;
    }

    let current_nonce = credentials.get("nonce").unwrap_or("").to_string();
    let stale_after_value = req.cookie("stale_after");
    let reused_nonce = req.cookie("last_nonce").is_some_and(|n| n == current_nonce);
    if reused_nonce || stale_after_value.as_deref() == Some("0") {
        let mut res = digest_challenge(&req, qop, algorithm, true);
        add_cookie(&mut res, &req, "stale_after", stale_after);
        add_cookie(&mut res, &req, "last_nonce", &current_nonce);
        add_cookie(&mut res, &req, "fake", "fake_value");
        return res;
    }

    match check_digest_auth(&req, &credentials, user, passwd) {
        None => internal_error(),
        Some(false) => {
            let mut res = digest_challenge(&req, qop, algorithm, false);
            add_cookie(&mut res, &req, "stale_after", stale_after);
            add_cookie(&mut res, &req, "last_nonce", &current_nonce);
            add_cookie(&mut res, &req, "fake", "fake_value");
            res
        }
        Some(true) => {
            let mut res = authenticated(user);
            add_cookie(&mut res, &req, "fake", "fake_value");
            if let Some(value) = stale_after_value.filter(|v| !v.is_empty()) {
                add_cookie(&mut res, &req, "stale_after", &next_stale_after_value(&value));
            }
            res
        }
    }
}
