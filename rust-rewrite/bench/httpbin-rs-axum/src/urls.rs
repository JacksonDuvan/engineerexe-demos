//! Werkzeug's `iri_to_uri`, which `get_wsgi_headers` applies to every
//! Location header, with Python's `urlsplit`/`urlunsplit` around it.

use crate::targets::{hostname, split_url};
use crate::util::quote;

/// Python's "idna" codec for a host name; None where it raises.
fn encode_idna(host: &str) -> Option<String> {
    if host.is_ascii() {
        let labels: Vec<&str> = host.split('.').collect();
        let (last, rest) = labels.split_last()?;
        if rest.iter().any(|l| l.is_empty() || l.len() > 63) || last.len() > 63 {
            return None;
        }
        return Some(host.to_string());
    }
    idna::domain_to_ascii(host).ok()
}

/// `iri_to_uri(iri)`; None where Werkzeug raises (an invalid URL, port or
/// host name), which ends in a 500 from gunicorn.
pub fn iri_to_uri(iri: &str) -> Option<String> {
    let parts = split_url(iri)?;
    let path = quote(&parts.path, "%!$&'()*+,/:;=@");
    let query = quote(&parts.query, "%!$&'()*+,/:;=?@");
    let fragment = quote(&parts.fragment, "%!#$&'()*+,/:;=?@");

    let (userinfo, hostinfo) = match parts.netloc.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, parts.netloc.as_str()),
    };
    let port = match hostinfo.split_once('[') {
        Some((_, bracketed)) => bracketed.split_once(']').map(|(_, p)| p).unwrap_or("").split_once(':').map(|(_, p)| p),
        None => hostinfo.split_once(':').map(|(_, p)| p),
    }
    .filter(|p| !p.is_empty());
    let port = match port {
        Some(p) => {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let value: u32 = p.parse().ok().filter(|v| *v <= 65535)?;
            Some(value)
        }
        None => None,
    };

    let host = hostname(&parts.netloc);
    let mut netloc = if host.is_empty() { String::new() } else { encode_idna(&host)? };
    if netloc.contains(':') {
        netloc = format!("[{netloc}]");
    }
    if let Some(port) = port {
        netloc = format!("{netloc}:{port}");
    }
    if let Some(userinfo) = userinfo {
        let safe = "%!$&'()*+,;=";
        let auth = match userinfo.split_once(':') {
            Some((user, password)) => format!("{}:{}", quote(user, safe), quote(password, safe)),
            None => quote(userinfo, safe),
        };
        netloc = format!("{auth}@{netloc}");
    }
    Some(urlunsplit(&parts.scheme, &netloc, &path, &query, &fragment))
}

/// Schemes Python's urllib treats as having a netloc.
const USES_NETLOC: &[&str] = &[
    "", "ftp", "http", "gopher", "nntp", "telnet", "imap", "wais", "file", "mms", "https", "shttp",
    "snews", "prospero", "rtsp", "rtsps", "rtspu", "rsync", "svn", "svn+ssh", "sftp", "nfs", "git",
    "git+ssh", "ws", "wss", "itms-services",
];

fn urlunsplit(scheme: &str, netloc: &str, path: &str, query: &str, fragment: &str) -> String {
    let mut url = path.to_string();
    if !netloc.is_empty() {
        if !url.is_empty() && !url.starts_with('/') {
            url = format!("/{url}");
        }
        url = format!("//{netloc}{url}");
    } else if url.starts_with("//") {
        url = format!("//{url}");
    } else if !scheme.is_empty() && USES_NETLOC.contains(&scheme) && (url.is_empty() || url.starts_with('/')) {
        url = format!("//{url}");
    }
    if !scheme.is_empty() {
        url = format!("{scheme}:{url}");
    }
    if !query.is_empty() {
        url = format!("{url}?{query}");
    }
    if !fragment.is_empty() {
        url = format!("{url}#{fragment}");
    }
    url
}
