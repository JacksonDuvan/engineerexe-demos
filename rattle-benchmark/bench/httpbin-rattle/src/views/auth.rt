//! Views behind HTTP authentication.

use crate::app::App;
use crate::cookies::CookieAttributes;
use crate::digest::{challenge, credentials, is_valid};
use crate::json::{self, Json};
use crate::request::Request;
use crate::response::{HttpError, INTERNAL, Reply, Response};
use crate::text::Integer;

use super::statuses::status_response;

fn welcome(key: &str, value: &str) -> Response {
    Response::json(&json::object(vec![("authenticated", Json::Bool(true)), (key, json::text(value))]))
}

fn knows_password(request: &Request, user: &str, password: &str) -> Result<bool, HttpError> {
    Ok(request.credentials()?.map_or(false, |credentials| {
        credentials.value("username") == Some(user) && credentials.value("password") == Some(password)
    }))
}

pub fn basic(_: &App, request: &Request, values: &[&str]) -> Reply {
    let is_known = knows_password(request, values[0], values[1])?;
    Ok(if is_known { welcome("user", values[0]) } else { status_response(401) })
}

pub fn hidden_basic(_: &App, request: &Request, values: &[&str]) -> Reply {
    let is_known = knows_password(request, values[0], values[1])?;
    Ok(if is_known { welcome("user", values[0]) } else { status_response(404) })
}

pub fn bearer(_: &App, request: &Request, _: &[&str]) -> Reply {
    Ok(match request.header("Authorization").and_then(|header| header.strip_prefix("Bearer ")) {
        Some(token) => welcome("token", token),
        None => Response::html("").with_code(401).with_header("WWW-Authenticate", "Bearer"),
    })
}

/// Counts down the uses that a nonce has left.
fn next_stale_after(value: &str) -> String {
    match Integer::parse(value) {
        None => "never".to_string(),
        Some(count) if count.is_negative || count.digits == "0" => {
            let next = Integer { is_negative: false, digits: count.digits };
            format!("-{}", incremented(&next.digits))
        }
        Some(count) => count.decremented(),
    }
}

fn incremented(digits: &str) -> String {
    let mut out: Vec<u8> = digits.bytes().collect();
    for digit in out.iter_mut().rev() {
        if *digit < b'9' {
            *digit += 1;
            return String::from_utf8_lossy(&out).to_string();
        }
        *digit = b'0';
    }
    format!("1{}", String::from_utf8_lossy(&out))
}

/// Digest authentication, with cookies that carry its state from one request to the next. The path
/// has the kind of protection, the user and the password, and maybe the algorithm and how many
/// requests a nonce is good for.
pub fn digest(_: &App, request: &Request, values: &[&str]) -> Reply {
    let (user, password) = (values[1], values[2]);
    let algorithm = match values.get(3) {
        Some(&name) if name == "SHA-256" || name == "SHA-512" => name,
        _ => "MD5",
    };
    let stale_after = values.get(4).copied().unwrap_or("never");
    let qop = match values[0] {
        "none" => Some(""),
        qop if qop == "auth" || qop == "auth-int" => Some(qop),
        _ => None,
    };
    let needs_cookies = request.args()?.get("require-cookie").map_or(false, |value| {
        ["1", "t", "true"].contains(&value.to_lowercase().as_str())
    });
    let attributes = CookieAttributes::new(request.is_secure());

    let given = credentials(request)?.filter(|given| given.scheme == "digest");
    let has_cookies = request.header("Cookie").is_some();
    let given = given.filter(|_| has_cookies || !needs_cookies);
    let Some(given) = given else {
        let mut response = challenge(request, qop, algorithm, false);
        response.set_cookie("stale_after", stale_after, &attributes)?;
        response.set_cookie("fake", "fake_value", &attributes)?;
        return Ok(response);
    };

    let cookies = request.cookies()?;
    let cookie = |name: &str| {
        cookies.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    };
    if needs_cookies && cookie("fake") != Some("fake_value") {
        let errors = Json::List(vec![json::text("missing cookie set on challenge")]);
        let mut response = Response::json(&json::object(vec![("errors", errors)])).with_code(403);
        response.set_cookie("fake", "fake_value", &attributes)?;
        return Ok(response);
    }

    let nonce = given.value("nonce").ok_or(INTERNAL)?;
    let is_stale = cookie("last_nonce") == Some(nonce) || cookie("stale_after") == Some("0");
    if is_stale || !is_valid(request, &given, user, password)? {
        let mut response = challenge(request, qop, algorithm, is_stale);
        response.set_cookie("stale_after", stale_after, &attributes)?;
        response.set_cookie("last_nonce", nonce, &attributes)?;
        response.set_cookie("fake", "fake_value", &attributes)?;
        return Ok(response);
    }
    let mut response = welcome("user", user);
    response.set_cookie("fake", "fake_value", &attributes)?;
    if let Some(left) = cookie("stale_after").filter(|left| !left.is_empty()) {
        response.set_cookie("stale_after", &next_stale_after(left), &attributes)?;
    }
    Ok(response)
}
