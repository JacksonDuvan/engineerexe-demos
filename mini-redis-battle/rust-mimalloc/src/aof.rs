//! The append-only file: replay at start, then one append per turn of the event loop.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::str::FromStr;
use std::time::{Duration, Instant};

use crate::command;
use crate::db::Db;
use crate::resp::{RequestBuffer, release_if_idle};

const SYNC_INTERVAL: Duration = Duration::from_secs(1);
const REPLAY_CHUNK: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsyncPolicy {
    Always,
    EverySecond,
    Never,
}

impl FromStr for FsyncPolicy {
    type Err = io::Error;

    fn from_str(name: &str) -> io::Result<Self> {
        match name {
            "always" => Ok(Self::Always),
            "everysec" => Ok(Self::EverySecond),
            "no" => Ok(Self::Never),
            _ => Err(io::Error::new(io::ErrorKind::InvalidInput, format!("invalid FSYNC value '{name}'"))),
        }
    }
}

pub struct Aof {
    file: File,
    policy: FsyncPolicy,
    /// Whether there is written data that was not synced.
    dirty: bool,
    last_sync: Instant,
}

impl Aof {
    /// Opens or creates the file, replays it into `db` and makes `db` record its changes from then on.
    pub fn open(path: &Path, policy: FsyncPolicy, db: &mut Db) -> io::Result<Self> {
        let mut file = OpenOptions::new().read(true).append(true).create(true).open(path)?;
        db.replaying = true;
        let complete = replay(&mut file, db)?;
        db.replaying = false;
        db.journal.enabled = true;

        if complete < file.metadata()?.len() {
            eprintln!("mini-redis: the last command in {} is incomplete, dropping it", path.display());
            file.set_len(complete)?;
        }
        if policy != FsyncPolicy::Never {
            file.sync_all()?;
            sync_parent_dir(path)?;
        }
        Ok(Self { file, policy, dirty: false, last_sync: Instant::now() })
    }

    /// Appends the changes of one turn and empties `journal`. Their replies may be sent only after this returns.
    pub fn append(&mut self, journal: &mut Vec<u8>) -> io::Result<()> {
        if journal.is_empty() {
            return Ok(());
        }
        self.file.write_all(journal)?;
        journal.clear();
        release_if_idle(journal);
        self.dirty = true;
        if self.policy == FsyncPolicy::Always {
            self.sync()?;
        }
        Ok(())
    }

    /// Time left until the periodic sync, or `None` if there is nothing to sync.
    pub fn time_to_sync(&self) -> Option<Duration> {
        (self.dirty && self.policy == FsyncPolicy::EverySecond)
            .then(|| SYNC_INTERVAL.saturating_sub(self.last_sync.elapsed()))
    }

    pub fn sync_if_due(&mut self) -> io::Result<()> {
        if self.time_to_sync().is_some_and(|left| left.is_zero()) {
            self.sync()?;
        }
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        self.file.sync_data()?;
        self.dirty = false;
        self.last_sync = Instant::now();
        Ok(())
    }
}

/// Makes the creation of the file itself durable.
fn sync_parent_dir(path: &Path) -> io::Result<()> {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    File::open(dir)?.sync_all()
}

/// Runs every complete command in `input` and returns the length of that part.
pub fn replay(input: &mut impl Read, db: &mut Db) -> io::Result<u64> {
    let mut chunk = vec![0; REPLAY_CHUNK];
    let mut requests = RequestBuffer::default();
    let mut reply = Vec::new();
    let mut total = 0;
    loop {
        let n = match input.read(&mut chunk) {
            Ok(0) => return Ok(total - requests.pending() as u64),
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        total += n as u64;
        requests.extend(&chunk[..n]);
        while let Some(request) = requests.next_request().map_err(|error| corrupt(&format!("{error:?}")))? {
            reply.clear();
            command::execute(db, request, &mut reply);
            if reply.starts_with(b"-") {
                return Err(corrupt(String::from_utf8_lossy(&reply).trim_end()));
            }
        }
        requests.compact();
    }
}

fn corrupt(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("cannot replay the append-only file: {reason}"))
}
