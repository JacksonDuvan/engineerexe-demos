//! HTTP digest authentication (RFC 7616).

use crate::clock;
use crate::hash::{md5, sha256, sha512};
use crate::random::os_random;
use crate::request::{Credentials, Request};
use crate::response::{HttpError, INTERNAL, Response};

/// The hash that an algorithm names. Unknown ones mean MD5.
fn hash(data: &[u8], algorithm: Option<&str>) -> String {
    match algorithm {
        Some("SHA-256") => sha256(data),
        Some("SHA-512") => sha512(data),
        _ => md5(data),
    }
}

/// The credentials of `Authorization`, or `None` for a digest that lacks something.
pub fn credentials(request: &Request) -> Result<Option<Credentials>, HttpError> {
    let Some(credentials) = request.credentials()? else { return Ok(None) };
    if credentials.scheme != "digest" {
        return Ok(Some(credentials));
    }
    let has_all = ["username", "realm", "nonce", "uri", "response"]
        .iter()
        .all(|name| credentials.get(name).is_some());
    let has_counts =
        ["nc", "cnonce"].iter().all(|name| credentials.value(name).map_or(false, |v| !v.is_empty()));
    if !has_all || credentials.get("qop").is_some() && !has_counts {
        return Ok(None);
    }
    Ok(Some(credentials))
}

/// A 401 with a new nonce. `qop` is `None` to offer both kinds, and empty to leave it out.
pub fn challenge(request: &Request, qop: Option<&str>, algorithm: &str, is_stale: bool) -> Response {
    let mut seed = format!("{}:{:?}:", request.peer, clock::now()).into_bytes();
    seed.extend_from_slice(&os_random(10));
    let nonce = hash(&seed, Some(algorithm));
    let opaque = hash(&os_random(10), Some(algorithm));
    let qop = match qop {
        Some("") => String::new(),
        qop => format!("qop=\"{}\", ", qop.unwrap_or("auth, auth-int")),
    };
    let stale = if is_stale { "TRUE" } else { "FALSE" };
    let header = format!(
        "Digest realm=\"me@kennethreitz.com\", nonce=\"{}\", {}opaque=\"{}\", algorithm={}, stale={}",
        nonce, qop, opaque, algorithm, stale
    );
    Response::html("").with_code(401).with_header("WWW-Authenticate", &header)
}

/// Whether the credentials prove that the client knows the password.
pub fn is_valid(
    request: &Request,
    credentials: &Credentials,
    user: &str,
    password: &str,
) -> Result<bool, HttpError> {
    if credentials.value("username") != Some(user) {
        return Ok(false);
    }
    let algorithm = credentials.value("algorithm");
    let realm = credentials.value("realm").unwrap_or("");
    let secret = hash(format!("{}:{}:{}", user, realm, password).as_bytes(), algorithm);

    let mut target = request.path.clone();
    if !request.query.is_empty() {
        target.push('?');
        target.push_str(std::str::from_utf8(&request.query).map_err(|_| INTERNAL)?);
    }
    let mut action = format!("{}:{}", request.method, target);
    let qop = credentials.value("qop");
    match qop {
        None | Some("auth") => {}
        Some("auth-int") => {
            action.push(':');
            action.push_str(&hash(request.data()?, algorithm));
        }
        Some(_) => return Err(INTERNAL),
    }
    let action = hash(action.as_bytes(), algorithm);

    let nonce = credentials.value("nonce").ok_or(INTERNAL)?;
    let proof = match qop {
        None => format!("{}:{}:{}", secret, nonce, action),
        Some(qop) => {
            let count = credentials.value("nc").ok_or(INTERNAL)?;
            let own_nonce = credentials.value("cnonce").ok_or(INTERNAL)?;
            format!("{}:{}:{}:{}:{}:{}", secret, nonce, count, own_nonce, qop, action)
        }
    };
    Ok(credentials.value("response") == Some(hash(proof.as_bytes(), algorithm).as_str()))
}
