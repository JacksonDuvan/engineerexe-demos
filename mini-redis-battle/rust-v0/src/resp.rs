//! RESP2: an incremental request parser and the reply writers.

use std::ops::{Index, Range};

/// Longest `*<count>` or `$<length>` line accepted, as in Redis.
const MAX_HEADER_LINE: usize = 64 * 1024;
const MAX_ARGS: i64 = i32::MAX as i64;
const MAX_BULK_LEN: i64 = 512 * 1024 * 1024;
/// Empty buffers above this capacity give their memory back.
const MAX_IDLE_CAPACITY: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum ProtocolError {
    ExpectedArray(u8),
    ExpectedBulk(u8),
    ExpectedLineEnd,
    InvalidArgCount,
    InvalidBulkLength,
    ArgCountLineTooLong,
    BulkLengthLineTooLong,
}

impl ProtocolError {
    pub fn write_to(&self, out: &mut Vec<u8>) {
        let (message, found): (&[u8], _) = match self {
            Self::ExpectedArray(byte) => (b"expected '*', got '", Some(*byte)),
            Self::ExpectedBulk(byte) => (b"expected '$', got '", Some(*byte)),
            Self::ExpectedLineEnd => (b"expected CRLF", None),
            Self::InvalidArgCount => (b"invalid multibulk length", None),
            Self::InvalidBulkLength => (b"invalid bulk length", None),
            Self::ArgCountLineTooLong => (b"too big mbulk count string", None),
            Self::BulkLengthLineTooLong => (b"too big bulk count string", None),
        };
        let mut text = [b"ERR Protocol error: ", message].concat();
        if let Some(byte) = found {
            text.extend([byte, b'\'']);
        }
        write_error(out, &text);
    }
}

/// One complete command, borrowed from the input buffer. There is always at least one argument, the command name.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    raw: &'a [u8],
    args: &'a [Range<usize>],
}

impl<'a> Request<'a> {
    pub fn len(&self) -> usize {
        self.args.len()
    }

    /// The command exactly as it was received.
    pub fn raw(&self) -> &'a [u8] {
        self.raw
    }

    pub fn args_from(&self, first: usize) -> impl Iterator<Item = &'a [u8]> + use<'a> {
        let raw = self.raw;
        self.args[first..].iter().map(move |range| &raw[range.clone()])
    }
}

impl Index<usize> for Request<'_> {
    type Output = [u8];

    fn index(&self, i: usize) -> &[u8] {
        &self.raw[self.args[i].clone()]
    }
}

/// Collects input and cuts it into requests. It remembers how far it got into an incomplete request, so that a large one
/// that arrives in many pieces is not parsed again from its beginning each time.
#[derive(Default)]
pub struct RequestBuffer {
    data: Vec<u8>,
    /// Where the current request begins in `data`.
    start: usize,
    /// Bytes of the current request parsed so far.
    parsed: usize,
    /// Arguments that the current request still lacks; 0 means that its header has not been read.
    missing: usize,
    /// Arguments of the current request, relative to `start`.
    args: Vec<Range<usize>>,
}

impl RequestBuffer {
    pub fn extend(&mut self, input: &[u8]) {
        self.data.extend_from_slice(input);
    }

    /// Drops the requests that were already taken. Meant to be called once after taking all the complete ones.
    pub fn compact(&mut self) {
        self.data.drain(..self.start);
        self.start = 0;
        release_if_idle(&mut self.data);
    }

    /// Bytes that are not part of any request returned so far.
    pub fn pending(&self) -> usize {
        self.data.len() - self.start
    }

