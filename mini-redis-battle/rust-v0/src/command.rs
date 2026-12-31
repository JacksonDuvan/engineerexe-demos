//! The commands: lookup by name, argument checks and execution.

use std::collections::VecDeque;

use crate::db::{Db, Entry, Value};
use crate::resp::{self, Request, parse_int};

/// Longest part of the command name, and of its arguments together, quoted by the unknown command error.
const MAX_QUOTED: usize = 128;

enum CommandError {
    WrongType,
    Syntax,
    NotAnInteger,
    NotPositive,
    Overflow,
    WrongArity(&'static str),
    InvalidExpireTime(&'static str),
    UnsupportedOption(Vec<u8>),
}

impl CommandError {
    fn write_to(&self, out: &mut Vec<u8>) {
        let message = match self {
            Self::WrongType => "WRONGTYPE Operation against a key holding the wrong kind of value",
            Self::Syntax => "ERR syntax error",
            Self::NotAnInteger => "ERR value is not an integer or out of range",
            Self::NotPositive => "ERR value is out of range, must be positive",
            Self::Overflow => "ERR increment or decrement would overflow",
            Self::WrongArity(name) => &format!("ERR wrong number of arguments for '{name}' command"),
            Self::InvalidExpireTime(name) => &format!("ERR invalid expire time in '{name}' command"),
            Self::UnsupportedOption(option) => {
                return resp::write_error(out, &[b"ERR Unsupported option ", option.as_slice()].concat());
            }
        };
        resp::write_error(out, message.as_bytes());
    }
}

/// A handler either writes its reply or returns an error, never both.
type Handler = fn(&mut Db, Request, &mut Vec<u8>) -> Result<(), CommandError>;

struct Command {
    name: &'static str,
    /// Accepted number of arguments, counting the command name.
    min_args: usize,
    max_args: usize,
    handler: Handler,
}

const ANY: usize = usize::MAX;

#[rustfmt::skip]
const COMMANDS: [Command; 19] = [
    Command { name: "get",       min_args: 2, max_args: 2,   handler: get },
    Command { name: "set",       min_args: 3, max_args: ANY, handler: set },
    Command { name: "incr",      min_args: 2, max_args: 2,   handler: incr },
    Command { name: "incrby",    min_args: 3, max_args: 3,   handler: incrby },
    Command { name: "del",       min_args: 2, max_args: ANY, handler: del },
    Command { name: "exists",    min_args: 2, max_args: ANY, handler: exists },
    Command { name: "expire",    min_args: 3, max_args: ANY, handler: expire },
    Command { name: "pexpireat", min_args: 3, max_args: ANY, handler: pexpireat },
    Command { name: "ttl",       min_args: 2, max_args: 2,   handler: ttl },
    Command { name: "persist",   min_args: 2, max_args: 2,   handler: persist },
    Command { name: "lpush",     min_args: 3, max_args: ANY, handler: lpush },
    Command { name: "rpush",     min_args: 3, max_args: ANY, handler: rpush },
    Command { name: "lpop",      min_args: 2, max_args: 3,   handler: lpop },
    Command { name: "rpop",      min_args: 2, max_args: 3,   handler: rpop },
    Command { name: "lrange",    min_args: 4, max_args: 4,   handler: lrange },
    Command { name: "llen",      min_args: 2, max_args: 2,   handler: llen },
    Command { name: "ping",      min_args: 1, max_args: 2,   handler: ping },
    Command { name: "dbsize",    min_args: 1, max_args: 1,   handler: dbsize },
    Command { name: "flushall",  min_args: 1, max_args: ANY, handler: flushall },
];

/// Runs one request and appends its reply to `out`.
pub fn execute(db: &mut Db, request: Request, out: &mut Vec<u8>) {
    let name = &request[0];
    let Some(command) = COMMANDS.iter().find(|command| name.eq_ignore_ascii_case(command.name.as_bytes())) else {
        return write_unknown_command(request, out);
    };
    let result = if (command.min_args..=command.max_args).contains(&request.len()) {
        (command.handler)(db, request, out)
    } else {
        Err(CommandError::WrongArity(command.name))
    };
    if let Err(error) = result {
        error.write_to(out);
    }
}

fn write_unknown_command(request: Request, out: &mut Vec<u8>) {
    let mut quoted = Vec::new();
    for arg in request.args_from(1) {
        if quoted.len() >= MAX_QUOTED {
            break;
        }
        let room = MAX_QUOTED - quoted.len();
        quoted.push(b'\'');
        quoted.extend_from_slice(printable_prefix(arg, room));
        quoted.extend_from_slice(b"' ");
    }
    let name = printable_prefix(&request[0], MAX_QUOTED);
    let message = [b"ERR unknown command '", name, b"', with args beginning with: ", &quoted].concat();
    resp::write_error(out, &message);
}

/// Up to `max` bytes of `text`, ending before the first NUL: Redis formats these messages as C strings.
fn printable_prefix(text: &[u8], max: usize) -> &[u8] {
    let text = &text[..text.len().min(max)];
    text.split(|&byte| byte == 0).next().unwrap_or_default()
}

fn int_arg(text: &[u8]) -> Result<i64, CommandError> {
    parse_int(text).ok_or(CommandError::NotAnInteger)
}

fn as_str(entry: &mut Entry) -> Result<&mut Vec<u8>, CommandError> {
    match &mut entry.value {
        Value::Str(text) => Ok(text),
        Value::List(_) => Err(CommandError::WrongType),
    }
}

fn as_list(entry: &mut Entry) -> Result<&mut VecDeque<Vec<u8>>, CommandError> {
    match &mut entry.value {
        Value::List(list) => Ok(list),
        Value::Str(_) => Err(CommandError::WrongType),
    }
}

fn ping(_: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    if request.len() == 1 {
        resp::write_simple(out, "PONG");
    } else {
        resp::write_bulk(out, &request[1]);
    }
    Ok(())
}

fn get(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    match db.find(&request[1]) {
        Some(entry) => resp::write_bulk(out, as_str(entry)?),
        None => resp::write_null(out),
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExpiryUnit {
    Seconds,
    Millis,
    UnixMillis,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Condition {
    IfMissing,
    IfExists,
}

#[derive(Default)]
struct SetOptions<'a> {
    condition: Option<Condition>,
    /// The amount is still text because all options are checked before its value.
    expiry: Option<(ExpiryUnit, &'a [u8])>,
}

fn set_options(request: Request<'_>) -> Result<SetOptions<'_>, CommandError> {
    let mut parsed = SetOptions::default();
    let mut options = request.args_from(3);
    while let Some(option) = options.next() {
        match option.to_ascii_uppercase().as_slice() {
            b"NX" => parsed.require(Condition::IfMissing)?,
            b"XX" => parsed.require(Condition::IfExists)?,
            b"EX" => parsed.expire(ExpiryUnit::Seconds, options.next())?,
            b"PX" => parsed.expire(ExpiryUnit::Millis, options.next())?,
            b"PXAT" => parsed.expire(ExpiryUnit::UnixMillis, options.next())?,
            _ => return Err(CommandError::Syntax),
        }
    }
    Ok(parsed)
}

/// Like Redis, accept the same option twice (the last one wins) but not two that exclude each other.
impl<'a> SetOptions<'a> {
    fn require(&mut self, condition: Condition) -> Result<(), CommandError> {
        if self.condition.is_some_and(|earlier| earlier != condition) {
            return Err(CommandError::Syntax);
        }
        self.condition = Some(condition);
        Ok(())
    }

    fn expire(&mut self, unit: ExpiryUnit, amount: Option<&'a [u8]>) -> Result<(), CommandError> {
        if self.expiry.is_some_and(|(earlier, _)| earlier != unit) {
            return Err(CommandError::Syntax);
        }
        self.expiry = Some((unit, amount.ok_or(CommandError::Syntax)?));
        Ok(())
    }
}

fn set_expiry_time(now: i64, unit: ExpiryUnit, text: &[u8]) -> Result<i64, CommandError> {
    let amount = int_arg(text)?;
    let time = match unit {
        _ if amount <= 0 => None,
        ExpiryUnit::Seconds => amount.checked_mul(1000).and_then(|millis| millis.checked_add(now)),
        ExpiryUnit::Millis => amount.checked_add(now),
        ExpiryUnit::UnixMillis => Some(amount),
    };
    time.ok_or(CommandError::InvalidExpireTime("set"))
}

fn set(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let (key, value) = (&request[1], &request[2]);
    let SetOptions { condition, expiry } = set_options(request)?;
    let expires_at = match expiry {
        Some((unit, text)) => Some(set_expiry_time(db.now, unit, text)?),
        None => None,
    };
    if let Some(condition) = condition
        && db.find(key).is_some() != (condition == Condition::IfExists)
    {
        resp::write_null(out);
        return Ok(());
    }
    db.insert(key, Value::Str(value.to_vec()), expires_at);
    match expires_at {
        Some(at) => db.journal.record(&[b"SET", key, value, b"PXAT", at.to_string().as_bytes()]),
        None => db.journal.record(&[b"SET", key, value]),
    }
    resp::write_simple(out, "OK");
    Ok(())
}

fn incr(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    add(db, request, 1, out)
}

fn incrby(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    add(db, request, int_arg(&request[2])?, out)
}

fn add(db: &mut Db, request: Request, delta: i64, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let key = &request[1];
    let sum = match db.find(key) {
        Some(entry) => {
            let text = as_str(entry)?;
            let sum = int_arg(text)?.checked_add(delta).ok_or(CommandError::Overflow)?;
            text.clear();
            resp::push_int(text, sum);
            sum
        }
        None => {
            db.insert(key, Value::Str(delta.to_string().into_bytes()), None);
            delta
        }
    };
    db.journal.record_raw(request.raw());
    resp::write_int(out, sum);
    Ok(())
}

fn del(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let mut removed = 0;
    for key in request.args_from(1) {
        if db.find(key).is_some() {
            db.remove(key);
            removed += 1;
        }
    }
    if removed > 0 {
        db.journal.record_raw(request.raw());
    }
    resp::write_int(out, removed);
    Ok(())
}

fn exists(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let found = request.args_from(1).filter(|key| db.find(key).is_some()).count();
    resp::write_int(out, found as i64);
    Ok(())
}

fn expire(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    reject_expire_options(request)?;
    let at = int_arg(&request[2])?
        .checked_mul(1000)
        .and_then(|millis| millis.checked_add(db.now))
        .ok_or(CommandError::InvalidExpireTime("expire"))?;
    expire_at(db, &request[1], at, out);
    Ok(())
}

fn pexpireat(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    reject_expire_options(request)?;
    let at = int_arg(&request[2])?;
    expire_at(db, &request[1], at, out);
    Ok(())
}

fn reject_expire_options(request: Request) -> Result<(), CommandError> {
    match request.args_from(3).next() {
        Some(option) => Err(CommandError::UnsupportedOption(option.to_vec())),
        None => Ok(()),
    }
}

fn expire_at(db: &mut Db, key: &[u8], at: i64, out: &mut Vec<u8>) {
    let already_past = !db.replaying && at <= db.now;
    let Some(entry) = db.find(key) else {
        return resp::write_int(out, 0);
    };
    if already_past {
        db.remove(key);
        db.journal.record(&[b"DEL", key]);
    } else {
        entry.expires_at = Some(at);
        db.journal.record(&[b"PEXPIREAT", key, at.to_string().as_bytes()]);
    }
    resp::write_int(out, 1);
}

fn ttl(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let now = db.now;
    let seconds = match db.find(&request[1]) {
        None => -2,
        Some(Entry { expires_at: None, .. }) => -1,
        Some(Entry { expires_at: Some(at), .. }) => at.saturating_sub(now).saturating_add(500) / 1000,
    };
    resp::write_int(out, seconds);
    Ok(())
}

fn persist(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let had_expiry = db.find(&request[1]).is_some_and(|entry| entry.expires_at.take().is_some());
    if had_expiry {
        db.journal.record_raw(request.raw());
    }
    resp::write_int(out, had_expiry.into());
    Ok(())
}

#[derive(Clone, Copy)]
enum End {
    Front,
    Back,
}

fn lpush(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    push(db, request, End::Front, out)
}

fn rpush(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    push(db, request, End::Back, out)
}

fn push(db: &mut Db, request: Request, end: End, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let key = &request[1];
    let items = request.args_from(2).map(<[u8]>::to_vec);
    let extend = |list: &mut VecDeque<Vec<u8>>| match end {
        End::Front => items.for_each(|item| list.push_front(item)),
        End::Back => list.extend(items),
    };
    let len = match db.find(key) {
        Some(entry) => {
            let list = as_list(entry)?;
            extend(list);
            list.len()
        }
        None => {
            let mut list = VecDeque::new();
            extend(&mut list);
            let len = list.len();
            db.insert(key, Value::List(list), None);
            len
        }
    };
    db.journal.record_raw(request.raw());
    resp::write_int(out, len as i64);
    Ok(())
}

fn lpop(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    pop(db, request, End::Front, out)
}

fn rpop(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    pop(db, request, End::Back, out)
}

fn pop(db: &mut Db, request: Request, end: End, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let key = &request[1];
    let count = if request.len() == 3 {
        let count = parse_int(&request[2]).and_then(|count| usize::try_from(count).ok());
        Some(count.ok_or(CommandError::NotPositive)?)
    } else {
        None
    };
    let Some(entry) = db.find(key) else {
        match count {
            Some(_) => resp::write_null_array(out),
            None => resp::write_null(out),
        }
        return Ok(());
    };
    let list = as_list(entry)?;
    let popped = count.unwrap_or(1).min(list.len());
    if count.is_some() {
        resp::write_array_header(out, popped);
    }
    for _ in 0..popped {
        let item = match end {
            End::Front => list.pop_front(),
            End::Back => list.pop_back(),
        };
        resp::write_bulk(out, &item.unwrap_or_default());
    }
    if list.is_empty() {
        db.remove(key);
    }
    if popped > 0 {
        db.journal.record_raw(request.raw());
    }
    Ok(())
}

fn lrange(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let first = int_arg(&request[2])?;
    let last = int_arg(&request[3])?;
    let Some(entry) = db.find(&request[1]) else {
        resp::write_array_header(out, 0);
        return Ok(());
    };
    let list = as_list(entry)?;
    let len = list.len() as i64;
    // Negative indexes count from the end of the list.
    let from_start = |index: i64| if index < 0 { index + len } else { index };
    let first = from_start(first).max(0);
    let end = from_start(last).min(len - 1) + 1;
    if first >= end {
        resp::write_array_header(out, 0);
        return Ok(());
    }
    resp::write_array_header(out, (end - first) as usize);
    for item in list.range(first as usize..end as usize) {
        resp::write_bulk(out, item);
    }
    Ok(())
}

fn llen(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    let len = match db.find(&request[1]) {
        Some(entry) => as_list(entry)?.len(),
        None => 0,
    };
    resp::write_int(out, len as i64);
    Ok(())
}

fn dbsize(db: &mut Db, _: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    resp::write_int(out, db.len() as i64);
    Ok(())
}

fn flushall(db: &mut Db, request: Request, out: &mut Vec<u8>) -> Result<(), CommandError> {
    if request.len() > 1 {
        return Err(CommandError::Syntax);
    }
    if db.len() > 0 {
        db.clear();
        db.journal.record_raw(request.raw());
    }
    resp::write_simple(out, "OK");
    Ok(())
}
