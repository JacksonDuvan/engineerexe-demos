# httpbin-rs: port notes (round 0)

Port of httpbin 0.9.2 as vendored in `../httpbin-py` (Flask 3.1.3, Werkzeug
3.1.9, flasgger, served by gunicorn 26.2.0 with `-k gevent`) to Rust.

The target was not "an httpbin in Rust" but "what this deployment puts on the
wire", so the port reproduces three layers:

1. **gunicorn** (`src/server.rs`): its pure-Python HTTP/1.x parser (gunicorn_h1c
   is not installed in the venv), its checks and error pages (400/417/431/500/501
   with `Connection: close`), header policy (`X-Forwarded-Proto`/`-Protocol`/`-Ssl`
   trusted from 127.0.0.1 and ::1, underscore headers dropped except
   `SCRIPT_NAME`/`PATH_INFO`, duplicate `Host`/`Content-Type` refused),
   `Expect: 100-continue`, chunked request bodies, the default response headers
   (`Server: gunicorn`, `Date`, `Connection`, `Transfer-Encoding: chunked`),
   hop-by-hop filtering (so `/status/407` loses `Proxy-Authenticate`), header
   name/value validation, keep-alive rules and the 2 s keep-alive timeout,
   `SCRIPT_NAME` handling.
2. **Werkzeug/Flask** (`src/werkzeug.rs`, `src/request.rs`, `src/response.rs`,
   `src/app.rs`): the ordered `Headers` semantics (`set` replaces in place),
   default `Content-Type`, `Content-Length` placement, status line text
   (`418 I'M A TEAPOT`, `299 UNKNOWN`), `get_wsgi_headers` (Location via
   `iri_to_uri`, 204/304 handling), HEAD and 1xx/204/304 bodies, routing
   (converters, strict slashes, merge_slashes 308 redirects, 404/405 with
   `Allow`), automatic OPTIONS, the HTML error pages, `after_request` order
   (CORS then nosniff), request parsing (`args` via `parse_qsl` with
   `werkzeug.url_quote`, `request.url`/`host` with host validation, cookies,
   `parse_options_header`, urlencoded and multipart form parsing with the Flask
   3.1 limits 500000 bytes / 1000 parts, `Authorization` parsing incl. strict
   base64), `dump_cookie`, `send_file` for `/static` and `/flasgger_static`
   (ETag `"{mtime}-{size}-{adler32(path)}"`, Last-Modified, Range, 304/412/416).
3. **httpbin** (`src/helpers.rs`, `src/app.rs`): all 58 routes of core.py, plus
   helpers.py, redirect_targets.py and utils.py.

Supporting ports: `src/pyjson.rs` (Python `json.loads`/`dumps`: sort_keys,
indent 2, ensure_ascii, lone surrogates, NaN/Infinity, big ints, float repr),
`src/pyfmt.rs` (`int()`, `float()`, `repr(float)`, `%g`, `%.2f` with
correct rounding, `repr(str)`, `str.title()`, `round()`), `src/urls.rs`
(`urlsplit`/`urlunsplit` of Python 3.12.7, `quote`/`unquote`, `parse_qsl`,
`uri_to_iri`/`iri_to_uri`, punycode), `src/mt.rs` (CPython `random.Random`:
MT19937 `init_by_array` from `abs(seed)` as 32-bit words, `getrandbits`,
`_randbelow`, `randint`, `random`, `uniform`).

## Crates

| crate | version | used for |
|---|---|---|
| tokio | 1.54.1 | runtime, TCP, timers (no axum/hyper: the server is hand-written to control the wire format) |
| regex | 1.13.2 | ports of the Python regexes |
| flate2 | 1.1.11 (feature `zlib`, system libz) | `/gzip` (raw deflate level 4 in a hand-built gzip header) and `/deflate` (zlib level 6) |
| brotli | 8.0.4 | `/brotli` (quality 11, lgwin 22) |
| zstd | 0.13.6 (libzstd 1.5.7) | `/zstd` (level 3) |
| md-5 | 0.10.6 | digest auth MD5 |
| sha2 | 0.10.9 | digest auth SHA-256/SHA-512 |
| getrandom | 0.2.17 | uuid4, nonces, unseeded `random.Random()` |
| adler2 | 2.0.1 | static-file ETag checksum |
| crc32fast | 1.5.6 | gzip trailer |
| unicode-normalization | 0.1.26 | NFKC check in `urlsplit` (`_checknetloc`) |

Compression output was checked byte for byte: the body returned by each of
`/gzip`, `/deflate`, `/brotli`, `/zstd` was decompressed and recompressed with
the venv's Python libraries (gzip with the same mtime), and the bytes are equal.

## Size

