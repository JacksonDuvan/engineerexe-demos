use crate::aof;
use crate::command;
use crate::db::Db;
use crate::resp::{self, ProtocolError, RequestBuffer, parse_int};

fn encode(args: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    resp::write_array_header(&mut out, args.len());
    args.iter().for_each(|arg| resp::write_bulk(&mut out, arg));
    out
}

/// Runs a command written with spaces between its arguments and returns its raw reply.
fn run(db: &mut Db, line: &str) -> String {
    let args: Vec<&[u8]> = line.split(' ').map(str::as_bytes).collect();
    String::from_utf8_lossy(&run_args(db, &args)).into_owned()
}

fn run_args(db: &mut Db, args: &[&[u8]]) -> Vec<u8> {
    let mut input = RequestBuffer::default();
    input.extend(&encode(args));
    let mut out = Vec::new();
    command::execute(db, input.next_request().unwrap().unwrap(), &mut out);
    out
}

fn journaled_db(now: i64) -> Db {
    let mut db = Db::new();
    db.now = now;
    db.journal.enabled = true;
    db
}

fn replayed(journal: &[u8], now: i64) -> Db {
    let mut db = Db::new();
    db.now = now;
    db.replaying = true;
    assert_eq!(aof::replay(&mut &journal[..], &mut db).unwrap(), journal.len() as u64);
    db.replaying = false;
    db
}

fn parse_error(input: &[u8]) -> Option<ProtocolError> {
    let mut requests = RequestBuffer::default();
    requests.extend(input);
    requests.next_request().err()
}

#[test]
fn integers_are_parsed_strictly() {
    for (text, value) in [("0", 0), ("-1", -1), ("9223372036854775807", i64::MAX), ("-9223372036854775808", i64::MIN)] {
        assert_eq!(parse_int(text.as_bytes()), Some(value));
    }
    for text in ["", "-", "+1", "-0", "01", " 1", "1 ", "1.5", "9223372036854775808", "-9223372036854775809", "1\0"] {
        assert_eq!(parse_int(text.as_bytes()), None, "{text:?}");
    }
}

#[test]
fn integers_are_written_like_the_standard_library_does() {
    for n in [0, 7, -7, 10, 1234567890, i64::MAX, i64::MIN] {
        let mut out = Vec::new();
        resp::push_int(&mut out, n);
        assert_eq!(out, n.to_string().into_bytes());
    }
}

#[test]
fn requests_can_be_split_at_any_byte() {
    let commands: [&[&[u8]]; 3] = [&[b"SET", b"k\r\n", b""], &[b"PING"], &[b"GET", b"$3\r\n"]];
    let input: Vec<u8> = commands.iter().flat_map(|args| encode(args)).chain(*b"*0\r\n*-1\r\n").collect();
    for cut in 0..=input.len() {
        let mut requests = RequestBuffer::default();
        let mut seen = Vec::new();
        for part in [&input[..cut], &input[cut..]] {
            requests.extend(part);
            while let Some(request) = requests.next_request().unwrap() {
                seen.push((request.raw().to_vec(), request.args_from(0).map(<[u8]>::to_vec).collect::<Vec<_>>()));
            }
            requests.compact();
        }
        let want: Vec<_> = commands.iter().map(|c| (encode(c), c.iter().map(|a| a.to_vec()).collect())).collect();
        assert_eq!(seen, want, "cut at {cut}");
        assert_eq!(requests.pending(), 0);
    }
}

#[test]
fn malformed_input_is_rejected() {
    assert_eq!(parse_error(b"PING\r\n"), Some(ProtocolError::ExpectedArray(b'P')));
    assert_eq!(parse_error(b"*x\r\n"), Some(ProtocolError::InvalidArgCount));
    assert_eq!(parse_error(b"*2147483648\r\n"), Some(ProtocolError::InvalidArgCount));
    assert_eq!(parse_error(b"*1\r\n:1\r\n"), Some(ProtocolError::ExpectedBulk(b':')));
    assert_eq!(parse_error(b"*1\r\n$-1\r\n"), Some(ProtocolError::InvalidBulkLength));
    assert_eq!(parse_error(b"*1\r\n$536870913\r\n"), Some(ProtocolError::InvalidBulkLength));
    assert_eq!(parse_error(b"*1\r\n$4\r\nPINGxx"), Some(ProtocolError::ExpectedLineEnd));
    assert_eq!(parse_error(&[b"*".as_slice(), &[b'1'; 70_000]].concat()), Some(ProtocolError::ArgCountLineTooLong));
    assert_eq!(parse_error(b"*1\r\n$4\r\nPIN"), None);
}

#[test]
fn set_options_follow_redis() {
    let mut db = journaled_db(1000);
    let syntax = "-ERR syntax error\r\n";
    let bad_time = "-ERR invalid expire time in 'set' command\r\n";
    for (line, want) in [
        ("SET k v NX NX", "+OK\r\n"),
        ("SET k v EX 1 EX 2", "+OK\r\n"),
        ("SET k v EX 1 PX 2", syntax),
        ("SET k v EX abc FOO", syntax),
        ("SET k v PXAT", syntax),
        ("SET k v PX -1", bad_time),
        ("SET k v PX 9223372036854775807", bad_time),
        ("SET k v EX 9223372036854775", bad_time),
        ("SET k v EX 9223372036854776", bad_time),
        ("SET k v NX EX 0", bad_time),
        ("SET k v PXAT 9223372036854775807", "+OK\r\n"),
        ("TTL k", ":9223372036854775\r\n"),
    ] {
        assert_eq!(run(&mut db, line), want, "{line}");
    }
}

