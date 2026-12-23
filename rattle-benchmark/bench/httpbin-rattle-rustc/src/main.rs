//! httpbin, an HTTP service that answers with what it was asked: a port of the Python one.



mod app;
mod clock;
mod compress;
mod cookies;
mod digest;
mod forms;
mod hash;
mod json;
mod media;
mod pages;
mod random;
mod redirect_targets;
mod request;
mod response;
mod seconds;
mod server;
mod templates;
mod text;
mod urls;
mod views;
mod wire;

use std::env;
use std::io;
use std::path::PathBuf;

/// The original's package: from `HTTPBIN_FOLDER`, or else next to this program's folder.
fn original_folder() -> io::Result<PathBuf> {
    if let Ok(folder) = env::var("HTTPBIN_FOLDER") {
        return Ok(PathBuf::from(folder));
    }
    let program = env::current_exe()?;
    let parent = program.parent().and_then(|folder| folder.parent());
    let Some(parent) = parent else { return Err(io::Error::from(io::ErrorKind::NotFound)) };
    Ok(parent.join("httpbin-py/httpbin"))
}

fn main() -> io::Result<()> {
    let address = env::var("BIND").unwrap_or("127.0.0.1:18085".to_string());
    server::run(&address, app::App::load(original_folder()?)?)
}
