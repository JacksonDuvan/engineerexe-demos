//! Pages and fixed documents: the Swagger UI landing page, templates,
//! images, /json, /xml, robots.txt, links and base64.

use std::path::Path as FsPath;

use axum::extract::{Path, State};
use axum::response::Response;
use base64::engine::{general_purpose::GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use minijinja::value::Kwargs;
use minijinja::{context, Environment, Error, ErrorKind};
use serde_json::json;

use crate::http::{check_methods, html, jsonify, response, status, Req, GET, HTML_UTF8, TEXT_UTF8};
use crate::status::status_code;
use crate::AppState;

const ROBOT_TXT: &str = "User-agent: *\nDisallow: /deny\n";

pub const ANGRY_ASCII: &str = r#"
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

const STATUS_REFUSAL: &str =
    "invalid status: use a code from 200 to 599 that allows a body (not 204, 205 or 3xx)\n";

/// Flask endpoint names and their rules, for `url_for` in templates.
const ENDPOINTS: &[(&str, &str)] = &[
    // core.py routes view_landing_page at /legacy (/ is flasgger's page).
    ("view_landing_page", "/legacy"),
    ("view_origin", "/ip"),
    ("view_uuid", "/uuid"),
    ("view_user_agent", "/user-agent"),
    ("view_headers", "/headers"),
    ("view_get", "/get"),
    ("view_post", "/post"),
    ("view_anything", "/anything"),
    ("view_forms_post", "/forms/post"),
    ("view_cookies", "/cookies"),
    ("set_cookies", "/cookies/set"),
    ("delete_cookies", "/cookies/delete"),
    ("decode_base64", "/base64/<value>"),
    ("absolute_redirect_n_times", "/absolute-redirect/<n>"),
    ("relative_redirect_n_times", "/relative-redirect/<n>"),
    ("redirect_n_times", "/redirect/<n>"),
    ("redirect_to", "/redirect-to"),
    ("basic_auth", "/basic-auth/<user>/<passwd>"),
    ("hidden_basic_auth", "/hidden-basic-auth/<user>/<passwd>"),
    ("digest_auth", "/digest-auth/<qop>/<user>/<passwd>/<algorithm>/<stale_after>"),
    ("cache", "/cache"),
    ("cache_control", "/cache/<value>"),
    ("etag", "/etag/<etag>"),
    ("delay_response", "/delay/<delay>"),
    ("drip", "/drip"),
    ("encoding", "/encoding/utf8"),
    ("image", "/image"),
    ("image_jpeg", "/image/jpeg"),
    ("image_png", "/image/png"),
    ("image_svg", "/image/svg"),
    ("image_webp", "/image/webp"),
    ("links", "/links/<n>"),
    ("random_bytes", "/bytes/<n>"),
    ("stream_random_bytes", "/stream-bytes/<n>"),
    ("range_request", "/range/<numbytes>"),
    ("response_headers", "/response-headers"),
    ("stream_n_messages", "/stream/<n>"),
    ("view_status_code", "/status/<codes>"),
    ("view_brotli_encoded_content", "/brotli"),
    ("view_deflate_encoded_content", "/deflate"),
    ("view_gzip_encoded_content", "/gzip"),
    ("view_deny_page", "/deny"),
    ("view_html_page", "/html"),
    ("view_robots_page", "/robots.txt"),
    ("xml", "/xml"),
    ("static", "/static/<filename>"),
    ("flasgger.static", "/flasgger_static/<filename>"),
];

/// Flask's `url_for`: rule variables filled in, other arguments as a query.
/// Keyword arguments keep their call order (minijinja's preserve_order),
/// as Werkzeug builds the query in that order.
fn url_for(endpoint: &str, kwargs: Kwargs) -> Result<String, Error> {
    let rule = ENDPOINTS
        .iter()
        .find(|(name, _)| *name == endpoint)
        .map(|(_, rule)| *rule)
        .ok_or_else(|| Error::new(ErrorKind::InvalidOperation, format!("no endpoint {endpoint}")))?;
    let mut path = rule.to_string();
    let mut query = Vec::new();
    for key in kwargs.args() {
        let value: minijinja::Value = kwargs.get(key)?;
        let text = value.to_string();
        let placeholder = format!("<{key}>");
        if path.contains(&placeholder) {
            path = path.replace(&placeholder, &crate::util::quote(&text, "!$&'()*+,/:;=@"));
        } else {
            // Werkzeug's _urlencode: quote_plus with these characters kept.
            let plus = |s: &str| crate::util::quote(s, "!$'()*,/:;?@ ").replace(' ', "+");
            query.push(format!("{}={}", plus(key), plus(&text)));
        }
    }
    if !query.is_empty() {
        path.push('?');
        path.push_str(&query.join("&"));
    }
    Ok(path)
}

pub fn template_env(resources: &FsPath) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_loader(minijinja::path_loader(resources.join("templates")));
    // Escape as MarkupSafe does (minijinja's HTML escaping also escapes "/").
    env.set_formatter(|out, state, value| {
        if state.auto_escape() != minijinja::AutoEscape::None && !value.is_safe() {
            if let Some(text) = value.as_str() {
                return out.write_str(&crate::util::escape_markup(text)).map_err(Error::from);
            }
        }
        minijinja::escape_formatter(out, state, value)
    });
    env.add_function("url_for", url_for);
    env.add_global("tracking_enabled", std::env::var_os("HTTPBIN_TRACKING").is_some());
    env
}

