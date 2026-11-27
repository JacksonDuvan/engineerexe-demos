# httpbin-rs-axum: notes

A port of the vendored httpbin (`../httpbin-py`, Flask 3.1.3 / Werkzeug 3.1.9)
to Rust with tokio + axum. Written from the Python source and
`test_httpbin.py` only.

- Start: Thu Nov 26 17:32:23 -05 2026. End: Thu Nov 26 17:51:17 -05 2026.
- Result: `run_tests.py --label tests-only`: **122 of 122 passed** (8 local-only skipped).
- Test runs during the work: 1 run against a debug build (121/122: the
  `test_drip_chunked_has_no_content_length` failure, fixed), then the final run
  against the release build (122/122).

## Build and run

    cargo build --release
    BIND=127.0.0.1:18083 ./target/release/httpbin-rs-axum

Env vars: `BIND` (default `127.0.0.1:18083`), `ALLOWED_REDIRECT_DOMAINS`,
`HTTPBIN_TRACKING`, and `HTTPBIN_RESOURCES` (the Python package folder holding
`templates/` and `static/`; defaults to `../httpbin-py/httpbin` relative to the
crate, resolved at compile time).

## Crates (resolved versions)

axum 0.8.9 (hyper 1.13.0), tokio 1.54.1, tower-http 0.6.11 (ServeDir),
minijinja 2.24.0, serde_json 1.0.154 (preserve_order), flate2 1.1.11,
brotli 8.0.4, zstd 0.13.6, md-5 0.10.6, sha2 0.10.9, regex 1.13.2, rand 0.9.5,
uuid 1.29.3, httpdate 1.0.3, base64 0.22.1, percent-encoding 2.3.2,
form_urlencoded 1.2.3, futures-util 0.3.34, hex 0.4.3, bytes 1.12.2.

## Lines of Rust

`wc -l src/*.rs`: 3745 total (auth 331, cookies 123, dynamic 338, formats 367,
http 700, inspect 281, main 184, mt 104, redirects 157, status 523,
targets 355, util 282). Plus `tools/gen_spec.py` (84 lines of Python, run once).

## What is ported

All 58 Flask routes of `core.py`, the before/after-request hooks (nosniff,
CORS, `/dump/request` for any method before routing), Flask's automatic
HEAD/OPTIONS and 405s, Werkzeug's 404/405/500 HTML pages, and the helpers in
`helpers.py`, `redirect_targets.py`, `filters.py`, `utils.py`,
`structures.py`: response-headers validation and its Content-Length fixpoint
loop, Set-Cookie/attr[Domain] checks, redirect-target safety (a port of the
`urlsplit` parts it needs, inet_aton-style IPv4, IPv6 embedded IPv4), digest
auth (MD5/SHA-256/SHA-512, auth/auth-int/RFC 2069, stale_after and
require-cookie flows with the same cookies), the strict number parsers
(`parse_seconds`, `parse_integer`, `servable_status`), Server-Timing, drip
pacing, ranges, gzip/deflate/brotli/zstd.

- `/bytes` and `/stream-bytes` use a port of CPython's MT19937 with
  `random.Random(int)` seeding and `randint(0, 255)` (`_randbelow` with 9-bit
  draws), so seeded output is byte-identical (checked with seed=0).
- Templates are rendered at runtime from `../httpbin-py/httpbin/templates` with
  minijinja (Jinja-compatible), with a Rust `url_for` over a table of Flask
  endpoint names. Images and static files (`/static`, `/flasgger_static`) are
  read from `../httpbin-py/httpbin/` at runtime.
- `/spec.json`: **generated from the docstrings**. `tools/gen_spec.py` parses
  `core.py` with `ast` (it never imports httpbin), reads the YAML after `---`
  in each route's docstring, and writes `src/spec.json`, which is embedded
  with `include_str!`. It runs with the httpbin venv's PyYAML:
  `../httpbin-py/.venv/bin/python -I tools/gen_spec.py > src/spec.json`.

## Guesses and simplifications

1. **spec.json is an approximation of flasgger's output**: the `template` dict,
   plus one operation per route and method with the docstring YAML, `summary`
   (first line) and `description` (remaining lines joined with `<br/>`).
   Flasgger's exact extra fields, its ordering, and how it treats methods
   with per-method YAML blocks may differ.
