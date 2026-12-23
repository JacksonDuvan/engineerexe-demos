//! The `Cookie` and `Set-Cookie` headers.

use crate::clock::http_date;
use crate::response::{HttpError, INTERNAL, Response};
use crate::text::{from_latin1, quote};
use crate::urls::ascii_host;

/// Each cookie once, with its first value.
pub fn parse_cookies(header: &str) -> Vec<(String, String)> {
    let mut cookies: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while at < header.len() {
        match parse_cookie(header, at) {
            Some((key, value, end)) => {
                if !cookies.iter().any(|(known, _)| known == key) {
                    cookies.push((key.to_string(), value));
                }
                at = end;
            }
            None => match header[at..].find(';') {
                Some(next) => at += next + 1,
                None => break,
            },
        }
    }
    cookies
}

/// One `key=value;` and the place after it, or `None` if it isn't well formed.
fn parse_cookie(header: &str, start: usize) -> Option<(&str, String, usize)> {
    let bytes = header.as_bytes();
    let run = |from: usize, accepts: &dyn Fn(u8) -> bool| {
        from + bytes[from..].iter().take_while(|&&byte| accepts(byte)).count()
    };
    let is_blank = |byte: u8| byte == b' ' || byte == b'\t';
    let key_start = run(start, &is_blank);
    let key_end = run(key_start, &|byte| !b" \t=\";".contains(&byte));
    if key_end == key_start {
        return None;
    }
    let mut end = run(key_end, &is_blank);
    let mut value = String::new();
    if bytes.get(end) == Some(&b'=') {
        let value_start = run(end + 1, &is_blank);
        if bytes.get(value_start) == Some(&b'"') {
            let mut at = value_start + 1;
            while *bytes.get(at)? != b'"' {
                at += if bytes[at] == b'\\' { 2 } else { 1 };
            }
            value = unslash(&bytes[value_start + 1..at]);
            end = at + 1;
        } else {
            end = run(value_start, &|byte| !b" \t\";".contains(&byte));
            value.push_str(&header[value_start..end]);
        }
    }
    end = run(end, &is_blank);
    match bytes.get(end) {
        None => Some((&header[key_start..key_end], value, end)),
        Some(b';') => Some((&header[key_start..key_end], value, end + 1)),
        _ => None,
    }
}

/// Undoes `\"` and octal escapes such as `\054`.
fn unslash(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        rest = match rest {
            [] => break,
            [b'\\', a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', after @ ..] => {
                out.push((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'));
                after
            }
            [b'\\', other, after @ ..] => {
                out.push(*other);
                after
            }
            [other, after @ ..] => {
                out.push(*other);
                after
            }
        };
    }
    String::from_utf8_lossy(&out).to_string()
}

#[derive(Clone)]
pub struct CookieAttributes {
    pub domain: Option<String>,
    pub path: Option<String>,
    pub is_secure: bool,
    pub is_http_only: bool,
    pub same_site: Option<&'static str>,
}

impl CookieAttributes {
    pub fn new(is_secure: bool) -> CookieAttributes {
        CookieAttributes {
            domain: None,
            path: Some("/".to_string()),
            is_secure,
            is_http_only: false,
            same_site: None,
        }
    }
}

impl Response {
    pub fn set_cookie(
        &mut self,
        key: &str,
        value: &str,
        attributes: &CookieAttributes,
    ) -> Result<(), HttpError> {
        self.write_cookie(key, value, attributes, false)
    }

    pub fn delete_cookie(&mut self, key: &str, attributes: &CookieAttributes) -> Result<(), HttpError> {
        self.write_cookie(key, "", attributes, true)
    }

    fn write_cookie(
        &mut self,
        key: &str,
        value: &str,
        attributes: &CookieAttributes,
        is_expired: bool,
    ) -> Result<(), HttpError> {
        // The key's UTF-8 bytes are sent as they are.
        let mut cookie = format!("{}={}", from_latin1(key.as_bytes()), quote_value(value));
        if let Some(domain) = &attributes.domain {
            let name = domain.split(':').next().unwrap_or("").trim_start_matches('.');
            cookie.push_str("; Domain=");
            cookie.push_str(&ascii_host(name).ok_or(INTERNAL)?);
        }
        if is_expired {
            cookie.push_str(&format!("; Expires={}; Max-Age=0", http_date(0)));
        }
        if attributes.is_secure {
            cookie.push_str("; Secure");
        }
        if attributes.is_http_only {
            cookie.push_str("; HttpOnly");
        }
        if let Some(path) = &attributes.path {
            cookie.push_str("; Path=");
            cookie.push_str(&quote(path.as_bytes(), "%!$&'()*+,/:=@"));
        }
        if let Some(same_site) = attributes.same_site {
            cookie.push_str("; SameSite=");
            cookie.push_str(same_site);
        }
        self.headers.add("Set-Cookie", &cookie);
        Ok(())
    }
}

/// Puts a value in quotes if it needs them, with escapes for what can't be in a cookie.
fn quote_value(value: &str) -> String {
    let is_plain = |byte: u8| {
        byte.is_ascii_alphanumeric() || b"_!#$%&'()*+-./:<=>?@[]^`{|}~".contains(&byte)
    };
    if value.bytes().all(is_plain) {
        return value.to_string();
    }
    let mut out = String::from("\"");
    for byte in value.bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0..=0x1f | b',' | b';' | 0x7f..=0xff => out.push_str(&format!("\\{:03o}", byte)),
            _ => out.push(byte as char),
        }
    }
    out.push('"');
    out
}
