# Rattle against Rust, Go and Python

> **Disclosure.** [Rattle](https://github.com/anthropics/rattle) is made by Anthropic, and so is Claude, the AI agent
> that wrote the ports. The experiment, the judge and the numbers are ours, made for a video of the Engineer.exe
> channel. It is one service on one machine: it is not a general benchmark of the languages.

Anthropic released Rattle, a research language close to Rust, on December 17, 2026. We had an agent port a real Python
service, [httpbin](https://github.com/postmanlabs/httpbin) (Flask, 58 routes, ~3,500 lines), to it, and compared it
with the original and with ports to Rust (axum) and Go (net/http).

## What we found

- **Compiling is where Rattle wins.** The same source takes 0.07 s in development mode, against 1.47 s with rustc
  (0.88 s without debug info and incremental compilation).
- **At run time it ties with Rust.** Rattle's port serves 63 % more requests per second than the axum port, but the
  *same source* compiled with rustc gets most of that, and with the mimalloc allocator it gets all of it. The gain
  is in the code and the allocator, not in the language.
- **Rattle can refuse a wrong program.** Given a contract, it doesn't compile `i += 2` in a linear search. rustc and
  Go accept the same mistake without a warning, because nothing tells them what the function should do.
- **The measured service has no proofs.** It is built with `--unproved`, a mode in which Rattle guarantees nothing,
  not even memory safety. Anthropic says the project is a research prototype and not for production.

## Results (`assets/data/ec2/r2/`)

AWS EC2 m7i.4xlarge (Intel Xeon Platinum 8488C): 8 vCPUs for the server and 8 others for the load generator (oha
1.17.0). rustc 1.100.1, Go 1.27.5, Python 3.12.7, gunicorn 26.2.0. Medians of 5 rounds of 15 s with 32 connections;
the order of the variants rotates every round.

| Variant | GET /get, req/s | POST /post | /headers | /gzip | /bytes/4096 | Idle memory (PSS) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Python, 1 worker (the original's Dockerfile) | 3,333 | 3,048 | 3,427 | 2,660 | 752 | 53 MB |
| Python, 8 workers | 16,222 | 14,759 | 16,616 | 12,993 | 2,739 | 230 MB |
| Go, net/http | 81,121 | 57,680 | 136,700 | 149,865 | 60,435 | 17 MB |
| Go, GOGC=400 | 200,915 | 149,418 | 239,573 | 177,098 | 70,374 | 31 MB |
| Rust, axum | 328,859 | 256,229 | 366,049 | 126,736 | 104,166 | 8 MB |
| Rust, axum + mimalloc | 343,035 | 275,582 | 369,503 | 184,503 | 103,830 | 11 MB |
| **Rattle** | 537,484 | 455,328 | 572,425 | 284,962 | 87,875 | 2.6 MB |
| Rattle's source, built with rustc | 493,337 | 396,830 | 527,852 | 257,089 | 89,593 | 2.8 MB |
| Rattle's source, rustc + mimalloc | 542,129 | 454,359 | 570,024 | 272,127 | 90,146 | 3.9 MB |

Rattle's port has a hand-written server with one thread per connection; with thousands of connections the result
could change. The rustc build of its source uses `-O3`, fat LTO and one codegen unit; the axum port uses thin LTO.

| Build | Development | Optimized |
| --- | ---: | ---: |
| Rattle | 0.069 s | 0.71 s |
| The same source with rustc | 1.47 s (0.88 s without debug info and incremental) | 2.03 s (10.2 s with fat LTO) |
| axum port, with its dependencies | 11.1 s | 32.1 s |
| Go port, with its dependencies | 5.4 s | |

After a one-line change: 3 to 17 ms in an open Rattle session (0.07 s without one) and 0.23 to 0.24 s with rustc's
incremental cache. Checking the two-function proof takes about 2 s after an edit; the first time took 194 s.

**Answers.** All ports pass httpbin's 122 HTTP tests and match the original on the judge's 505 requests after fixes
(Rattle: 504 on its first version). On 505 held-out requests: Rattle 505, Go 503, axum 500.

## The pieces

| Path | What it is |
| --- | --- |
| `bench/httpbin-rattle/` | The Rattle port, `build.sh` and the agent's `NOTES.md`. |
| `bench/httpbin-rattle-rustc/` | The same source with the few changes rustc needs. |
| `bench/httpbin-go/` | The Go port and its notes. |
| `bench/httpbin-rs-axum`, `bench/httpbin-py`, `bench/corpus*.jsonl` | Links to [`rust-rewrite`](../rust-rewrite/), where the axum port, the original and the judge's requests live. |
| `bench/briefs/rattle.md` | What the agent was asked to do (the address of the machine is removed). |
| `bench/judge/` | Reports of the judge's runs. |
| `proof/` | The two-function proof, its logs, and the same two bugs in Rust and Go (`same-bugs/`, checked on a Mac with rustc 1.90.0 and Go 1.27.5). |
| `tools/` | Judge, test runner, load, latency and build-time measurements. `results.py` writes the medians. |
| `assets/data/ec2/` | Every measurement. `r2/` is the session quoted above; the files next to it are the first session, kept for the record. |

The Rust and Go ports were written by Claude Opus 5.5 and the Rattle one by Claude Opus 5.6, a newer model, so the
time each took can't be compared.

## Run it

You need x86-64 Linux and a build of Rattle in `~/rattle` (its README explains how; it took us 2 h 40 min with 16
vCPUs), Rust, Go, [uv](https://docs.astral.sh/uv/) and [oha](https://github.com/hatoo/oha). Set up the original as in
[`rust-rewrite`](../rust-rewrite/#run-it), then:

```bash
cd rattle-benchmark
sh bench/httpbin-rattle/build.sh
(cd bench/httpbin-rattle-rustc && rustc --edition 2024 -C opt-level=3 -C codegen-units=1 -C lto=fat -o httpbin-rattle-rustc src/main.rs)
(cd bench/httpbin-go && go build -o httpbin-go .)
python3 tools/results.py        # medians from the published runs
```

`tools/remeasure.sh` is the exact script of the measured session.

## License

Our code is under the [MIT License](../LICENSE). httpbin and its ports keep httpbin's
[ISC License](../rust-rewrite/bench/httpbin-py/LICENSE). The proof example in `proof/proof-demo/` comes from the
documentation of Rattle, © Anthropic, [Apache License 2.0](https://github.com/anthropics/rattle/blob/main/LICENSE).