2. JSON follows Flask (`sort_keys`, indent 2, `ensure_ascii`, trailing
   newline) with a small hand-written serializer. Floats echoed from a request
   body use serde_json's formatting, not Python `repr` (for example `1e20`
   vs `1e+20`).
3. `error_response` bodies keep Python's key order (status_code, error,
   detail); this is a guess from the dict literal.
4. Request headers: names title-cased as Werkzeug's EnvironHeaders does,
   repeated fields joined with `,` (my reading of gunicorn's behaviour),
   values decoded as Latin-1. Headers with `_` in the name are kept (gunicorn
   may drop them).
5. `request.url`: rebuilt from the Host header, Werkzeug's `quote` and
   `uri_to_iri` rules (my own port of them); IDNA hosts are not decoded.
6. Allow header on OPTIONS and 405: methods sorted alphabetically (Werkzeug's
   order comes from a set). For rules sharing a path (e.g. `/anything` and
   `/anything/<path>`) each rule lists only its own methods.
7. Status codes: Werkzeug accepts any integer; here codes outside 100-999 on
   `/status` are answered `400 Invalid status code`, and on `/drip?code=` with
   a 500. 1xx codes are passed to hyper as is (not checked how hyper treats a
   1xx final response).
8. `Set-Cookie` Domain: lower-cased, port and leading dots removed; no IDNA
   encoding (Werkzeug encodes with the `idna` codec).
9. Header names or values that hyper refuses (e.g. a space in a
   `/response-headers` key) are silently skipped; Werkzeug would send them or
   fail.
10. `/range` sleeps before every chunk; Python sleeps after full chunks and
    before the last partial one. Same total time.
11. `/drip` with a negative pause or delay does not sleep (Python would raise
    in the generator mid-stream).
12. Python's `int()`/`float()` are ported for ASCII digits only (Python also
    accepts other Unicode digits); integers are limited to i128, seeds to
    their absolute value up to 2^127.
13. `<int:n>` path segments: ASCII digits that fit in u64, otherwise 404.
14. Multipart parsing is hand-written (delimiters after CRLF, LF or CR; a
    part with a `filename` parameter is a file). It does not handle every
    edge case of Werkzeug's parser (e.g. RFC 2231 `filename*`).
15. Basic auth base64: strict alphabet and canonical padding, trailing bits
    allowed (my reading of `b64decode(validate=True)`). `/base64/:value`:
    non-alphabet characters dropped and padding required, as
    `urlsafe_b64decode`.
16. Static files are served by tower-http's ServeDir: no ETag and different
    caching headers from Flask's `send_from_directory`.
17. Gzip output differs byte-wise from Python's (header mtime); brotli uses
    the crate's default parameters (quality 11, lgwin 22, as Python's
    `brotli.compress`); zstd uses level 3 with `zstd::bulk`.
18. url_for in templates: minijinja passes keyword arguments in sorted
    order, so `url_for('redirect_to', url=..., status_code=307)` renders
    `?status_code=307&url=...` (Werkzeug keeps call order).
19. Digest nonce input uses the peer IP and the current time as a float;
    Python's `str(time.time())` formatting may differ (the nonce is random
    anyway).
20. `/dump/request` lists the headers hyper received (names lower-cased by
    hyper, then canonicalised), not gunicorn's environ; request target is
    taken from hyper's URI as sent.

## Round 1 (judge feedback: 482/505, 22 fingerprints)

- Start: Thu Nov 26 17:52:59 -05 2026. End: Thu Nov 26 18:07:18 -05 2026.
- Test suite after the changes: 122 of 122 passed (one run, release build).
- Lines changed in `src/*.rs` against a copy made before starting:
  +934 / -45 (new files: conn.rs 420, staticfiles.rs 244, urls.rs 96).
  `src/spec.json` regenerated (+6 / -47); `tools/gen_spec.py` rewritten
  (84 -> 136 lines). Rust total is now 4634 lines.