fn render(app: &AppState, name: &str, ctx: minijinja::Value) -> Response {
    match app.templates.get_template(name).and_then(|t| t.render(ctx)) {
        Ok(body) => html(body),
        Err(e) => {
            eprintln!("template {name}: {e:#}");
            crate::http::internal_error()
        }
    }
}

pub async fn index(State(app): State<AppState>, req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    // APIDocsView: ?json=<anything non-empty> answers the spec list as JSON.
    if req.arg("json").is_some_and(|v| !v.is_empty()) {
        return jsonify(&json!({
            "specs": [{
                "url": "/spec.json",
                "title": "API Spec 1",
                "name": null,
                "version": "0.0.1",
                "endpoint": "spec",
            }],
            "urls": [],
            "title": "httpbin.org",
        }));
    }
    let ctx = context! {
        title => "httpbin.org",
        specs => vec![context! { url => "/spec.json" }],
        config => context! {},
    };
    render(&app, "flasgger/index.html", ctx)
}

pub async fn legacy(State(app): State<AppState>, req: Req) -> Response {
    check_methods(&req, GET).unwrap_or_else(|| render(&app, "index.html", context! {}))
}

pub async fn forms_post(State(app): State<AppState>, req: Req) -> Response {
    check_methods(&req, GET).unwrap_or_else(|| render(&app, "forms-post.html", context! {}))
}

pub async fn spec(req: Req) -> Response {
    check_methods(&req, GET)
        .unwrap_or_else(|| response(200, "application/json", include_str!("spec.json")))
}

/// The ?status=N a fixed-content view may answer with: 200 to 599 where a
/// body is allowed, written plainly.
pub fn servable_status(value: &str) -> Option<u16> {
    if value.is_empty() || value.len() > 3 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let code: u16 = value.parse().ok()?;
    if code.to_string() != value
        || !(200..=599).contains(&code)
        || code == 204
        || code == 205
        || (300..400).contains(&code)
    {
        return None;
    }
    Some(code)
}

/// The `fixed_content_status` decorator.
async fn fixed_content<F>(req: &Req, view: F) -> Response
where
    F: std::future::Future<Output = Response>,
{
    if let Some(res) = check_methods(req, GET) {
        return res;
    }
    let mut code = None;
    if let Some(value) = req.arg("status") {
        match servable_status(&value) {
            Some(c) => code = Some(c),
            None => return response(400, TEXT_UTF8, STATUS_REFUSAL),
        }
    }
    let mut res = view.await;
    if let Some(c) = code {
        if res.status() == 200 {
            *res.status_mut() = status(c);
        }
    }
    res
}

pub async fn html_page(State(app): State<AppState>, req: Req) -> Response {
    fixed_content(&req, async { render(&app, "moby.html", context! {}) }).await
}

pub async fn utf8(State(app): State<AppState>, req: Req) -> Response {
    fixed_content(&req, async { render(&app, "UTF-8-demo.txt", context! {}) }).await
}

pub async fn xml(State(app): State<AppState>, req: Req) -> Response {
    fixed_content(&req, async {
        let mut res = render(&app, "sample.xml", context! {});
        crate::http::set_header(&mut res, "content-type", "application/xml");
        res
    })
    .await
}

pub async fn robots(req: Req) -> Response {
    fixed_content(&req, async { response(200, "text/plain", ROBOT_TXT) }).await
}

pub async fn deny(req: Req) -> Response {
    fixed_content(&req, async { response(200, "text/plain", ANGRY_ASCII) }).await
}