`wc -l src/*.rs`: **7060** lines, blank lines and comments included
(helpers.rs 1493, app.rs 1267, werkzeug.rs 1057, server.rs 671, urls.rs 629,
pyjson.rs 489, pyfmt.rs 364, statics.rs 346, request.rs 338, response.rs 237,
mt.rs 140, main.rs 29). Plus 6 captured files in `captured/`.

## Captured from the original (not generated)

Fetched once from the running original (http://127.0.0.1:18081) into
`captured/` and embedded with `include_str!`:

- `/spec.json` (flasgger builds it from the docstrings) -> `captured/spec.json`.
  It does not depend on the request (checked with another Host and
  `X-Forwarded-Proto`).
- `/?json=1` -> `captured/apidocs.json`.
- Jinja-rendered pages that use `url_for`/`include`: `/` (flasgger
  index.html + footer), `/legacy` (index.html + httpbin.1.html),
  `/forms/post`, `/oauth2-redirect.html`.

Embedded directly from `httpbin/templates` (no Jinja syntax, one trailing
newline removed as Jinja does): `moby.html` (`/html`), `sample.xml` (`/xml`),
`UTF-8-demo.txt` (`/encoding/utf8`), and the four images.

Static files (`/static/...`, `/flasgger_static/...`) are read at run time from
`../httpbin-py/httpbin/static` (path canonicalised from the crate directory, or
`HTTPBIN_PY_PACKAGE_DIR`) so that `Last-Modified` and the ETag (mtime, size,
adler32 of the absolute path) match the original.

## Guesses and simplifications

1. **`Allow` header order is hard-coded.** Werkzeug builds it from a Python
   `set`, whose iteration order depends on per-process string hash
   randomisation. I copied the order the running original gives for each
   route (e.g. `HEAD, OPTIONS, GET`, `HEAD, QUERY, POST, GET, TRACE, PATCH,
   PUT, OPTIONS, DELETE`). If the original is restarted, its order can change.
2. **JSON recursion limits were measured, not derived.** In the original,
   `json.loads` raises RecursionError (500) above 9986 nested containers, and
   `jsonify` (indent=2, pure-Python encoder) raises above 970 levels of output
   nesting (969 levels inside the `json` key). The port uses these two numbers.
   They depend on the Python stack depth at that point, so other call paths
   could differ.
3. **gevent `time.sleep`**: under gunicorn's gevent worker `time.sleep` is
   `gevent.sleep`. Measured: a negative value returns at once, NaN, infinity
   and `1e10` never return within 2 s. The port waits forever for NaN and for
   values above 1e12 s; the 1e12 threshold is my guess (anything that large
   never returns in practice anyway).
4. **Unicode digits.** Python's `int()`, `float()`, `str.isdigit()` and the
   `\d` in Werkzeug's int converter accept non-ASCII decimal digits (e.g.
   Arabic-Indic). The port accepts ASCII digits only.
5. **Big integers** are kept as exact decimal text plus an `i128` value
   saturated at about ±1.7e38. Text output (`/cache/<n>`, `/links/<n>`,
   `/redirect/<n>` decrement, status line) is exact; comparisons on values
   beyond i128 use the saturated value.
6. **IDNA.** `uri_to_iri` (used for `request.url`) decodes `xn--` labels with
   punycode and checks the round trip with lower-casing only, not full
   nameprep. `iri_to_uri` and cookie domains encode non-ASCII labels as
   lower-case + punycode without nameprep. ASCII hosts (the normal case, and
   the only case the Host validation lets through) are exact.
7. **`repr()` of non-ASCII text** in gunicorn error messages uses an
   approximation of `str.isprintable()`.
8. **Request bodies are read eagerly** before the app runs (gunicorn reads
   them lazily). Consequences: a malformed chunked body gives the Flask 500
   page only when the view reads the body (same as the original, which raises
   when Flask reads it) and the connection is closed afterwards; a client that
   closes mid-body gets no response (the original also gets no response in
   that case). A `Content-Length` body is waited for completely; gunicorn
   would hand the app a short body if the client half-closed.
9. **TCP reset.** When the original closes a connection with unread request
   bytes (e.g. after a 413), the kernel sends RST; the port closes normally.
   The response bytes are the same.
10. **Static files**: `mimetypes.guess_type` is replaced by a small table
    covering the files that exist (css, js, txt, ico, png, ...; unknown ->
    `application/octet-stream`); `If-Modified-Since` is parsed only in the
    IMF-fixdate form; any `If-Range` header disables range handling (Werkzeug
    evaluates it); `Date` added by `make_conditional` is dropped, as gunicorn
    drops it.
11. **A multipart part without a `name`** gets the key `None` in Python: the
    port writes it as `"null"` when it is the only key and returns 500 when it
    is mixed with named keys (Python cannot sort None with str). Verified
    against the original for the cases I tried.
