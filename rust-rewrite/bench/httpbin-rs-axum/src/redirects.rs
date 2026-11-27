//! Redirect endpoints.

use axum::extract::{Path, State};
use axum::response::Response;

use crate::formats::int_segment;
use crate::http::{
    check_methods, error_page, error_response, external_url, html, internal_error, parse_qs,
    redirect, response, set_header, Req, GET, TEXT_UTF8,
};
use crate::targets::{forbidden_redirect_message, redirect_allowed, unsafe_redirect_target};
use crate::util::json_quote;
use crate::AppState;

const REDIRECT_TO_METHODS: &[&str] = &["GET", "POST", "PUT", "DELETE", "PATCH", "TRACE"];

/// A positive `<int:n>` segment, after the method check: Flask answers 404
/// for a non-number, 405 for another method, and 500 for 0 (the view
/// asserts n > 0).
fn positive(n: &str, req: &Req) -> Result<u64, Response> {
    let n = int_segment(n).ok_or_else(|| error_page(404))?;
    if let Some(res) = check_methods(req, GET) {
        return Err(res);
    }
    if n == 0 {
        return Err(internal_error());
    }
    Ok(n)
}

/// A bare 302 with a Location, as `make_response("")` builds it.
fn location_only(location: &str) -> Response {
    let mut res = html("");
    *res.status_mut() = crate::http::status(302);
    set_header(&mut res, "location", location);
    res
}

pub async fn redirect_n_times(Path(n): Path<String>, req: Req) -> Response {
    let n = match positive(&n, &req) {
        Ok(n) => n,
        Err(res) => return res,
    };
    let absolute = req.arg("absolute").unwrap_or_else(|| "false".into()).to_lowercase() == "true";
    let path = if n == 1 {
        "/get".to_string()
    } else if absolute {
        format!("/absolute-redirect/{}", n - 1)
    } else {
        format!("/relative-redirect/{}", n - 1)
    };
    redirect(&if absolute { external_url(&req, &path) } else { path })
}

pub async fn relative_redirect(Path(n): Path<String>, req: Req) -> Response {
    let n = match positive(&n, &req) {
        Ok(n) => n,
        Err(res) => return res,
    };
    if n == 1 {
        location_only("/get")
    } else {
        location_only(&format!("/relative-redirect/{}", n - 1))
    }
}

pub async fn absolute_redirect(Path(n): Path<String>, req: Req) -> Response {
    let n = match positive(&n, &req) {
        Ok(n) => n,
        Err(res) => return res,
    };
    let path = if n == 1 { "/get".to_string() } else { format!("/absolute-redirect/{}", n - 1) };
    redirect(&external_url(&req, &path))
}

/// A /redirect-to parameter: from the query (any case, even empty), else
/// from a urlencoded or multipart form body, files skipped.
fn redirect_to_arg(req: &Req, name: &str) -> String {
    if let Some((_, v)) = req.args().into_iter().find(|(k, _)| k.to_lowercase() == name) {
        return v;
    }
    let mimetype = req.mimetype();
    let is_form = matches!(
        mimetype.as_str(),
        "application/x-www-form-urlencoded" | "application/x-url-encoded" | "multipart/form-data"
    );
    if matches!(req.method.as_str(), "GET" | "HEAD") || !is_form {
        return String::new();
    }
    let fields = if mimetype == "application/x-url-encoded" {
        parse_qs(&req.body)
    } else {
        req.form().fields
    };
    fields
        .into_iter()
        .find(|(k, _)| k.to_lowercase() == name)
        .map(|(_, v)| v)
        .unwrap_or_default()
}

/// `parse_integer`: a signed 64-bit decimal integer, strictly.
fn parse_integer(text: &str) -> Result<i64, String> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("parsing {}: invalid syntax", json_quote(text)));
    }
    let cleaned = text.strip_prefix('+').unwrap_or(text);
    cleaned
        .parse::<i64>()
        .map_err(|_| format!("parsing {}: value out of range", json_quote(text)))
}

pub async fn redirect_to(State(app): State<AppState>, req: Req) -> Response {
    if let Some(res) = check_methods(&req, REDIRECT_TO_METHODS) {
        return res;
    }
    let target = redirect_to_arg(&req, "url");
    if target.is_empty() {
        return error_response(400, "missing required query parameter: url");
    }
    if let Some(reason) = unsafe_redirect_target(&target) {
        return response(403, TEXT_UTF8, format!("Forbidden redirect target: {reason}\n"));
    }
    let allowed = &app.allowed_redirect_domains;
    if !redirect_allowed(&target, allowed) {
        return response(403, TEXT_UTF8, forbidden_redirect_message(allowed));
    }
    let mut code = 302;
    let status = redirect_to_arg(&req, "status_code");
    if !status.is_empty() {
        match parse_integer(&status) {
            Err(error) => return error_response(400, &format!("invalid status code: {error}")),
            Ok(value) if (300..400).contains(&value) => code = value as u16,
            Ok(_) => {}
        }
    }
    // Werkzeug sends Location through iri_to_uri (conn::finalize).
    let mut res = location_only(&target);
    *res.status_mut() = crate::http::status(code);
    res
}