- New crates: hyper 1.13.0 and hyper-util 0.1.21 (the server loop is now
  explicit), tower 0.5.3, idna 1.1.0. tower-http is no longer used.
  minijinja gets its `preserve_order` feature; tokio gets `fs`.

The fixes follow the Python source and the venv's Flask 3.1.3, Werkzeug
3.1.9, gunicorn 26.2.0 and flasgger 0.9.7.1. Production runs under
`gunicorn -k gevent` (Procfile, Dockerfile).

| Fingerprint | Cause | Fix |
|---|---|---|
| status, etag, cache `content-type` extra (304) | Werkzeug's `get_wsgi_headers` calls `remove_entity_headers` on a 304, which drops Content-Type, Content-Length, Last-Modified, Allow, Content-Encoding, Content-Range, Content-Language and Content-MD5. Expires and Content-Location stay. | Done for every response in `conn::finalize`. |
| status `proxy-authenticate` extra (407) | gunicorn's `process_headers` drops hop-by-hop headers (`util.hop_headers`: connection, keep-alive, proxy-authenticate, proxy-authorization, te, trailers, transfer-encoding, upgrade, server, date). It keeps Upgrade only for websocket. | Same list removed in `conn::finalize`. gunicorn also strips spaces and tabs around values, which is done too. |
| status `reference-RemoteDisconnected` (/status/100) | gunicorn writes the 1xx status line and headers and then nothing more: the body is omitted for 1xx and keep-alive stays on. The client treats 1xx as interim and waits until the connection closes. | Any final status below 200 now closes the connection without a response. The service returns an error, so hyper drops the connection. |
| response-headers: CORS, nosniff and content-type missing, body bytes (raw `<` in the query) | The `http` crate refuses `<`, `>` (and in paths `` ` ``, `^`...) in a request target, so hyper answered a bare 400 before the app ran. gunicorn accepts any target that starts with "/" and passes it on. | `conn::TargetFixer` wraps the socket and percent-encodes only those bytes in each request line before hyper parses it. It follows Content-Length and chunked framing to find each request line. It keeps the target as sent, which `Req::query()` (QUERY_STRING) and `/dump/request` (RAW_URI) now use. |
| cache `content-type` extra | The same 304 entity-header removal (the request must have been conditional). | As above. |
| formats `/legacy` body bytes | `url_for` query arguments came out sorted: minijinja passes kwargs in a sorted map, while Werkzeug's `_encode_query_vars` keeps call order (`sort_parameters` is off). Also, minijinja's HTML escaping escapes "/" as `&#x2f;` and MarkupSafe does not. | minijinja `preserve_order`. A formatter escapes exactly as MarkupSafe does (& < > " '). `url_for` quotes like Werkzeug's `_urlencode` (`quote_plus`, safe `!$'()*,/:;?@`). Checked: /legacy, / and /forms/post now render byte-identical to Jinja2 + Werkzeug's routing `Map.build`, run on the templates with the venv's libraries (not the httpbin app). |
| docs `/` body bytes | The same "/" escaping (`fetch("&#x2f;spec.json")`, stylesheet and script URLs). | Formatter above. Also added flasgger's `?json=<non-empty>` answer from `APIDocsView.get`. |
| docs spec.json `.delete.description` value | I guessed how flasgger builds operations, and guessed wrong. `parse_docstring` with NO_SANITIZER keeps the lines between the first line and `---` raw, trailing newline included: "allow settings the stale_after argument.\n". `get_apispecs` copies only summary, description, responses (str keys), parameters (top-level, or the verb block's only for get/post/put/delete) and the OPTIONAL_FIELDS (tags, consumes, produces, schemes, security, deprecated, operationId, externalDocs). `get_specs` leaves out views without YAML (/legacy, /forms/post, /links/<n>), so 55 paths, not 58. | `tools/gen_spec.py` rewritten to follow that code. |
| docs flasgger_static: cache-control, content-disposition, etag missing; content-type value | Flask serves static files with `send_from_directory` → Werkzeug `send_file`. That sends Content-Type from `mimetypes.guess_type` plus `get_content_type` (charset for text/*), `Content-Disposition: inline; filename=...`, Last-Modified, `Cache-Control: no-cache` (SEND_FILE_MAX_AGE_DEFAULT is None), `ETag "{st_mtime}-{size}-{adler32(path)}"`, and `make_conditional` (Accept-Ranges, 304/412, single byte ranges, 416). | `staticfiles.rs` replaces tower-http's ServeDir. The path in the ETag is the absolute static folder (`os.path.abspath`) joined with the file name, and mtime is written as Python's float repr. |
| cookies-set `set-cookie` value (`/cookies/set/%C3%B1/x`) | Werkzeug's `dump_cookie` sends a non-ASCII key as `key.encode().decode('latin1')`, and gunicorn then encodes headers as Latin-1. So the key goes out as its UTF-8 bytes. I had sent the Latin-1 byte. | Key written as its UTF-8 bytes. |
| delay `/delay/inf`: 400 instead of 200, server-timing and args missing | `parse_seconds` returns `float(text)` as soon as `INFINITE_SECONDS` matches. Only an overflowing decimal is "out of range". So inf → `min(inf, 10)` → a 10 s delay and a 200. I had refused it. | Ported as written; -inf gives the "shorter than 0s" 400. |

Related behaviour ported while reading the same code (no fingerprint seen):

- Every Location header goes through Werkzeug's `iri_to_uri`, my port of it in `urls.rs`. It lower-cases the host and IDNA-encodes it (idna crate for non-ASCII), quotes path, query and fragment, and checks the port. The last Location wins. Where `iri_to_uri` raises (bad port or label), gunicorn answers its own 500 page.
- /response-headers:
  - A value with CR or LF makes Werkzeug's `Headers.add` raise, so Flask answers its 500 page.
  - A header name outside gunicorn's TOKEN_RE, or a value outside HEADER_VALUE_RE (e.g. a character above U+00FF), makes gunicorn answer `400 Bad Request` with its HTML page ("Invalid HTTP header name: %r" / "Invalid HTTP Header: %r", Python repr, html-escaped) and `Connection: close`. That page has no app headers.
- 204: Content-Length removed.
- hyper's `half_close(true)`: a client that shuts its write side still gets its answer, as with gunicorn.

New guesses and simplifications in round 1:

21. `TargetFixer` follows Content-Length and chunked framing itself. A request
    whose framing it cannot read (a head over 64 KiB, a bad chunk size,
    Upgrade/CONNECT) switches that connection to pass-through.
22. The Location read back in `finalize` is decoded as UTF-8 when it holds
    characters above U+00FF, else as Latin-1. That mirrors how
    `http::header_value` wrote it; a Latin-1 value whose bytes happen to be
    valid UTF-8 with such characters would be misread.
23. Static files: mimetypes map hard-coded from this machine's Python 3.12
    (`.ico` → image/x-icon, `.js` → text/javascript). If-Range and
    multi-range requests are not ported (multi-range gives a 416, as
    Werkzeug's `range_for_length` does). ETag comparison for If-None-Match is
    simplified (W/ and quotes stripped). Non-ASCII file names
    (`filename*=`) are not handled.
24. gunicorn's own `Server: gunicorn` header is not sent (hyper adds Date).
25. `/drip?code=1xx` also drops the connection; that follows from the
    generic rule, not checked separately.

## Round 2 (judge feedback: 503/505, 1 fingerprint)

- Start: Thu Nov 26 18:09:13 -05 2026. End: Thu Nov 26 18:10:07 -05 2026.
- Test suite: 122 of 122 passed (one run, release build).
- Lines changed in `src/*.rs`: +2 / -1 (formats.rs). Rust total 4635 lines.

| Fingerprint | Cause | Fix |
|---|---|---|
| formats `/legacy` body bytes (first difference at offset 5180, 14246 vs 14240 bytes) | My url_for endpoint table mapped `view_landing_page` to `/`. In core.py that function is routed at `/legacy`; `/` is flasgger's Swagger page (`specs_route`). So `{{ url_for('view_landing_page') }}` in httpbin.1.html must render `/legacy`, 6 bytes longer. My round-1 Jinja2 check reused the same table, so it could not catch this. | Table entry fixed. A script now checks every table entry against the first `@app.route` of the function of that name in core.py: this was the only mismatch. `/legacy` is now 14246 bytes. |
