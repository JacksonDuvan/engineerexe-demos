# Is it worth rewriting in Rust? A measured port of httpbin

> **Disclaimer.** Our own experiment, made for a video of the Engineer.exe channel. It is inspired by Anthropic's
> post [*Migrating our Messages API to Rust*](https://www.anthropic.com/research/migrating-api-to-rust), but nothing
> here is Anthropic code: the service, the judge, the ports and the numbers are ours.

We took a real Python service, [httpbin](https://github.com/postmanlabs/httpbin) (Flask, 58 routes, ~3,500 lines),
and had an AI coding agent port it to Rust **twice**:

| | Brief given to the agent | Result |
| --- | --- | --- |
| **Port A** (`bench/httpbin-rs`) | "Port exactly what Python does", with access to the running original. Hand-written HTTP/1.1 server on tokio that mimics gunicorn. | 38 min, 7,060 lines, 122/122 tests, judge 504/505 → 505/505 after a 4-line fix |
| **Port B** (`bench/httpbin-rs-axum`) | Idiomatic axum. Only the source and the test suite, no access to the running original. | 19 min, 3,745 lines, 122/122 tests, judge **482/505** → 505/505 after two rounds driven only by the judge's fingerprints |

Both ports passed every test on their first version. Only the judge saw that port B answered differently on 23
of 505 requests.

On the held-out corpus (505 requests nobody saw, all 46 families) port A matches 505/505. Port B matches 500/505:
its round-1 fix for `/status/100` (the original leaves the response hanging, so the client sees a closed
connection) was "close the connection on any status below 200". That matched the example, but on `/status/101`,
`102`, `103` and `199` the original does answer with the status line. It also answers 400 to `/status/-1`, where the
original writes `HTTP/1.1 -1 UNKNOWN`. We left port B as it is: none of the benchmarked routes is affected.

## The pieces

| Path | What it is |
| --- | --- |
| `bench/httpbin-py/` | httpbin 0.9.2, unchanged (ISC license, © Kenneth Reitz). The reference. |
| `bench/httpbin-rs/` | Port A. `src/` is the final version (regexes compiled once); `src-round1/` is the version before the performance round. `PORT_NOTES.md` is the agent's log. |
| `bench/httpbin-rs-axum/` | Port B, final version. `NOTES.md` lists the agent's guesses and each judge round. Its round-0 code (3,745 lines, 482/505) was not kept. |
| `tools/corpus.py` | Builds the judge's 505 requests (`bench/corpus.jsonl`, seed 7): every route, many parameter variants, methods, headers and bodies. |
| `tools/holdout.py` | Builds 505 *other* requests (`bench/corpus-holdout.jsonl`) covering all 46 families, with none in common with the main corpus: hand-written new variants for the families whose requests are fixed, then seeded random ones (seeds 2026-2027). No agent ever saw them. Earlier versions kept for the record, not used: `corpus-holdout-v1-overlapping.jsonl` (overlapped the main corpus) and `corpus-holdout-v2-21-families.jsonl` (covered only 21 families). |
| `tools/judge.py` | The differential judge ("shadow mode"): replays a corpus against the original and a candidate and groups every difference by fingerprint. |
| `tools/judge-at-port-v0.py` | The judge as it was before the first port was judged (17:30:10). The later changes only add `--corpus` and the hash fields; the comparison rules are the same. |
| `tools/run_tests.py` | Runs httpbin's own test suite over HTTP against any server. |
| `tools/bench.py` | The load benchmark (oha + psutil). |
| `tools/summary.py` | Medians from `assets/data/bench-3.json` → `assets/data/results.json`. |
| `assets/data/` | Every run: `judge-runs.jsonl`, `test-runs.jsonl`, `migration-log.jsonl` (timestamps of each agent round), `bench*.json`, `results.json`. |
| `bench/judge/` | Full report of every judge run (fingerprints and example requests). |
| `bench/profile-port-a-get.txt` | macOS `sample` of port A under load on `/get`: most CPU went to compiling regexes. |

### What the judge counts as "the same"

Fixed before the port started (calibration original-vs-original: 505/505, zero false differences):

- status code: exact;
- headers: case-insensitive names, exact values, order ignored. `Date`, `Server`, `Connection`, `Keep-Alive`,
  `Transfer-Encoding` and `Content-Length` are skipped (body length is compared instead);
- body: exact bytes after undoing `Content-Encoding`;
- values random by design (`/uuid`, the `/cache` ETag, HTTP dates, digest nonce/opaque, unseeded `/bytes`) are
  checked by format; `Allow` is compared as a set (Werkzeug builds it from a set).

## Run it

macOS or Linux, Python 3.12, Rust 1.90, [uv](https://docs.astral.sh/uv/) and [oha](https://github.com/hatoo/oha).

```bash
cd rust-rewrite

# 1. The original (port 18081 for the judge)
cd bench/httpbin-py
uv venv --python 3.12 .venv
uv pip install --python .venv/bin/python -e . gunicorn gevent brotli backports.zstd
.venv/bin/gunicorn -b 127.0.0.1:18081 --no-control-socket httpbin:app -k gevent &
cd ../..

# 2. The ports (they read BIND)
cargo build --release --manifest-path bench/httpbin-rs/Cargo.toml
cargo build --release --manifest-path bench/httpbin-rs-axum/Cargo.toml
BIND=127.0.0.1:18082 bench/httpbin-rs/target/release/httpbin-rs &
(cd bench/httpbin-rs-axum && BIND=127.0.0.1:18083 target/release/httpbin-rs-axum &)

# 3. Tests and judge (the judge imports brotli and backports.zstd: run it with the venv's Python)
P=bench/httpbin-py/.venv/bin/python
$P tools/run_tests.py --target http://127.0.0.1:18083 --label mine --no-log
$P tools/judge.py --a http://127.0.0.1:18081 --b http://127.0.0.1:18083 --label mine --no-log
$P tools/judge.py --a http://127.0.0.1:18081 --b http://127.0.0.1:18083 --label mine-holdout \
    --corpus bench/corpus-holdout.jsonl --no-log

# 4. Load benchmark (about 70 minutes for 5 rounds; stop the servers above first, it starts its own)
uv run --with psutil python3 tools/bench.py --rounds 5 --duration 15 --rate 400 --out assets/data/mine.json
```

`bench.py` expects port A's round-1 build in `bench/httpbin-rs/target/` (build it from `src-round1/`) and the
final one in `target-perf/` (`cargo build --release --target-dir target-perf`); see `PORT_NOTES.md`.

## Results (`assets/data/bench-3.json`)

Apple M1 Pro (8 cores, 16 GB), macOS 26.6.1, rustc 1.90.0, Python 3.12.7, gunicorn 26.2.0, oha 1.17.0.
Five rounds, the order of the variants rotated every round; medians. CPU per request is measured at the same open
load of 400 requests per second for every variant, over the whole process tree. Idle memory is the
physical footprint (what Activity Monitor shows) summed over the process tree; `bench-3.json` also has the RSS.
Each measurement waited up to 120 s for the 1-minute load average to drop below 2.5 (start loads 1.32-4.95).

`GET /get`:

| Variant | CPU ms / request | vs original | Max req/s (c=32) | Idle memory |
| --- | ---: | ---: | ---: | ---: |
| Python, gunicorn + gevent, 1 worker (Dockerfile) | 1.438 | | 2,627 | 54 MB |
| Python, 8 workers | 1.725 | +20 % | 7,225 | 286 MB |
| Port A, round 1 | 0.618 | −57 % | 40,074 | 5.4 MB |
| Port A, regexes compiled once | 0.224 | −84 % | 92,379 | 4.7 MB |
| Port B (axum) | 0.185 | −87 % | 114,837 | 4.5 MB |

Across the five workloads (`/get`, `POST /post`, `/headers`, `/gzip`, `/bytes/4096`) the ports use 56 % to 88 %
less CPU per request than the original. Port A wins on `/gzip`, probably in part because it links the system zlib (port B uses miniz_oxide; not
measured separately).

**Read this before quoting the numbers:** httpbin does almost no work of its own; most of its cost is the server
and the framework, which is exactly what a Rust rewrite replaces. A service that waits on a database or already
runs native code will most likely gain much less. The two ports also use different build profiles (port B has thin
LTO); the A vs A-cached comparison uses the same profile and changes only how regexes are compiled.

## License

Our code (`tools/`, the judge, the benchmark) is under the [MIT License](../LICENSE). httpbin and both ports, which
are derived from it, keep httpbin's [ISC License](bench/httpbin-py/LICENSE).
