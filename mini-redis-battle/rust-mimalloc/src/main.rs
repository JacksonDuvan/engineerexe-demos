//! A small in-memory database that speaks RESP2 and keeps an append-only file.

mod aof;
mod command;
mod db;
mod epoll;
mod resp;
mod server;
#[cfg(test)]
mod tests;

use std::env;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use aof::{Aof, FsyncPolicy};
use db::Db;
use server::Server;

const DEFAULT_BIND: &str = "127.0.0.1:7001";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mini-redis: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<()> {
    let bind = setting("BIND").unwrap_or_else(|| DEFAULT_BIND.to_owned());
    let policy = match setting("FSYNC") {
        Some(name) => name.parse::<FsyncPolicy>()?,
        None => FsyncPolicy::EverySecond,
    };

    let mut db = Db::new();
    let aof = match env::var_os("AOF").filter(|path| !path.is_empty()) {
        Some(path) => Some(Aof::open(Path::new(&path), policy, &mut db)?),
        None => None,
    };

    let mut server = Server::bind(&bind, db, aof)?;
    let mut stdout = io::stdout();
    writeln!(stdout, "ready")?;
    stdout.flush()?;
    server.run()
}

/// Reads an environment variable, treating an empty one as unset.
fn setting(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
