# httpbin-go: notes on the Go port

## Facts

- Go: go1.27.5 darwin/arm64. Server: standard library `net/http` with Go 1.22+ `ServeMux` method/wildcard patterns.
- Modules (go.mod):
  - `github.com/andybalholm/brotli v1.3.0` (for /brotli)
  - `github.com/klauspost/compress v1.21.0` (zstd, for /zstd)
- Lines of Go (`wc -l *.go`): 3945 in total (auth.go 257, dump.go 67, handlers.go 1195, helpers.go 648, main.go 198, multidict.go 162, pyrandom.go 113, redirect_targets.go 467, request.go 368, response.go 276, templates.go 194). None of the .go files are generated.
- Generated file: `spec.json` (3347 lines), made by `gen/gen_spec.py` (145 lines of Python, not counted above) and embedded in the binary with `go:embed`.
- Build: `go build -o httpbin-go .` (default flags). Listens on `$BIND`, default `127.0.0.1:18084`.
- Start: Mon Dec 21 08:11:28 -05 2026. End: Mon Dec 21 08:37:39 -05 2026 (26 min 11 s in total).
- Test-suite runs (tools/run_tests.py, `--no-log`), 2 in total:
  1. 08:36:30 to 08:36:39, first run after the code compiled: 122 run, 122 passed (8 local-only skipped).
  2. 08:37:04, final run after the final build: 122 run, 122 passed (8 local-only skipped).
  Before run 1 I only checked by hand with curl (a path-value bug made every `{n}` route answer 404; fixed before run 1).

## What is ported

