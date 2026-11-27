//! httpbin, the HTTP request and response service, ported from Flask to
//! tokio + axum.

mod auth;
mod conn;
mod cookies;
mod dynamic;
mod formats;
mod http;
mod inspect;
mod mt;
mod redirects;
mod staticfiles;
mod status;
mod targets;
mod urls;
mod util;

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use hyper_util::rt::{TokioIo, TokioTimer};
use tower::ServiceExt;
use axum::http::{HeaderValue, Method};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::any;
use axum::Router;
use percent_encoding::percent_decode_str;

use crate::http::error_page;

pub struct App {
    pub templates: minijinja::Environment<'static>,
    pub allowed_redirect_domains: BTreeSet<String>,
    pub resources: PathBuf,
}

pub type AppState = Arc<App>;

fn resources_dir() -> PathBuf {
    std::env::var_os("HTTPBIN_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../httpbin-py/httpbin"))
        })
}

fn router(app: AppState) -> Router {
    Router::new()
        .route("/", any(formats::index))
        .route("/legacy", any(formats::legacy))
        .route("/spec.json", any(formats::spec))
        .route("/forms/post", any(formats::forms_post))
        .route("/html", any(formats::html_page))
        .route("/robots.txt", any(formats::robots))
        .route("/deny", any(formats::deny))
        .route("/encoding/utf8", any(formats::utf8))
        .route("/xml", any(formats::xml))
        .route("/json", any(formats::json))
        .route("/image", any(formats::image))
        .route("/image/png", any(formats::image_png))
        .route("/image/jpeg", any(formats::image_jpeg))
        .route("/image/webp", any(formats::image_webp))
        .route("/image/svg", any(formats::image_svg))
        .route("/links/{n}", any(formats::links))
        .route("/links/{n}/{offset}", any(formats::link_page))
        .route("/base64/{value}", any(formats::base64))
        .route("/ip", any(inspect::ip))
        .route("/uuid", any(inspect::uuid))
        .route("/headers", any(inspect::headers))
        .route("/user-agent", any(inspect::user_agent))
        .route("/get", any(inspect::get))
        .route("/anything", any(inspect::anything))
        .route("/anything/{*rest}", any(inspect::anything))
        .route("/post", any(inspect::post))
        .route("/put", any(inspect::put))
        .route("/patch", any(inspect::patch))
        .route("/delete", any(inspect::delete))
        .route("/gzip", any(inspect::gzip))
        .route("/deflate", any(inspect::deflate))
        .route("/brotli", any(inspect::brotli))
        .route("/zstd", any(inspect::zstd))
        .route("/stream/{n}", any(inspect::stream))
        .route("/cache", any(inspect::cache))
        .route("/cache/{value}", any(inspect::cache_control))
        .route("/etag/{etag}", any(inspect::etag))
        .route("/status/{codes}", any(status::status))
        .route("/status/{codes}/{*rest}", any(status::status_with_rest))
        .route("/response-headers", any(status::response_headers))
        .route("/redirect/{n}", any(redirects::redirect_n_times))
        .route("/redirect-to", any(redirects::redirect_to))
        .route("/relative-redirect/{n}", any(redirects::relative_redirect))
        .route("/absolute-redirect/{n}", any(redirects::absolute_redirect))
        .route("/cookies", any(cookies::view_cookies))
        .route("/cookies/set", any(cookies::set_cookies))
        .route("/cookies/set/{name}/{value}", any(cookies::set_cookie))
        .route("/cookies/delete", any(cookies::delete_cookies))
        .route("/basic-auth/{user}/{passwd}", any(auth::basic_auth))
        .route("/hidden-basic-auth/{user}/{passwd}", any(auth::hidden_basic_auth))
        .route("/bearer", any(auth::bearer))
        .route("/digest-auth/{qop}/{user}/{passwd}", any(auth::digest_auth))
        .route("/digest-auth/{qop}/{user}/{passwd}/{algorithm}", any(auth::digest_auth))
        .route(
            "/digest-auth/{qop}/{user}/{passwd}/{algorithm}/{stale_after}",
            any(auth::digest_auth),
        )
        .route("/delay/{delay}", any(dynamic::delay))
        .route("/drip", any(dynamic::drip))
        .route("/bytes/{n}", any(dynamic::bytes))
        .route("/stream-bytes/{n}", any(dynamic::stream_bytes))
        .route("/range/{numbytes}", any(dynamic::range))
        .route("/static/{*filename}", any(staticfiles::app_static))
        .route("/flasgger_static/{*filename}", any(staticfiles::flasgger_static))
        .fallback(|| async { error_page(404) })
        .layer(middleware::from_fn(common_headers))
        .with_state(app)
}

