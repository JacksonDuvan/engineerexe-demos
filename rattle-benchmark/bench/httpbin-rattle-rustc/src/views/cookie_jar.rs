//! Views that show, set and delete cookies.

use super::{is_true, json_error};
use crate::app::App;
use crate::cookies::CookieAttributes;
use crate::json;
use crate::request::Request;
use crate::response::{HttpError, Reply, Response};

/// Cookies of the site's own tracking, which are hidden unless the query has `show_env`.
const TRACKING_COOKIES: [&str; 8] = [
    "_gauges_unique",
    "_gauges_unique_year",
    "_gauges_unique_month",
    "_gauges_unique_day",
    "_gauges_unique_hour",
    "__utmz",
    "__utma",
    "__utmb",
];

pub fn show(_: &App, request: &Request, _: &[&str]) -> Reply {
    let cookies = request.cookies()?;
    let shows_all = request.args()?.get("show_env").is_some();
    let shown = cookies
        .iter()
        .filter(|(name, _)| shows_all || !TRACKING_COOKIES.contains(&name.as_str()))
        .map(|(name, value)| (name.as_str(), json::text(value)))
        .collect();
    Ok(Response::json(&json::object(vec![("cookies", json::object(shown))])))
}

fn to_the_jar() -> Response {
    Response::redirect(302, "/cookies")
}

pub fn set_one(_: &App, request: &Request, values: &[&str]) -> Reply {
    let mut response = to_the_jar();
    response.set_cookie(values[0], values[1], &CookieAttributes::new(request.is_secure()))?;
    Ok(response)
}

/// The attribute in a key such as `attr[Path]`.
fn attribute_name(key: &str) -> Option<String> {
    let name = key.strip_prefix("attr[")?.strip_suffix(']')?;
    Some(name.replace('\u{130}', "i").to_lowercase())
}

/// Whether a cookie for this domain can only come back to this host.
pub fn is_own_domain(domain: &str, host: &str) -> bool {
    let bare = domain.to_lowercase();
    !host.is_empty() && bare.strip_prefix('.').unwrap_or(&bare) == host
}

/// The attributes that the query asks for, or what is wrong with them.
fn attributes(request: &Request) -> Result<Result<CookieAttributes, String>, HttpError> {
    let args = request.args()?;
    let host = request.cookie_host();
    let mut attributes = CookieAttributes::new(request.is_secure());
    for (key, values) in &args.groups {
        let Some(name) = attribute_name(key) else { continue };
        if name == "domain" {
            if let Some(domain) = values.iter().find(|domain| !is_own_domain(domain, &host)) {
                return Ok(Err(format!(
                    "attr[Domain] must be the request host \"{}\", got \"{}\"",
                    host, domain
                )));
            }
        }
        let value = values.first().map_or("", |value| value.as_str());
        let text = if value.is_empty() { None } else { Some(value.to_string()) };
        match name.as_str() {
            "domain" => attributes.domain = text,
            "path" => attributes.path = text,
            "httponly" => attributes.is_http_only = is_true(value),
            "secure" => attributes.is_secure = is_true(value),
            "samesite" => {
                let known = ["Strict", "Lax", "None"];
                let known = known.into_iter().find(|known| known.to_lowercase() == value.to_lowercase());
                attributes.same_site = known.or(attributes.same_site);
            }
            _ => {}
        }
    }
    Ok(Ok(attributes))
}

/// Applies `change` to each argument that isn't an attribute.
fn change_cookies(
    request: &Request,
    change: impl Fn(&mut Response, &str, &str, &CookieAttributes) -> Result<(), HttpError>,
) -> Reply {
    let attributes = match attributes(request)? {
        Ok(attributes) => attributes,
        Err(error) => return Ok(json_error(&error)),
    };
    let mut response = to_the_jar();
    for (key, value) in request.args()?.items() {
        if attribute_name(key).is_none() {
            change(&mut response, key, value, &attributes)?;
        }
    }
    Ok(response)
}

pub fn set(_: &App, request: &Request, _: &[&str]) -> Reply {
    change_cookies(request, |response, key, value, attributes| {
        response.set_cookie(key, value, attributes)
    })
}

pub fn delete(_: &App, request: &Request, _: &[&str]) -> Reply {
    change_cookies(request, |response, key, _, attributes| response.delete_cookie(key, attributes))
}
