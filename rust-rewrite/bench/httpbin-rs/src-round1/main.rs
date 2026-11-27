//! httpbin-rs: a port of httpbin 0.9.2 (Flask app served by gunicorn with
//! the gevent worker) to Rust.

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