pub async fn json(req: Req) -> Response {
    fixed_content(&req, async {
        jsonify(&json!({
            "slideshow": {
                "title": "Sample Slide Show",
                "date": "date of publication",
                "author": "Yours Truly",
                "slides": [
                    {"type": "all", "title": "Wake up to WonderWidgets!"},
                    {
                        "type": "all",
                        "title": "Overview",
                        "items": [
                            "Why <em>WonderWidgets</em> are great",
                            "Who <em>buys</em> WonderWidgets"
                        ]
                    }
                ]
            }
        }))
    })
    .await
}

async fn image_file(app: &AppState, file: &str, content_type: &str) -> Response {
    match tokio::fs::read(app.resources.join("templates/images").join(file)).await {
        Ok(data) => response(200, content_type, data),
        Err(_) => crate::http::internal_error(),
    }
}

pub async fn image_png(State(app): State<AppState>, req: Req) -> Response {
    fixed_content(&req, image_file(&app, "pig_icon.png", "image/png")).await
}

pub async fn image_jpeg(State(app): State<AppState>, req: Req) -> Response {
    fixed_content(&req, image_file(&app, "jackal.jpg", "image/jpeg")).await
}

pub async fn image_webp(State(app): State<AppState>, req: Req) -> Response {
    fixed_content(&req, image_file(&app, "wolf_1.webp", "image/webp")).await
}

pub async fn image_svg(State(app): State<AppState>, req: Req) -> Response {
    fixed_content(&req, image_file(&app, "svg_logo.svg", "image/svg+xml")).await
}

/// An image of the type the Accept header asks for.
pub async fn image(State(app): State<AppState>, req: Req) -> Response {
    let accept = req.env_header("accept");
    fixed_content(&req, async {
        let Some(accept) = accept else {
            return image_file(&app, "pig_icon.png", "image/png").await;
        };
        let accept = accept.to_lowercase();
        if accept.contains("image/webp") {
            image_file(&app, "wolf_1.webp", "image/webp").await
        } else if accept.contains("image/svg+xml") {
            image_file(&app, "svg_logo.svg", "image/svg+xml").await
        } else if accept.contains("image/jpeg") {
            image_file(&app, "jackal.jpg", "image/jpeg").await
        } else if accept.contains("image/png")
            || accept.contains("image/*")
            || crate::status::accepts_any_type(&accept)
        {
            image_file(&app, "pig_icon.png", "image/png").await
        } else {
            status_code(406)
        }
    })
    .await
}

/// A Flask `<int:...>` path segment: ASCII digits only, otherwise a 404.
pub fn int_segment(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

pub async fn links(Path(n): Path<String>, req: Req) -> Response {
    let Some(n) = int_segment(&n) else { return crate::http::error_page(404) };
    check_methods(&req, GET).unwrap_or_else(|| crate::http::redirect(&format!("/links/{n}/0")))
}

pub async fn link_page(Path((n, offset)): Path<(String, String)>, req: Req) -> Response {
    let (Some(n), Some(offset)) = (int_segment(&n), int_segment(&offset)) else {
        return crate::http::error_page(404);
    };
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let n = n.clamp(1, 200);
    let mut page = String::from("<html><head><title>Links</title></head><body>");
    for i in 0..n {
        if i == offset {
            page.push_str(&format!("{i} "));
        } else {
            page.push_str(&format!("<a href='/links/{n}/{i}'>{i}</a> "));
        }
    }
    page.push_str("</body></html>");
    response(200, HTML_UTF8, page)
}

/// `base64.urlsafe_b64decode`: characters outside the alphabet are
/// dropped, padding is required.
fn urlsafe_b64decode(value: &str) -> Option<Vec<u8>> {
    let cleaned: String = value
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
        .collect();
    let data = cleaned.split_once('=').map_or(cleaned.as_str(), |(d, _)| d);
    let padded = cleaned.len() >= data.len() + (4 - data.len() % 4) % 4;
    if data.len() % 4 == 1 || !padded {
        return None;
    }
    let engine = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    engine.decode(data).ok()
}

pub async fn base64(Path(value): Path<String>, req: Req) -> Response {
    if let Some(res) = check_methods(&req, GET) {
        return res;
    }
    let decoded = urlsafe_b64decode(&value)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_else(|| "Incorrect Base64 data try: SFRUUEJJTiBpcyBhd2Vzb21l".to_string());
    response(200, TEXT_UTF8, decoded)
}