All 58 Flask routes of httpbin/core.py, plus Flask's `/static/<path>` and flasgger's `/flasgger_static/<path>` and `/spec.json`, and the hooks:
- before_request: `/dump/request` for every method (even unknown ones). Chunked request bodies are accepted (the gunicorn branch of the Python hook), not refused with 501.
- after_request: `X-Content-Type-Options: nosniff` and the CORS headers on every response (including 404/405/500), replacing what a handler set.
- Werkzeug-style 404/405 HTML pages; Flask's automatic OPTIONS answer (200, empty, `Allow`); panics become Werkzeug's 500 page.
- helpers.py, filters.py (gzip level 4, zlib deflate, brotli quality 11, zstd default level), redirect_targets.py (including a port of Python 3.12 `urlsplit`), structures.py (CaseInsensitiveDict lookups where the Python used them, case-sensitive `.get` where the Python used `dict.get`), utils.py (weighted choice).
- `random.Random(seed)` is reimplemented (MT19937 with CPython's int seeding and `randint(0,255)` via `getrandbits(9)` rejection), so `/bytes/N?seed=S` and `/stream-bytes` give the same bytes as the Python service.
- Digest auth: challenge format, stale/last_nonce/fake cookies, auth / auth-int / RFC 2069, MD5 / SHA-256 / SHA-512, Werkzeug's Authorization parsing (`parse_list_header`, `parse_dict_header`).

## Templates, static files, spec.json

- Templates and static files are read at runtime from `../httpbin-py/httpbin/{templates,static}` (relative to the executable's directory, then the working directory; `$HTTPBIN_ASSETS` overrides). Not embedded.
- No Jinja engine: a small renderer handles the constructs these templates use: `{% include %}`, `{% if flag %}...{% endif %}` (`tracking_enabled` from `$HTTPBIN_TRACKING`, `config.JWT_AUTH_URL_RULE` always false), `{{ url_for(...) }}` from a table of endpoint rules, `{{ title }}` and `{{ specs[0]['url'] }}`. It autoescapes in .html/.xml and drops one trailing newline per template, as Jinja does.
- `/spec.json`: generated, not hand-written. `gen/gen_spec.py` parses core.py with `ast` (it does not import or run the Flask app), reads each view's docstring YAML after `---` with PyYAML from the httpbin venv, and builds a Swagger 2.0 document the way flasgger does (one operation per route method without HEAD/OPTIONS, summary/description from the docstring, parameters/responses/tags/produces/consumes, `<conv:name>` to `{name}`). Regenerate with `../httpbin-py/.venv/bin/python -I gen/gen_spec.py ../httpbin-py/httpbin > spec.json`. It is an approximation of flasgger's output: e.g. `info.termsOfService` "/tos" is my guess of flasgger's default, and flasgger's definitions handling is reduced to an empty `definitions`.

## Guesses and simplifications

- JSON: Go's encoder with sorted keys, 2-space indent, no HTML escaping, and a pass that escapes non-ASCII as `\uXXXX` (Python's ensure_ascii). Differences left: Go writes a float like `1.0` as `1`; numbers in echoed JSON bodies are re-encoded by Go.
- `/stream/N` lines: keys in Python's insertion order at the top level and `", "`/`": "` separators, but nested `args`/`headers` keys are sorted (Python keeps environ order).
- Request headers in echoes: Go's canonical names re-cased with Python's `str.title()` rules; repeated fields joined with "," (as gunicorn does). Headers with underscores are kept (gunicorn may drop them).
- `url` field: `scheme://Host` + path and raw query, percent-encoding ASCII characters outside Werkzeug's safe set and keeping non-ASCII as is; an approximation of Werkzeug's `get_current_url` + `uri_to_iri`.
- Query strings are parsed by hand like `parse_qsl` (split on `&` only, `+` as space, bad `%` escapes kept); invalid UTF-8 becomes U+FFFD per run of bad bytes (Python's replacement is per byte).
- Cookie header parsed leniently by hand (Go's `r.Cookies()` drops values Werkzeug accepts). Set-Cookie strings are built by hand in Werkzeug's `dump_cookie` attribute order and quoting.
- Multipart parsing uses `mime/multipart` raw parts; a part is a file when its Content-Disposition has a `filename` parameter. Malformed multipart bodies end parsing silently.
- Statuses: `/status/N` with N outside 100..999 answers 400 "Invalid status code" (Go cannot send them; Werkzeug/gunicorn behaviour unknown). 1xx statuses are sent as a final response by hijacking the connection (net/http would treat them as interim), closing the connection after the head. `/drip?code=` outside 200..999 answers 500.
- Python exceptions that become a 500 (bad `int()`/`float()` arguments in /drip, /range, /bytes, /stream-bytes, `assert n > 0` in redirects, a Digest `qop` the server cannot compute) are mapped to Werkzeug's 500 page. Python's `int()`/`float()` are emulated with regexes (underscores, whitespace, inf/nan); integers beyond int64 saturate (except `seed`, which uses math/big).
- Negative sleeps (negative /drip duration or /range duration) are skipped; in Python they raise mid-stream.
- Basic auth: strict base64 and UTF-8 as Werkzeug 3.1 does; Digest params without a value are stored as "" (Python keeps None, which could crash later).
- `/base64`: non-alphabet characters are dropped, then strict padding is required; Python's non-strict decoder may accept a few more padding variants.
- `/redirect-to` Location: Werkzeug's `iri_to_uri` reduced to percent-encoding path/query/fragment outside the safe sets and non-ASCII bytes in scheme/netloc (no IDNA step: non-ASCII hosts are refused before). Python 3.12 `urlsplit`'s NFKC netloc check is not ported (such hosts are refused anyway, with a different reason text).
- Routing: Go's ServeMux unescapes `%2F` inside one segment (Werkzeug would not match). Path cleaning redirects (`//`) use Go's 301 instead of Werkzeug's 308. `/anything/` and `/status/N/` (empty rest) answer 404 as Werkzeug does.
- 405 `Allow` lists Go's allowed methods plus OPTIONS, sorted.
- Flask's `redirect()` HTML body is reproduced; its escaping of the URL uses httpbin's `escape_html` rather than `html.escape`.
- Static files are served with `http.ServeFileFS` (Range/conditional handling and Content-Type from Go, not Flask's `send_from_directory`).
- Digest nonce uses `remote_addr:unix time:10 random bytes`, like the Python, with Go's float formatting of the time.

## Round 1 (judge feedback: 431/505 matched, 18 fingerprints)

Start: Mon Dec 21 08:39:11 -05 2026. End: Mon Dec 21 08:46:30 -05 2026. One test-suite run (08:45:56): 122 run, 122 passed (8 local-only skipped).
Lines changed against the round-0 copy (`git diff --no-index --numstat`): Go +569 / -71 (new files gunicorn.go 111 and order.go 91; request.go +182/-46, handlers.go +132/-19, main.go +40/-2, response.go +6/-1, helpers.go +5/-1, auth.go +2/-2); gen/gen_spec.py +0/-1; spec.json (regenerated) +0/-1. Go now 4443 lines (`wc -l *.go`).

Causes, by fingerprint:
- `get|post|put|patch|delete|anything|body|$.url|value`: Werkzeug's `request.url` is `get_current_url()`, which percent-quotes the path and the raw query (non-ASCII as UTF-8 escapes) and then runs `uri_to_iri()`. That decodes every `%XX` that is valid UTF-8, except controls, space, `%`, DEL and, in the query, `& = + #` (in the path, `/ ? #`). Invalid bytes are re-quoted in upper case. The port had left the query raw. It now ports quote + `_unquote_partial` + uri_to_iri (host lower-cased, port normalised). So `caf%C3%A9` becomes `café`, `%3Cb%3E` becomes `<b>`, and `%2B`, `%26`, `%20`, `%2541` stay as they are.
- `status|header|proxy-authenticate|extra`: gunicorn's `Response.process_headers` drops hop-by-hop headers from the app (`util.hop_headers`: connection, keep-alive, proxy-authenticate, proxy-authorization, te, trailers, transfer-encoding, upgrade (kept only for websocket), server, date) and strips spaces/tabs from values. This is now done for every response, just before the headers are written.
- `stream|body|$|bytes` and `json-bytes`: `/stream` uses `json.dumps` without sorting, so `args` follow the query order and `headers` follow gunicorn's environ order, which is the order the client sent them (a repeated name stays at its first position). net/http keeps headers in a map, so the server now records what each connection reads (order.go: a listener wrapper) and recovers the header names from each request's own head. /stream writes ordered objects with Python's `", "`/`": "` separators.
- `user-agent|body|$.user-agent|value`: gunicorn decodes header bytes as latin-1 (`bytes_to_str`), and Werkzeug's EnvironHeaders returns those strings as they are. A UTF-8 User-Agent therefore echoes as mojibake (`cafÃ©`). Header values in echoes (headers dict, origin/X-Forwarded-For, Authorization for bearer/digest, If-Match/If-None-Match) are now decoded as latin-1. Header names with `_` are left out, as gunicorn's `header_map="drop"` does.
- `response-headers|header|x-unicode|value`: gunicorn writes header text encoded as latin-1, so `ñ` goes out as the single byte 0xF1 (the port sent UTF-8 C3 B1). Caller-chosen values are now latin-1 encoded. Ported at the same time from gunicorn and Werkzeug for /response-headers: a value with CR/LF gives a 500 (Werkzeug `_str_header_value`); an invalid name (TOKEN_RE) or value (HEADER_VALUE_RE) gives gunicorn's raw 400 page `Invalid HTTP header name: …` / `Invalid HTTP Header: …` (repr of repr, html.escape'd) with Connection: close; and if that message cannot be encoded as latin-1 (a character above U+00FF), the connection is closed with no response, as gunicorn's failing write_error does.
- `delay|status|200|got-400`, `delay|header|server-timing|missing`, `delay|body|$.args|missing-key`: `parse_seconds` returns `float(text)` for `inf`/`infinity` before its range check, so `/delay/inf` is accepted and capped at 10 s. The port refused it. `-inf` now gets "duration -infs shorter than 0s".
- `docs|body|$.info.termsOfService|extra-key`: my generator had added `termsOfService: "/tos"` (a guess at flasgger's default). The httpbin template replaces `info`, so it is not there. Removed, and spec.json regenerated.
- `docs|header|cache-control|content-disposition|etag|missing`: flasgger static files go through Flask's `send_from_directory` → Werkzeug `send_file`. That sends `Content-Disposition: inline; filename=…`, `Cache-Control: no-cache` (SEND_FILE_MAX_AGE_DEFAULT is None) and `ETag: "{st_mtime}-{size}-{adler32(path)}"`, with Last-Modified and conditional/range handling. It is now ported with `http.ServeContent` underneath. Content-Type follows Python's `mimetypes` plus Werkzeug's text charset (e.g. `text/javascript; charset=utf-8`, `image/x-icon`). The ETag uses the absolute path of the file under ../httpbin-py/httpbin. It only matches the Python value if both servers see the same path string.

Still not ported (seen while reading gunicorn, and not reported by the judge): gunicorn's `secure_scheme_headers` for trusted peers (127.0.0.1 by default), which set `wsgi.url_scheme` from X-Forwarded-Proto/-Protocol/-Ssl and refuse conflicting ones; its 400 for repeated singleton request headers; its own `Server: gunicorn` header; and IDNA decoding of the host in `uri_to_iri`. A non-ASCII base64 Basic credential is treated as absent, where Python would raise (500).

## Round 2 (judge feedback: 504/505 matched, 1 fingerprint)

Start: Mon Dec 21 08:47:40 -05 2026. End: Mon Dec 21 08:48:07 -05 2026. One test-suite run (08:47:51): 122 run, 122 passed (8 local-only skipped).
Lines changed against the round-1 copy: Go +0/-0; gen/gen_spec.py +2/-1; spec.json (regenerated) +0/-14.

- `docs|body|$.paths./redirect-to.patch.parameters|extra-key`: flasgger's `get_apispecs` (base.py) takes a verb-specific `parameters` list from a docstring only when the verb is in `http_methods = ['get', 'post', 'put', 'delete']`. My generator used every HTTP method, so it also copied the `patch:` section's parameters for /redirect-to. It now uses flasgger's four verbs. The only operation that changed is /redirect-to's `patch`, which no longer has parameters. `delete` and `trace` had none before either, since that docstring has no sections for them.

## Round 3 (performance)

Start: Mon Dec 21 11:07:53 -05 2026. End: Mon Dec 21 11:08:36 -05 2026. One test-suite run (11:08:20): 122 run, 122 passed (8 local-only skipped). No benchmarks run.
Lines changed against the round-2 copy: handlers.go +26/-3 (no other file).

- /gzip, /deflate and /brotli built a new compressor (`gzip.NewWriterLevel(…, 4)`, `zlib.NewWriter`, `brotli.NewWriterLevel(…, BestCompression)`) on every request. Each one allocates large internal tables. They now come from one `sync.Pool` per kind, are `Reset` onto the request's output buffer, and go back to the pool after `Close` (reset to nil first, so a pooled writer keeps no reference to a response). `Reset` restores the state the constructor gives, at the same level, so the output bytes are unchanged. I checked this once with a throwaway Go test (deleted afterwards): pooled and freshly built writers gave identical bytes for 200 different inputs, for all three encodings.
- /zstd was already using one shared `zstd.Encoder` (`EncodeAll` is safe for concurrent use), so it is unchanged.
- No GOGC/GOMEMLIMIT/SetGCPercent and no build-flag changes.
