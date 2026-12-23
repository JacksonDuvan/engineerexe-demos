# httpbin in Rattle

A port of httpbin 0.9.2 (`../httpbin-py`) written from its Python source and tests. The original server
was not run, and no other port was looked at.

- Start: Tue Dec 22 20:15:35 UTC 2026
- End: Tue Dec 22 20:47:16 UTC 2026
- Build: `sh build.sh` (`rattle build --unproved -O3`; the exact command is in the file). `DEV=1` leaves
  out `-O3`.
- Run: `BIND=127.0.0.1:18085 ./httpbin-rattle`. Templates, pictures and static files are read from
  `../httpbin-py/httpbin`, or from the folder in `HTTPBIN_FOLDER`.

## Size (`wc -l`)

| What | Lines |
|---|---|
| Rattle, written for this port (34 files in `src/`) | 7331 |
| Generated: `src/spec.json` | 3332 |
| Copied: `src/oauth2-redirect.html`, from flasgger's templates | 67 |
| Helper: `spec.py`, which generates `spec.json` | 75 |

No code was adapted from Rattle's repository. The tables in `src/hash.rt` (45 or so lines of MD5, SHA-256
and SHA-512 constants) were computed with a script from their definitions. There is no FFI to C libraries.

## What is ported

All 58 routes of `core.py`, plus those that its libraries add: `/` (Swagger UI), `/spec.json`,
`/oauth2-redirect.html`, `/apidocs/index.html`, `/flasgger_static/...` and `/static/...`. Also written here:
an HTTP/1.0 and 1.1 server (one thread per connection, keep-alive, chunked in both directions), JSON,
multipart and URL-encoded forms, cookies, basic and digest authentication, MD5/SHA-256/SHA-512, Python's
Mersenne Twister (so `seed=` gives the same bytes), base64, a small template engine, and encoders for gzip,
Deflate, Brotli and Zstandard.

Limits, error pages and the order of headers follow the source of gunicorn, Werkzeug and Flask in the
original's virtual environment.

- `spec.json` is generated from the docstrings in `core.py` by `spec.py`, which parses the source and
  doesn't run it. The program embeds it, parses it at start and serializes it for each request (flasgger
  also keeps the document and serializes it each time).
- Templates are parsed at start and rendered for each request, as Jinja does. Pictures and static files
  are read from disk for each request.

## Guesses and simplifications

Everything here comes from reading code, so any of it may differ from the running original.

- The body of a request is read whole before the view runs. The original reads it when the view asks, so
  it can answer (with a 405, say) before a slow body has come.
- The compressed bytes differ from those of zlib, Google's Brotli and libzstd; they decode to the same
  text. Brotli's static dictionary and context modelling aren't used, and Zstandard's literals are only
  Huffman-coded if they are ASCII (JSON here always is), so some output is larger.
- Domain names outside ASCII in a `Location` are lowercased and put in Punycode, without the rest of
  Nameprep. A host in Punycode isn't turned back into Unicode in `url`. `urlsplit`'s check for characters that
  normalize to `/`, `?` or `#` in a host is missing.
- Numbers in paths and arguments are ASCII digits only. Python also takes other scripts' digits.
- gunicorn lets a local proxy send the headers `SCRIPT_NAME` and `PATH_INFO`. Here they are dropped like
  others with an underscore. HTTP/2 isn't supported.
- After a malformed chunked body the connection closes. gunicorn may go on reading.
- A form part without a name gets the key `null`. In the original, `null` next to other keys would
  probably fail when they are sorted (500).
- An `application/x-url-encoded` form with invalid UTF-8 keeps those bytes percent-encoded; Python would
  put U+FFFD.
- JSON nested deeper than 960 levels is a 500. Python's own limit depends on its stack depth.
- Negative or NaN pauses don't wait, as I believe gevent's `sleep` does with negative ones.
- `/response-headers` stops after 100 rounds if the length in its body never settles. The original would
  loop forever.
- For static files, `If-None-Match`, `If-Match`, `If-Range`, `If-Modified-Since` and single ranges are
  handled, with dates in the usual HTTP format only. The ETag has the path of the file in it, so its value
  depends on where the files are. MIME types are only known for the extensions that are there.
- `Allow` lists the methods in the order of the routes; in Python the order is that of a set.
- `DEBUG` and `BUGSNAG_API_KEY` are ignored. `HTTPBIN_TRACKING` and `ALLOWED_REDIRECT_DOMAINS` work, but the
  first wasn't tested.
- There is no access log.

## The language: problems and workarounds

No compiler bug was hit. What had to be worked around:

- A panic ends the whole process, since there is no unwinding. Flask's "any exception is a 500" can't be
  copied with `catch_unwind`, so every failure is an explicit `Result`.
- There is no `include_bytes!`. The pictures are read at run time, which the original does too.
- The standard library has no HTTP, JSON, hashing, compression, base64, regular expressions or dates, so
  roughly 4300 of the lines are things that Python imports.
- `JoinHandle::join` gives a `Result` with an `Infallible` error, which can't be printed. This only came up
  in a first experiment.

I used the Rust dialect (`#![dialect(Rust)]`), which checks bounds and overflow at run time. The build is
`--unproved`: no proof is checked, and none was written.

## Runs of the test suite

`run_tests.py --target http://127.0.0.1:18085` (122 tests over HTTP, 8 skipped as local-only).

| Time (UTC) | Build | Passed |
|---|---|---|
| 20:41:00 | without O3 | 119/122 |
| about 20:41:10 | the same, run through `unittest` to read the failures | 119/122 |
| 20:42:06 | without O3 | 122/122 |
| 20:47:07 | final, O3 | 122/122 |

The three failures had one cause: a mistake of mine in the router, which took `/cookies/set` for
`/cookies/set/<name>/<value>`.

## Other checks

With scripts of my own (not kept here), against Python's standard library and Werkzeug's functions, not
against the original server:

- Compressors: 112 inputs of up to 2 MB, decoded with zlib, brotli and zstd. All were right.
- About 4500 requests with random JSON, queries, URLs, multipart bodies, cookies, seeds and redirects. The
  first round found that DEL has to be escaped in JSON, and the second one a mistake with an odd multipart
  body. After those fixes there were no differences.
- About 35000 random and damaged requests: the process stayed up.
- 100 clients at once with 40 requests each, and 500 idle connections: no errors.

## Fix round 1 (20:48:47 to 20:49:53 UTC, Dec 22)

A comparison with the original found `Accept-Ranges` missing on a static file (1 of 505 requests).

Cause: I had written the conditional and range handling of static files from what I remembered of an older
Werkzeug, not from the version installed here, which sends `Accept-Ranges: bytes` on every GET and HEAD of a
static file. Checked against that source, the same function had other differences, now fixed too:

- `If-Match` decides over `If-None-Match` and `If-Modified-Since`; `If-Match: *` never matches (412).
- `If-Range` with a date doesn't rule out the other conditions, and an empty one is ignored.
- Malformed entity tags are skipped as Werkzeug does.
- A range of an empty file is ignored instead of refused.
- In a 416, `Content-Range` comes before `Content-Length`.

Only `src/pages.rt` changed: 86 lines added and 27 removed. Test suite at 20:49:38 with the final O3 build:
122/122. The new conditions were also tried with curl, except the empty file, `If-Range` with a date or
empty, and malformed tags.
