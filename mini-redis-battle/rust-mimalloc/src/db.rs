//! The data: one hash map from key to value, with optional expiry times.

use std::collections::{HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::resp;

pub enum Value {
    Str(Vec<u8>),
    List(VecDeque<Vec<u8>>),
}

pub struct Entry {
    pub value: Value,
    /// Unix time in milliseconds.
    pub expires_at: Option<i64>,
}

/// Changes that still have to be appended to the append-only file.
#[derive(Default)]
pub struct Journal {
    pub enabled: bool,
    pub buffer: Vec<u8>,
}

impl Journal {
    /// Records a command given by its arguments.
    pub fn record(&mut self, args: &[&[u8]]) {
        if self.enabled {
            resp::write_array_header(&mut self.buffer, args.len());
            for arg in args {
                resp::write_bulk(&mut self.buffer, arg);
            }
        }
    }

    /// Records a command that is already encoded.
    pub fn record_raw(&mut self, command: &[u8]) {
        if self.enabled {
            self.buffer.extend_from_slice(command);
        }
    }
}

pub struct Db {
    entries: HashMap<Vec<u8>, Entry>,
    pub journal: Journal,
    /// The time that commands see, in Unix milliseconds.
    pub now: i64,
    /// While the append-only file is replayed nothing expires: the file has an explicit DEL for every key that expired
    /// and was then touched, and a command that found its key alive has to find it alive again.
    pub replaying: bool,
}

impl Db {
    pub fn new() -> Self {
        Self { entries: HashMap::new(), journal: Journal::default(), now: unix_millis(), replaying: false }
    }

    pub fn refresh_clock(&mut self) {
        self.now = unix_millis();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Looks a key up, removing it if it has expired.
    pub fn find(&mut self, key: &[u8]) -> Option<&mut Entry> {
        // The borrow checker does not accept removing the entry in a branch of the lookup that returns it, hence two.
        if self.entries.get(key)?.expires_at.is_some_and(|at| self.is_past(at)) {
            self.entries.remove(key);
            self.journal.record(&[b"DEL", key]);
            return None;
        }
        self.entries.get_mut(key)
    }

    fn is_past(&self, at: i64) -> bool {
        !self.replaying && self.now > at
    }

    /// Stores a value, replacing any earlier one and its expiry time.
    pub fn insert(&mut self, key: &[u8], value: Value, expires_at: Option<i64>) {
        let entry = Entry { value, expires_at };
        match self.entries.get_mut(key) {
            Some(existing) => *existing = entry,
            None => {
                self.entries.insert(key.to_vec(), entry);
            }
        }
    }

    pub fn remove(&mut self, key: &[u8]) {
        self.entries.remove(key);
    }

    pub fn clear(&mut self) {
        self.entries = HashMap::new();
    }
}

fn unix_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as i64)
}