    /// Takes the next complete request, or `None` if more input is needed.
    pub fn next_request(&mut self) -> Result<Option<Request<'_>>, ProtocolError> {
        if self.missing == 0 && !self.parse_header()? {
            return Ok(None);
        }
        while self.missing > 0 {
            if !self.parse_arg()? {
                return Ok(None);
            }
        }
        let end = self.start + self.parsed;
        let raw = &self.data[self.start..end];
        self.start = end;
        self.parsed = 0;
        Ok(Some(Request { raw, args: &self.args }))
    }

    /// Reads `*<count>`, skipping empty arrays. Returns false if it is incomplete.
    fn parse_header(&mut self) -> Result<bool, ProtocolError> {
        loop {
            let input = &self.data[self.start..];
            match input.first() {
                None => return Ok(false),
                Some(b'*') => {}
                Some(&other) => return Err(ProtocolError::ExpectedArray(other)),
            }
            let Some((line, line_len)) = split_line(input, ProtocolError::ArgCountLineTooLong)? else {
                return Ok(false);
            };
            let count = parse_int(&line[1..])
                .filter(|&count| count <= MAX_ARGS)
                .ok_or(ProtocolError::InvalidArgCount)?;
            if count > 0 {
                self.parsed = line_len;
                self.missing = count as usize;
                self.args.clear();
                return Ok(true);
            }
            self.start += line_len;
        }
    }

    /// Reads one `$<length>` and its data. Returns false if it is incomplete.
    fn parse_arg(&mut self) -> Result<bool, ProtocolError> {
        let input = &self.data[self.start + self.parsed..];
        let Some((line, line_len)) = split_line(input, ProtocolError::BulkLengthLineTooLong)? else {
            return Ok(false);
        };
        match line.first() {
            Some(b'$') => {}
            // An empty line: what was found is its line end.
            None => return Err(ProtocolError::ExpectedBulk(b'\r')),
            Some(&other) => return Err(ProtocolError::ExpectedBulk(other)),
        }
        let len = parse_int(&line[1..])
            .filter(|len| (0..=MAX_BULK_LEN).contains(len))
            .ok_or(ProtocolError::InvalidBulkLength)? as usize;

        let Some(line_end) = input.get(line_len + len..line_len + len + 2) else {
            return Ok(false);
        };
        if line_end != b"\r\n" {
            return Err(ProtocolError::ExpectedLineEnd);
        }
        let arg_start = self.parsed + line_len;
        self.args.push(arg_start..arg_start + len);
        self.parsed = arg_start + len + 2;
        self.missing -= 1;
        Ok(true)
    }
}

/// Returns the first line of `input` and its length including CRLF, or `None` if the line is incomplete.
fn split_line(input: &[u8], too_long: ProtocolError) -> Result<Option<(&[u8], usize)>, ProtocolError> {
    let window = &input[..input.len().min(MAX_HEADER_LINE)];
    let Some(end) = window.iter().position(|&byte| byte == b'\r') else {
        return if input.len() > MAX_HEADER_LINE { Err(too_long) } else { Ok(None) };
    };
    match input.get(end + 1) {
        None => Ok(None),
        Some(b'\n') => Ok(Some((&input[..end], end + 2))),
        Some(_) => Err(ProtocolError::ExpectedLineEnd),
    }
}

/// Parses an integer as strictly as Redis: no spaces, plus sign, leading zeros or `-0`.
pub fn parse_int(text: &[u8]) -> Option<i64> {
    let digits = text.strip_prefix(b"-").unwrap_or(text);
    let canonical = match digits {
        [b'0'] => digits.len() == text.len(),
        [b'1'..=b'9', ..] => true,
        _ => false,
    };
    if !canonical {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

/// Appends the decimal form of `n`.
pub fn push_int(out: &mut Vec<u8>, n: i64) {
    let mut digits = [0; 20];
    let mut first = digits.len();
    let mut rest = n.unsigned_abs();
    loop {
        first -= 1;
        digits[first] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    if n < 0 {
        first -= 1;
        digits[first] = b'-';
    }
    out.extend_from_slice(&digits[first..]);
}

fn write_prefixed_int(out: &mut Vec<u8>, prefix: u8, n: i64) {
    out.push(prefix);
    push_int(out, n);
    out.extend_from_slice(b"\r\n");
}

pub fn write_int(out: &mut Vec<u8>, n: i64) {
    write_prefixed_int(out, b':', n);
}

pub fn write_array_header(out: &mut Vec<u8>, len: usize) {
    write_prefixed_int(out, b'*', len as i64);
}

pub fn write_bulk(out: &mut Vec<u8>, data: &[u8]) {
    write_prefixed_int(out, b'$', data.len() as i64);
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
}

pub fn write_simple(out: &mut Vec<u8>, text: &str) {
    out.push(b'+');
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(b"\r\n");
}

pub fn write_null(out: &mut Vec<u8>) {
    out.extend_from_slice(b"$-1\r\n");
}

pub fn write_null_array(out: &mut Vec<u8>) {
    out.extend_from_slice(b"*-1\r\n");
}

/// Writes an error reply. Line ends inside the message become spaces, because they would end the reply.
pub fn write_error(out: &mut Vec<u8>, message: &[u8]) {
    out.push(b'-');
    out.extend(message.iter().map(|&byte| if matches!(byte, b'\r' | b'\n') { b' ' } else { byte }));
    out.extend_from_slice(b"\r\n");
}

/// Returns the memory of a buffer that is empty but was once large.
pub fn release_if_idle(buffer: &mut Vec<u8>) {
    if buffer.is_empty() && buffer.capacity() > MAX_IDLE_CAPACITY {
        *buffer = Vec::new();
    }
}
