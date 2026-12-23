//! Views that send the client elsewhere.

use super::{canonical, json_error, plain_error};
use crate::app::App;
use crate::forms::parse_query;
use crate::json::quoted;
use crate::redirect_targets::{forbidden_message, is_allowed, unsafe_target};
use crate::request::Request;
use crate::response::{HttpError, INTERNAL, Reply, Response};
use crate::text::Integer;

/// The path of the next redirect in a chain of them.
fn next_path(kind: &str, count: &str) -> Result<String, HttpError> {
    match canonical(count).as_str() {
        "0" | "" => Err(INTERNAL),
        "1" => Ok("/get".to_string()),
        _ => {
            let count = Integer::parse(count).ok_or(INTERNAL)?;
            Ok(format!("/{}-redirect/{}", kind, count.decremented()))
        }
    }
}

pub fn redirect(app: &App, request: &Request, values: &[&str]) -> Reply {
    let next = next_path("relative", values[0])?;
    let is_absolute =
        request.args()?.get("absolute").map_or(false, |value| value.to_lowercase() == "true");
    if is_absolute { absolute(app, request, values) } else { Ok(Response::redirect(302, &next)) }
}

pub fn relative(_: &App, _: &Request, values: &[&str]) -> Reply {
    let next = next_path("relative", values[0])?;
    Ok(Response::html("").with_code(302).with_header("Location", &next))
}

pub fn absolute(_: &App, request: &Request, values: &[&str]) -> Reply {
    let next = next_path("absolute", values[0])?;
    let url = format!("{}://{}{}", request.scheme, request.host.to_lowercase(), next);
    Ok(Response::redirect(302, &url))
}

/// An argument of `/redirect-to`, in any case, from the query or else from a form.
fn argument(request: &Request, name: &str) -> Result<String, HttpError> {
    if let Some(value) = request.args()?.get_any_case(name) {
        return Ok(value.to_string());
    }
    let media_type = request.media_type();
    let is_form = ["application/x-www-form-urlencoded", "multipart/form-data"].contains(&media_type.as_str());
    let find = |fields: &mut dyn Iterator<Item = (&str, &str)>| {
        Iterator::find(&mut &mut *fields, |(key, _)| key.to_lowercase() == name)
            .map_or(String::new(), |(_, value)| value.to_string())
    };
    if request.method == "GET" || request.method == "HEAD" {
        Ok(String::new())
    } else if is_form {
        Ok(find(&mut request.form()?.all_items()))
    } else if media_type == "application/x-url-encoded" {
        // An old name for the same kind of form, which the framework doesn't know.
        let fields = parse_query(&String::from_utf8_lossy(request.whole_body()?));
        Ok(find(&mut fields.iter().map(|(key, value)| (key.as_str(), value.as_str()))))
    } else {
        Ok(String::new())
    }
}

/// An integer without blanks or underscores that fits in 64 bits, or what is wrong with it.
fn parse_code(text: &str) -> Result<i64, String> {
    let digits = text.strip_prefix('-').or(text.strip_prefix('+')).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("parsing {}: invalid syntax", quoted(text)));
    }
    text.parse().map_err(|_| format!("parsing {}: value out of range", quoted(text)))
}

pub fn redirect_to(app: &App, request: &Request, _: &[&str]) -> Reply {
    let target = argument(request, "url")?;
    if target.is_empty() {
        return Ok(json_error("missing required query parameter: url"));
    }
    if let Some(reason) = unsafe_target(&target) {
        return Ok(plain_error(403, &format!("Forbidden redirect target: {}\n", reason)));
    }
    if !is_allowed(&target, &app.allowed_domains) {
        return Ok(plain_error(403, &forbidden_message(&app.allowed_domains)));
    }
    let mut code = 302;
    let wanted = argument(request, "status_code")?;
    if !wanted.is_empty() {
        match parse_code(&wanted) {
            Ok(wanted) if (300..400).contains(&wanted) => code = wanted,
            Ok(_) => {}
            Err(error) => return Ok(json_error(&format!("invalid status code: {}", error))),
        }
    }
    Ok(Response::html("").with_code(code).with_header("Location", &target))
}