#[test]
fn expire_checks_its_time_before_the_key() {
    let mut db = journaled_db(1000);
    let bad_time = "-ERR invalid expire time in 'expire' command\r\n";
    assert_eq!(run(&mut db, "EXPIRE no 9223372036854775807"), bad_time);
    assert_eq!(run(&mut db, "EXPIRE no 9223372036854775"), bad_time);
    assert_eq!(run(&mut db, "EXPIRE no -9223372036854776"), bad_time);
    assert_eq!(run(&mut db, "EXPIRE no -9223372036854775"), ":0\r\n");
    run(&mut db, "SET k v");
    assert_eq!(run(&mut db, "PEXPIREAT k -9223372036854775808"), ":1\r\n");
    assert_eq!(run(&mut db, "DBSIZE"), ":0\r\n");
}

#[test]
fn pop_counts() {
    let mut db = journaled_db(1000);
    let not_positive = "-ERR value is out of range, must be positive\r\n";
    run(&mut db, "RPUSH l a b c");
    db.journal.buffer.clear();
    assert_eq!(run(&mut db, "LPOP l -1"), not_positive);
    assert_eq!(run(&mut db, "LPOP l x"), not_positive);
    assert_eq!(run(&mut db, "LPOP l 0"), "*0\r\n");
    assert_eq!(run(&mut db, "LPOP no 0"), "*-1\r\n");
    assert_eq!(run(&mut db, "LPOP l 1 2"), "-ERR wrong number of arguments for 'lpop' command\r\n");
    assert!(db.journal.buffer.is_empty());
}

#[test]
fn unknown_commands_quote_at_most_128_bytes() {
    let mut db = journaled_db(1000);
    let long = "x".repeat(200);
    let want = format!("-ERR unknown command '{0}', with args beginning with: '{0}' \r\n", "x".repeat(128));
    assert_eq!(run(&mut db, &format!("{long} {long} y")), want);
    let reply = run_args(&mut db, &[b"a\r\nb", b"c\0d"]);
    assert_eq!(reply, b"-ERR unknown command 'a  b', with args beginning with: 'c' \r\n");
}

#[test]
fn only_changes_are_journaled() {
    let mut db = journaled_db(1000);
    for line in ["GET a", "DEL a", "EXPIRE a 5", "PERSIST a", "LPOP a", "SET a 1 XX", "FLUSHALL", "FOO"] {
        run(&mut db, line);
        assert!(db.journal.buffer.is_empty(), "{line}");
    }
    run(&mut db, "SET a 1 NX EX 5");
    assert_eq!(db.journal.buffer, encode(&[b"SET", b"a", b"1", b"PXAT", b"6000"]));
    db.journal.buffer.clear();
    run(&mut db, "EXPIRE a 9");
    assert_eq!(db.journal.buffer, encode(&[b"PEXPIREAT", b"a", b"10000"]));
    db.journal.buffer.clear();
    db.now = 10_001;
    assert_eq!(run(&mut db, "GET a"), "$-1\r\n");
    assert_eq!(db.journal.buffer, encode(&[b"DEL", b"a"]));
}

/// A key that was alive when a command used it has to be alive for that command during the replay too, even if its time
/// has passed since then.
#[test]
fn replay_does_not_depend_on_the_time() {
    let mut db = journaled_db(1000);
    run(&mut db, "SET n 5 PX 100");
    run(&mut db, "INCR n");
    run(&mut db, "RPUSH l a");
    run(&mut db, "PEXPIREAT l 1100");
    run(&mut db, "RPUSH l b");
    run(&mut db, "SET m 5 PX 100");
    db.now = 1200;
    assert_eq!(run(&mut db, "INCR m"), ":1\r\n");

    let mut db = replayed(&db.journal.buffer, 1300);
    assert_eq!(run(&mut db, "GET n"), "$-1\r\n");
    assert_eq!(run(&mut db, "LLEN l"), ":0\r\n");
    assert_eq!(run(&mut db, "GET m"), "$1\r\n1\r\n");
    assert_eq!(run(&mut db, "TTL m"), ":-1\r\n");
}

#[test]
fn replay_stops_before_an_incomplete_command() {
    let mut first = encode(&[b"SET", b"a", b"1"]);
    let complete = first.len() as u64;
    let second = encode(&[b"SET", b"b", b"2"]);
    for cut in 0..second.len() {
        first.truncate(complete as usize);
        first.extend(&second[..cut]);
        let mut db = Db::new();
        assert_eq!(aof::replay(&mut first.as_slice(), &mut db).unwrap(), complete);
        assert_eq!(db.len(), 1);
    }
    assert!(aof::replay(&mut &b"garbage"[..], &mut Db::new()).is_err());
}
