//! httpbin-rs: a port of httpbin 0.9.2 (Flask app served by gunicorn with
//! the gevent worker) to Rust.

/// A regex compiled once and reused, as Python's `re` module caches
/// compiled patterns.
macro_rules! static_re {
    ($p:expr) => {{
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        RE.get_or_init(|| regex::Regex::new($p).unwrap())
    }};
}

/// The bytes counterpart of `static_re!`.
macro_rules! static_bytes_re {
    ($p:expr) => {{
        static RE: std::sync::OnceLock<regex::bytes::Regex> = std::sync::OnceLock::new();
        RE.get_or_init(|| regex::bytes::Regex::new($p).unwrap())
    }};
}

mod app;
mod helpers;
mod mt;
mod pyfmt;
mod pyjson;
mod request;
mod response;
mod server;
mod statics;
mod urls;
mod werkzeug;

fn main() {
    let bind = std::env::var("BIND").unwrap_or_else(|_| "127.0.0.1:18082".to_string());
    // Deep JSON bodies (up to ~10000 levels, as Python accepts) are parsed
    // recursively, so worker threads get a large stack.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(64 * 1024 * 1024)
        .build()
        .expect("tokio runtime");
    if let Err(e) = runtime.block_on(server::serve(&bind)) {
        eprintln!("httpbin-rs: {}", e);
        std::process::exit(1);
    }
}