12. **NFKC** in `urlsplit` uses the `unicode-normalization` crate; its Unicode
    version may differ from Python 3.12's.
13. **Host fallback.** Without a `Host` header the URL uses the port's own
    bound address (as gunicorn uses its own), so it shows 18082 instead of
    18081.

## Not ported

- `BUGSNAG_API_KEY`, `DEBUG`, `HTTPBIN_TRACKING` (tracking scripts in the
  templates) environment switches: the port behaves as the original does with
  them unset. `ALLOWED_REDIRECT_DOMAINS` is ported.
- The `if __name__ == "__main__"` argparse entry point, and `filters.x_runtime`
  (unused by any route).
- flasgger's spec generation (captured instead, see above).
- gunicorn features off by default: HTTP/2 (h2c), PROXY protocol, the
  `permit_*`/`casefold_http_method` flags, other limit settings. A
  `SCRIPT_NAME` header is honoured for routing, `request.url`, `url_for` and
  redirects, but not inside the captured template pages.

## Verification

- httpbin's own suite (`tools/run_tests.py`, 122 HTTP tests): 122/122 against
  the release binary.
- Byte-for-byte comparison (minus `Date`) of about 330 hand-written requests
  against the original, covering every route, HEAD/OPTIONS/405/404/308,
  gunicorn parse errors, chunked bodies, multipart/urlencoded edge cases, JSON
  edge cases, cookies, digest auth flows (nonces masked), compression, Range,
  static files, `SCRIPT_NAME`, `X-Forwarded-*`. Remaining known differences:
  random values (uuid, ETag of `/cache`, nonces, multipart boundaries chosen
  by the client) and the TCP reset in item 9. The hidden judge and its corpus
  were not used.

## Round 1

Paused 16:01:10 for the user's test battery; resumed 17:32:19 (all times
-05, 2026-11-26).

Judge report (shape only): `POST /delay/inf` answered 400 instead of 200,
without `Server-Timing` and without the get_dict body.

Cause, read from `helpers.parse_seconds`: its first statement is
`if INFINITE_SECONDS.fullmatch(text): return float(text)`, which returns
infinity *before* the later "value out of range" check (that check only sees
values that overflow while parsing digits, like `1e999`). My port raised
"value out of range" for the inf/infinity spellings too. In Python, `inf` then
passes `delay < 0`, `min(delay, 10)` caps it at 10 s, and the normal 200 JSON
with `Server-Timing: initial_delay;dur=10000.00` follows; `-inf` gives the
400 "duration -infs shorter than 0s".

Fix: `parse_seconds` returns `float(text)` for those spellings (3 lines added,
1 removed in `src/helpers.rs`). Checked byte for byte against the original:
`/delay/inf` (POST), `/delay/-Infinity`, `/delay/INFINITY`, `/delay/+inf`,
`/delay/infx`. Test suite: 122/122.

## Round 2 (performance)

Started 19:08:08, ended 19:09:24 (-05, 2026-11-26).

A profile under load showed most CPU in `regex::Regex::new`: the literal
port compiled patterns on every call, while Python's `re` module caches
compiled patterns. Every fixed pattern is now compiled once, through two
macros in `src/main.rs` (`static_re!`, `static_bytes_re!`, each a
`std::sync::OnceLock` per call site). No behaviour change: same patterns,
same call sites.

- 17 patterns moved: `merge_slashes` (app.rs), `parse_integer`,
  `parse_seconds` (3), `servable_status`, `response_headers_status`,
  `parse_multi_value_header` (helpers.rs), `py_float` (pyfmt.rs),
  `parse_etags`, `parse_http_date`, `plain_int` (statics.rs),
  `host_is_trusted` (request.rs), the IPvFuture check in `urlsplit`
  (urls.rs), and the blank-line, line-break and header-continuation patterns
  of the multipart parser (werkzeug.rs).
- Already cached before: the media-parameter, scheme, `parse_options_header`
  and cookie patterns.
- Still compiled per request, on purpose: the multipart preamble and boundary
  patterns, which embed the request's boundary. Python also builds those per
  request (`re.compile` inside `MultipartDecoder.__init__`, which gets cache
  hits only for repeated boundaries).
- Diff against `src-round1/`: 36 lines added, 20 removed (`diff -r`);
  7078 lines in `src/`.
- Built with `cargo build --release --target-dir target-perf`; the round-1
  binary `target/release/httpbin-rs` is unchanged (same SHA-1 before and
  after).
- Test suite against `target-perf/release/httpbin-rs` on 18082: 122/122.
  The byte comparison scripts against the original could not run this round:
  127.0.0.1:18081 was not answering.
