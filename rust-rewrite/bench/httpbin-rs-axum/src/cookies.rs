//! Cookie endpoints.

use axum::extract::Path;
use axum::response::Response;
use serde_json::{Map, Value};

use crate::http::{
    add_header, check_methods, dump_cookie, error_response, redirect, CookieOptions, Req, GET,
};
use crate::status::{is_true_param, request_cookie_host};

const ENV_COOKIES: &[&str] = &[
    "_gauges_unique", "_gauges_unique_year", "_gauges_unique_month", "_gauges_unique_day",
    "_gauges_unique_hour", "__utmz", "__utma", "__utmb",
];

pub async fn view_cookies(req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let show_env = req.has_arg("show_env");
    let mut cookies = Map::new();
    for (name, value) in req.cookies() {
        if cookies.contains_key(&name) || (!show_env && ENV_COOKIES.contains(&name.as_str())) {
            continue;
        }
        cookies.insert(name, Value::String(value));
    }
    let mut body = Map::new();
    body.insert("cookies".into(), Value::Object(cookies));
    crate::http::jsonify(&Value::Object(body))
}

pub async fn set_cookie(Path((name, value)): Path<(String, String)>, req: Req) -> Response {
    check_methods(&req, GET).unwrap_or_else(|| {
        let mut res = redirect("/cookies");
        let options = CookieOptions::secure(req.secure_cookie());
        add_header(&mut res, "set-cookie", &dump_cookie(&name, &value, &options, false));
        res
    })
}

/// The lower-cased Name of an `attr[Name]` query parameter.
fn cookie_attribute_name(key: &str) -> Option<String> {
    let inner = key.strip_prefix("attr[")?.strip_suffix(']')?;
    Some(inner.replace('\u{130}', "i").to_lowercase())
}

/// Distinct query keys in order, each with its first value.
fn first_values(req: &Req) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in req.args() {
        if !out.iter().any(|(seen, _)| *seen == k) {
            out.push((k, v));
        }
    }
    out
}

/// Cookie attributes from the `attr[Name]` query parameters.
fn cookie_attributes(req: &Req) -> CookieOptions {
    let mut options = CookieOptions::secure(req.secure_cookie());
    for (key, value) in first_values(req) {
        match cookie_attribute_name(&key).as_deref() {
            Some("domain") => options.domain = Some(value).filter(|v| !v.is_empty()),
            Some("path") => options.path = Some(value).filter(|v| !v.is_empty()),
            Some("httponly") => options.httponly = is_true_param(&value),
            Some("secure") => options.secure = is_true_param(&value),
            Some("samesite") => {
                let lower = value.to_lowercase();
                if matches!(lower.as_str(), "strict" | "lax" | "none") {
                    options.samesite = Some(crate::util::title(&lower));
                }
            }
            _ => {}
        }
    }
    options
}

/// An `attr[Domain]` must be the request host, less one leading dot.
fn cookie_domain_error(req: &Req) -> Option<String> {
    let host = request_cookie_host(req);
    for (key, domain) in req.args() {
        if cookie_attribute_name(&key).as_deref() != Some("domain") {
            continue;
        }
        let lower = domain.to_lowercase();
        let bare = lower.strip_prefix('.').unwrap_or(&lower);
        if host.is_empty() || bare != host {
            return Some(format!(
                "attr[Domain] must be the request host \"{host}\", got \"{domain}\""
            ));
        }
    }
    None
}

fn change_cookies(req: &Req, delete: bool) -> Response {
    if let Some(res) = check_methods(req, GET) {
        return res;
    }
    if let Some(error) = cookie_domain_error(req) {
        return error_response(400, &error);
    }
    let options = cookie_attributes(req);
    let mut res = redirect("/cookies");
    for (key, value) in first_values(req) {
        if cookie_attribute_name(&key).is_none() {
            let value = if delete { "" } else { value.as_str() };
            add_header(&mut res, "set-cookie", &dump_cookie(&key, value, &options, delete));
        }
    }
    res
}

pub async fn set_cookies(req: Req) -> Response {
    change_cookies(&req, false)
}

pub async fn delete_cookies(req: Req) -> Response {
    change_cookies(&req, true)
}
