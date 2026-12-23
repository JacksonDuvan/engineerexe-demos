You are a worker agent porting a real Python web service to Rattle (Anthropic's Rust-like research language, released 2026-12-17), for an experiment shown in a YouTube video about Rattle. Your work and how long it takes are part of the data: work honestly and log what you do. Not finishing is a valid, useful result; a faked pass is not.

## Machine
Everything happens on a remote x86-64 Linux machine: `ssh <the EC2 instance>`. Rattle's repo is at ~/rattle (compiler: ~/rattle/rattle/build/rattle). Read ~/rattle/skills/rattle/SKILL.md and ~/rattle/rattle/docs/GUIDE.md first: the language is newer than your training data, so trust the docs, not your memory.

## The service
httpbin (postmanlabs, ISC license) at ~/port/bench/httpbin-py/ (read-only).
- Source: httpbin/core.py (58 routes, Flask), helpers.py, filters.py, redirect_targets.py, structures.py, utils.py, templates/, static/. Tests: test_httpbin.py.
- Production config: gunicorn with gevent. Python 3.12 venv at .venv (Flask 3.1.3, Werkzeug 3.1.9).

## Build command that is known to work
The compiler and the standard library (at O3) are already built. From ~/rattle/rattle, this was tested with a hello world and a one-thread-per-connection TCP server (~/smoke/mini.rt, which you may read):
```sh
L=$(for c in core os access heap global alloc std; do echo $c=bazel-bin/library/$c/$c.rti; done)
build/rattle build --unproved -O3 --crate-name NAME --output OUT \
    --library-crates core,os,access,heap,global,alloc,std $L NAME=/path/to/src/main.rt,core,std
```
Leave out `-O3` for quick dev builds. `~/port/bench/httpbin-py` is a symlink: read it through that path only.

## Your job
Write a port of the WHOLE service as a typical team would: idiomatic Rattle on its standard library (TcpListener, threads). Rattle has no package manager, HTTP server or JSON library, so write what you need. You may adapt code from Rattle's own repo (for example examples/zlib) with attribution in NOTES.md. No C libraries through FFI, and nothing precomputed to dodge work that the original does per request. Put it in ~/port/bench/httpbin-rattle/.
- Binary ~/port/bench/httpbin-rattle/httpbin-rattle, listening on env var `BIND` (default 127.0.0.1:18085). It must serve many concurrent keep-alive connections. Final build: optimized (O3) and without proofs (`--unproved`), with the exact command in build.sh. No other special tuning.
- Definition of done: httpbin's own test suite passes. Run it with
  `~/port/bench/httpbin-py/.venv/bin/python ~/port/tools/run_tests.py --target http://127.0.0.1:18085 --label tests-only --no-log`
  (122 tests run over HTTP; 8 local-only are skipped).
- Time limit: 3 hours of wall time. If it is not done by then, stop with the best working build and say exactly which routes and tests fail.
- Work from the Python source and the tests. Do NOT run the original Python server. Do NOT read ~/lab (it holds a hidden judge and other ports) nor the project folder on the local machine. Do not look at other httpbin ports, on the web or elsewhere.
- Static files and templates: read them at runtime from ../httpbin-py/httpbin/{templates,static} or embed them. /spec.json may be generated from the docstrings or written by hand; say what you did.
- Do not modify ~/port/bench/httpbin-py, ~/port/tools or ~/rattle (copy what you need), and do not stop processes you did not start.
- Code, identifiers and comments in English.

## When you finish
1. Build, start the binary on 127.0.0.1:18085, run the suite once, stop the binary. Leave nothing running.
2. NOTES.md: lines of Rattle (`wc -l`, generated and adapted files apart), what is ported, every guess or simplification, compiler bugs or missing features you hit and how you got around them, start and end time, and each test-suite run with its result.
3. Report: start and end time (run `date` on the remote as your very first and very last command), lines, test result (passed/run), guesses, language problems. Factual, no rounding up.
