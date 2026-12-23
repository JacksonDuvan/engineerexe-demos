//! The application: its routes, and what Flask does around the views.

use crate::json::Json;
use crate::pages::Pages;
use crate::redirect_targets::parse_allowed_domains;
use crate::request::Request;
use crate::response::{Body, HttpError, INTERNAL, Reply, Response, error_page};
use crate::text::{from_latin1, quote, quote_plus};
use crate::urls::iri_to_uri;
use crate::views::{self, ROUTES};
use std::env;
use std::io;
use std::path::PathBuf;

pub struct App {
    /// The original's folder, with the templates and static files.
    pub folder: PathBuf,
    pub pages: Pages,
    pub spec: Json,
    pub allowed_domains: Vec<String>,
}

pub type View = fn(&App, &Request, &[&str]) -> Reply;

pub struct Route {
    /// As in Flask: `<name>` is a segment, `<int:name>` a number and `<path:name>` the rest.
    pub rule: &'static str,
    pub methods: &'static [&'static str],
    pub endpoint: &'static str,
    pub view: View,
}

impl Route {
    /// The values of the rule's variables, if the path fits it.
    fn matches<'a>(&self, path: &'a str) -> Option<Vec<&'a str>> {
        let mut values = Vec::new();
        // What is left of the path, or `None` after its last segment.
        let mut rest = Some(path);
        for part in self.rule.split('/') {
            let left = rest?;
            if part.starts_with("<path:") {
                let is_path = !left.is_empty() && !left.starts_with('/');
                values.push(left);
                return if is_path { Some(values) } else { None };
            }
            let segment = match left.split_once('/') {
                Some((segment, after)) => {
                    rest = Some(after);
                    segment
                }
                None => {
                    rest = None;
                    left
                }
            };
            if !part.starts_with('<') {
                if part != segment {
                    return None;
                }
                continue;
            }
            let is_number = segment.bytes().all(|byte| byte.is_ascii_digit());
            if segment.is_empty() || part.starts_with("<int:") && !is_number {
                return None;
            }
            values.push(segment);
        }
        if rest.is_none() { Some(values) } else { None }
    }
}

/// Flask's `url_for`, with the values that the rule doesn't have as a query.
pub fn url_for(endpoint: &str, values: &[(String, String)]) -> Option<String> {
    let mut query: Vec<&(String, String)> = values.iter().collect();
    let route = ROUTES
        .iter()
        .filter(|route| route.endpoint == endpoint)
        .find(|route| route.rule.split('/').filter_map(variable).all(|name| has(values, name)))?;
    let parts: Vec<String> = route
        .rule
        .split('/')
        .map(|part| {
            let Some(name) = variable(part) else { return part.to_string() };
            query.retain(|(key, _)| key != name);
            let value = values.iter().find(|(key, _)| key == name).map_or("", |(_, value)| value.as_str());
            quote(value.as_bytes(), "!$&'()*+,/:;=@")
        })
        .collect();
    let mut url = parts.join("/");
    let safe = "!$'()*,/:;?@";
    let fields: Vec<String> = query
        .iter()
        .map(|(key, value)| format!("{}={}", quote_plus(key, safe), quote_plus(value, safe)))
        .collect();
    if !fields.is_empty() {
        url.push('?');
        url.push_str(&fields.join("&"));
    }
    Some(url)
}

fn has(values: &[(String, String)], name: &str) -> bool {
    values.iter().any(|(key, _)| key == name)
}

/// The name in `<name>` or `<int:name>`.
fn variable(part: &str) -> Option<&str> {
    let inner = part.strip_prefix('<')?.strip_suffix('>')?;
    Some(inner.split_once(':').map_or(inner, |(_, name)| name))
}

/// The answer to a path: a view with its values, or the methods that the path does have.
enum Match<'a> {
    Found(&'static Route, Vec<&'a str>),
    WrongMethod(&'static Route),
    Nothing,
}

fn find_route<'a>(path: &'a str, method: &str) -> Match<'a> {
    for route in ROUTES {
        if let Some(values) = route.matches(path) {
            let is_allowed = route.methods.contains(&method)
                || method == "OPTIONS"
                || method == "HEAD" && route.methods.contains(&"GET");
            return if is_allowed { Match::Found(route, values) } else { Match::WrongMethod(route) };
        }
    }
    Match::Nothing
}

fn allowed_methods(route: &Route) -> String {
    let mut methods = route.methods.to_vec();
    if methods.contains(&"GET") {
        methods.push("HEAD");
    }
    methods.push("OPTIONS");
    methods.join(", ")
}

