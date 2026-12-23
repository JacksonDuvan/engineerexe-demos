//! httpbin's views, and the routes that lead to them.

mod auth;
mod bodies;
mod cookie_jar;
mod echo;
mod redirects;
mod statuses;

use crate::app::{App, Route, View};
use crate::json::{self, Json};
use crate::pages::{self, oauth_redirect};
use crate::request::Request;
use crate::response::{PLAIN, Reply, Response};
use crate::text::Integer;
use std::io;

pub use echo::dump_request;

const GET: &[&str] = &["GET"];
const AUTH: &[&str] = &["GET", "POST", "PUT", "DELETE", "PATCH", "TRACE"];
const ECHO: &[&str] = &["GET", "POST", "PUT", "DELETE", "PATCH", "TRACE", "QUERY"];

const fn route(
    rule: &'static str,
    methods: &'static [&'static str],
    endpoint: &'static str,
    view: View,
) -> Route {
    Route { rule, methods, endpoint, view }
}

pub const ROUTES: &[Route] = &[
    route("/", GET, "flasgger.apidocs", |app, request, _| app.pages.documentation(request)),
    route("/legacy", GET, "view_landing_page", |app, _, _| Ok(app.pages.landing())),
    route("/spec.json", GET, "flasgger.spec", |app, _, _| Ok(Response::json(&app.spec))),
    route("/oauth2-redirect.html", GET, "flasgger.oauth_redirect", |_, _, _| Ok(oauth_redirect())),
    route("/apidocs/index.html", GET, "flasgger.index", |_, _, _| Ok(Response::redirect(302, "/"))),
    route("/flasgger_static/<path:filename>", GET, "flasgger.static", |app, request, values| {
        pages::static_file(request, &app.folder.join("static/swagger-ui"), values[0])
    }),
    route("/static/<path:filename>", GET, "static", |app, request, values| {
        pages::static_file(request, &app.folder.join("static"), values[0])
    }),
    route("/html", GET, "view_html_page", |app, request, _| {
        statuses::fixed(request, || Ok(app.pages.book()))
    }),
    route("/robots.txt", GET, "view_robots_page", |_, request, _| {
        statuses::fixed(request, || Ok(plain_page(ROBOTS)))
    }),
    route("/deny", GET, "view_deny_page", |_, request, _| {
        statuses::fixed(request, || Ok(plain_page(ANGRY_FACE)))
    }),
    route("/ip", GET, "view_origin", echo::ip),
    route("/uuid", GET, "view_uuid", echo::uuid),
    route("/headers", GET, "view_headers", echo::headers),
    route("/user-agent", GET, "view_user_agent", echo::user_agent),
    route("/get", GET, "view_get", echo::get),
    route("/dump/request", ECHO, "view_dump_request", dump_request),
    route("/anything", ECHO, "view_anything", echo::anything),
    route("/anything/<path:anything>", ECHO, "view_anything", echo::anything),
    route("/post", &["POST"], "view_post", echo::with_body),
    route("/put", &["PUT"], "view_put", echo::with_body),
    route("/patch", &["PATCH"], "view_patch", echo::with_body),
    route("/delete", &["DELETE"], "view_delete", echo::with_body),
    route("/gzip", GET, "view_gzip_encoded_content", echo::gzip),
    route("/deflate", GET, "view_deflate_encoded_content", echo::deflate),
    route("/brotli", GET, "view_brotli_encoded_content", echo::brotli),
    route("/zstd", GET, "view_zstd_encoded_content", echo::zstd),
    route("/redirect/<int:n>", GET, "redirect_n_times", redirects::redirect),
    route("/redirect-to", AUTH, "redirect_to", redirects::redirect_to),
    route("/relative-redirect/<int:n>", GET, "relative_redirect_n_times", redirects::relative),
    route("/absolute-redirect/<int:n>", GET, "absolute_redirect_n_times", redirects::absolute),
    route("/stream/<int:n>", GET, "stream_n_messages", bodies::stream_messages),
    route("/status/<codes>", AUTH, "view_status_code", statuses::status),
    route("/status/<codes>/<path:rest>", AUTH, "view_status_code", statuses::status),
    route("/response-headers", &["GET", "POST"], "response_headers", statuses::response_headers),
    route("/cookies", GET, "view_cookies", cookie_jar::show),
    route("/forms/post", GET, "view_forms_post", |app, _, _| Ok(app.pages.form())),
    route("/cookies/set/<name>/<value>", GET, "set_cookie", cookie_jar::set_one),
    route("/cookies/set", GET, "set_cookies", cookie_jar::set),
    route("/cookies/delete", GET, "delete_cookies", cookie_jar::delete),
    route("/basic-auth/<user>/<passwd>", AUTH, "basic_auth", auth::basic),
    route("/hidden-basic-auth/<user>/<passwd>", AUTH, "hidden_basic_auth", auth::hidden_basic),
    route("/bearer", AUTH, "bearer_auth", auth::bearer),
    route("/digest-auth/<qop>/<user>/<passwd>", AUTH, "digest_auth_md5", auth::digest),
    route("/digest-auth/<qop>/<user>/<passwd>/<algorithm>", AUTH, "digest_auth_nostale", auth::digest),
    route(
        "/digest-auth/<qop>/<user>/<passwd>/<algorithm>/<stale_after>",
        AUTH,
        "digest_auth",
        auth::digest,
    ),
    route("/delay/<delay>", ECHO, "delay_response", bodies::delay),
    route("/drip", GET, "drip", bodies::drip),
    route("/base64/<value>", GET, "decode_base64", bodies::decode_base64),
    route("/cache", GET, "cache", statuses::cache),
    route("/etag/<etag>", GET, "etag", statuses::etag),
    route("/cache/<int:value>", GET, "cache_control", statuses::cache_control),
    route("/encoding/utf8", GET, "encoding", |app, request, _| {
        statuses::fixed(request, || Ok(app.pages.demo()))
    }),
    route("/bytes/<int:n>", GET, "random_bytes", bodies::random_bytes),
    route("/stream-bytes/<int:n>", GET, "stream_random_bytes", bodies::stream_random_bytes),
    route("/range/<int:numbytes>", GET, "range_request", bodies::range),
    route("/links/<int:n>/<int:offset>", GET, "link_page", bodies::link_page),
    route("/links/<int:n>", GET, "links", |_, _, values| {
        Ok(Response::redirect(302, &format!("/links/{}/0", canonical(values[0]))))
    }),
    route("/image", GET, "image", bodies::image),
    route("/image/png", GET, "image_png", |app, request, _| {
        statuses::fixed(request, || bodies::png(app))
    }),
    route("/image/jpeg", GET, "image_jpeg", |app, request, _| {
        statuses::fixed(request, || bodies::jpeg(app))
    }),
    route("/image/webp", GET, "image_webp", |app, request, _| {
        statuses::fixed(request, || bodies::webp(app))
    }),
    route("/image/svg", GET, "image_svg", |app, request, _| {
        statuses::fixed(request, || bodies::svg(app))
    }),
    route("/xml", GET, "xml", |app, request, _| statuses::fixed(request, || Ok(app.pages.slides()))),
    route("/json", GET, "a_json_endpoint", |_, request, _| {
        statuses::fixed(request, || Ok(Response::json(&slide_show())))
    }),
];