/// What Flask's before_request and after_request hooks do for every
/// request: /dump/request answers any method before routing, and every
/// response gets nosniff and the CORS headers.
async fn common_headers(req: Request, next: Next) -> Response {
    let origin = req.headers().get("origin").cloned();
    let request_headers = req.headers().get("access-control-request-headers").cloned();
    let is_options = req.method() == Method::OPTIONS;
    let is_dump = percent_decode_str(req.uri().path()).decode_utf8_lossy() == "/dump/request";

    let mut res = if is_dump {
        match http::Req::read(req).await {
            Ok(req) => inspect::dump_request(&req),
            Err(res) => res,
        }
    } else {
        next.run(req).await
    };

    let headers = res.headers_mut();
    headers.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    headers.insert(
        "access-control-allow-origin",
        origin.unwrap_or(HeaderValue::from_static("*")),
    );
    headers.insert("access-control-allow-credentials", HeaderValue::from_static("true"));
    headers.insert("access-control-expose-headers", HeaderValue::from_static("WWW-Authenticate"));
    if is_options {
        headers.insert(
            "access-control-allow-methods",
            HeaderValue::from_static("GET, POST, PUT, DELETE, PATCH, OPTIONS"),
        );
        headers.insert("access-control-max-age", HeaderValue::from_static("3600"));
        if let Some(value) = request_headers {
            headers.insert("access-control-allow-headers", value);
        }
    }
    res
}

#[tokio::main]
async fn main() {
    let resources = resources_dir();
    let app = Arc::new(App {
        templates: formats::template_env(&resources),
        allowed_redirect_domains: targets::parse_allowed_domains(
            &std::env::var("ALLOWED_REDIRECT_DOMAINS").unwrap_or_default(),
        ),
        resources,
    });
    let bind = std::env::var("BIND").unwrap_or_else(|_| "127.0.0.1:18083".to_string());
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .unwrap_or_else(|e| panic!("cannot bind {bind}: {e}"));
    eprintln!("httpbin listening on http://{bind}");
    let router = router(app);
    loop {
        let (stream, peer) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(_) => continue,
            },
            _ = tokio::signal::ctrl_c() => break,
        };
        tokio::spawn(serve_connection(router.clone(), stream, peer));
    }
}

/// One HTTP/1.1 connection: hyper behind the request-line fixer, each
/// response finished as gunicorn would send it.
async fn serve_connection(router: Router, stream: tokio::net::TcpStream, peer: SocketAddr) {
    let targets = conn::RawTargets::default();
    let io = TokioIo::new(conn::TargetFixer::new(stream, targets.clone()));
    let service = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
        let router = router.clone();
        let raw_target = targets.pop();
        async move {
            let mut req = req.map(Body::new);
            req.extensions_mut().insert(ConnectInfo(peer));
            if let Some(raw) = raw_target {
                req.extensions_mut().insert(conn::RawTarget(raw));
            }
            let res = match router.oneshot(req).await {
                Ok(res) => res,
                Err(never) => match never {},
            };
            conn::finalize(res)
        }
    });
    let _ = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        // A client that shuts its write side (nc) still gets its answer.
        .half_close(true)
        .serve_connection(io, service)
        .await;
}