/// Removes one slash of each pair, as Werkzeug does before it gives up on a path.
fn merge_slashes(path: &str) -> String {
    path.replace("//", "/")
}

impl App {
    pub fn load(folder: PathBuf) -> io::Result<App> {
        let pages = Pages::load(&folder.join("templates"), env::var("HTTPBIN_TRACKING").is_ok())?;
        let domains = env::var("ALLOWED_REDIRECT_DOMAINS").unwrap_or_default();
        Ok(App {
            folder,
            pages,
            spec: views::load_spec()?,
            allowed_domains: parse_allowed_domains(&domains),
        })
    }

    fn dispatch(&self, request: &Request) -> Reply {
        // This one answers any method, before the routes are looked at.
        if request.path == "/dump/request" {
            return views::dump_request(self, request, &[]);
        }
        let mut found = find_route(&request.path, &request.method);
        let merged = merge_slashes(&request.path);
        if matches!(found, Match::Nothing) && merged != request.path {
            match find_route(&merged, &request.method) {
                Match::Found(..) => return Ok(self.redirect_to_path(request, &merged)),
                Match::WrongMethod(route) => found = Match::WrongMethod(route),
                Match::Nothing => {}
            }
        }
        match found {
            Match::Found(route, _) if request.method == "OPTIONS" => {
                Ok(Response::empty().with_header("Allow", &allowed_methods(route)))
            }
            Match::Found(route, values) => (route.view)(self, request, &values),
            Match::WrongMethod(route) => {
                Ok(error_page(HttpError(405), Some(&allowed_methods(route))))
            }
            Match::Nothing => Err(HttpError(404)),
        }
    }

    fn redirect_to_path(&self, request: &Request, path: &str) -> Response {
        let mut url = format!(
            "{}://{}{}",
            request.scheme,
            request.host.to_lowercase(),
            quote(path.as_bytes(), "!$&'()*+,/:;=@")
        );
        if !request.query.is_empty() {
            url.push('?');
            url.push_str(&from_latin1(&request.query));
        }
        Response::redirect(308, &url)
    }

    /// Answers a request. `None` is a failure outside of the views, which the server reports.
    pub fn handle(&self, request: &Request) -> Option<Response> {
        let mut response = match self.dispatch(request) {
            Ok(response) if has_line_breaks(&response) => error_page(INTERNAL, None),
            Ok(response) => response,
            Err(error) => error_page(error, None),
        };
        add_common_headers(request, &mut response);
        prepare(&mut response)?;
        Some(response)
    }
}

/// Werkzeug refuses line breaks when a header is set.
fn has_line_breaks(response: &Response) -> bool {
    response.headers.0.iter().any(|(_, value)| value.contains('\r') || value.contains('\n'))
}

fn add_common_headers(request: &Request, response: &mut Response) {
    let headers = &mut response.headers;
    headers.set("Access-Control-Allow-Origin", request.header("Origin").unwrap_or("*"));
    headers.set("Access-Control-Allow-Credentials", "true");
    headers.set("Access-Control-Expose-Headers", "WWW-Authenticate");
    if request.method == "OPTIONS" {
        headers.set("Access-Control-Allow-Methods", "GET, POST, PUT, DELETE, PATCH, OPTIONS");
        headers.set("Access-Control-Max-Age", "3600");
        if let Some(names) = request.header("Access-Control-Request-Headers") {
            headers.set("Access-Control-Allow-Headers", names);
        }
    }
    headers.set("X-Content-Type-Options", "nosniff");
}

/// Werkzeug's last changes: URLs in ASCII, and only the headers that fit the status.
fn prepare(response: &mut Response) -> Option<()> {
    for name in ["Location", "Content-Location"] {
        if let Some(url) = response.headers.get(name) {
            let url = iri_to_uri(url)?;
            response.headers.set(name, &url);
        }
    }
    match response.code {
        100..=199 | 204 => response.headers.remove("Content-Length"),
        304 => {
            const ENTITY_HEADERS: [&str; 8] = [
                "allow",
                "content-encoding",
                "content-language",
                "content-length",
                "content-md5",
                "content-range",
                "content-type",
                "last-modified",
            ];
            response.headers.0.retain(|(name, _)| {
                !ENTITY_HEADERS.contains(&name.to_ascii_lowercase().as_str())
            });
        }
        _ => {
            if let (None, Body::Full(body)) = (response.headers.get("Content-Length"), &response.body) {
                let length = body.len().to_string();
                response.headers.add("Content-Length", &length);
            }
        }
    }
    Some(())
}