const ROBOTS: &str = "User-agent: *\nDisallow: /deny\n";

const ANGRY_FACE: &str = r#"
          .-''''''-.
        .' _      _ '.
       /   O      O   \
      :                :
      |                |
      :       __       :
       \  .-"`  `"-.  /
        '.          .'
          '-......-'
     YOU SHOULDN'T BE HERE
"#;

pub fn load_spec() -> io::Result<Json> {
    json::parse(include_str!("spec.json")).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
}

fn plain_page(text: &str) -> Response {
    Response::new(200, "text/plain", text.as_bytes().to_vec())
}

fn plain_error(code: i64, text: &str) -> Response {
    Response::new(code, PLAIN, text.as_bytes().to_vec())
}

/// httpbin's `error_response`.
fn json_error(detail: &str) -> Response {
    let body = json::object(vec![
        ("status_code", Json::Number("400".to_string())),
        ("error", json::text("Bad Request")),
        ("detail", json::text(detail)),
    ]);
    let mut text = body.pretty_unsorted();
    text.push(b'\n');
    Response::new(400, "application/json", text)
}

/// The number of a path without its leading zeros.
fn canonical(digits: &str) -> String {
    Integer::parse(digits).map_or(String::new(), |number| number.to_string())
}

/// The number of a path, or the largest one there is.
fn number(digits: &str) -> i64 {
    Integer::parse(digits).map_or(0, |number| number.clamped())
}

fn is_true(value: &str) -> bool {
    value == "1" || value.to_lowercase() == "true"
}

fn slide_show() -> Json {
    let slide = |title: &str, items: Option<Vec<Json>>| {
        let mut fields = vec![("type", json::text("all")), ("title", json::text(title))];
        if let Some(items) = items {
            fields.push(("items", Json::List(items)));
        }
        json::object(fields)
    };
    let items = vec![
        json::text("Why <em>WonderWidgets</em> are great"),
        json::text("Who <em>buys</em> WonderWidgets"),
    ];
    json::object(vec![(
        "slideshow",
        json::object(vec![
            ("title", json::text("Sample Slide Show")),
            ("date", json::text("date of publication")),
            ("author", json::text("Yours Truly")),
            (
                "slides",
                Json::List(vec![
                    slide("Wake up to WonderWidgets!", None),
                    slide("Overview", Some(items)),
                ]),
            ),
        ]),
    )])
}
