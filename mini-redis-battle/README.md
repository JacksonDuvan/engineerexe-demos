# The same mini Redis in Blood, Rattle and Rust

> **Disclosure.** [Rattle](https://github.com/anthropics/rattle) is made by Anthropic, and so is Claude, the AI agent
> that wrote the three programs. That is why the judge is Redis itself. The experiment and the numbers are ours, made
> for a video of the Engineer.exe channel.

Three small in-memory databases with 19 Redis commands, one thread and an append-only file, written from the same
instructions ([`SPEC.md`](SPEC.md)). **This compares three complete programs with the same design, not the languages
alone:** part of the difference may come from how each one was written. It is test code: don't use it in production.

## Results

AWS EC2 m7i.4xlarge, Ubuntu 26.04, December 30, 2026. Blood v0.0.28, Rattle commit 3237c149 (`--unproved -O3`),
Rust 1.100.1, Redis 8.0.5. One core per server, 48 connections; medians. Every round is in [`data/`](data/).

| | Rattle | Blood | Rust | Redis |
| --- | ---: | ---: | ---: | ---: |
| Hidden tests against Redis | 500/500 | 500/500 | 500/500 | |
| Clean optimized build | 0.27 s | 1.24 s | 1.14 s | |
| One-line change, development build | 0.03 s | 0.37 s | 0.13 s | |
| SET per second, one at a time | 201,000 | 199,000 | 198,000 | 164,000 |
| SET per second, 16 at once | 1,560,000 | 1,320,000 | 1,290,000 | 795,000 |
| SET per second, one at a time, file on (`everysec`) | 197,000 | 195,000 | 189,000 | 157,000 |

- With the mimalloc allocator (`rust-mimalloc`), Rust recovers about half of Rattle's lead in SET and GET.
- Rattle's speed is without its proofs, a mode in which it guarantees nothing.
- `blood-v0` is what the agent wrote; `blood-v1` fixes a silent copy of the whole list. The speeds are from `blood-v1`.
- Redis does far more than these three programs.

## Folders

| Folder | What it is |
| --- | --- |
| `blood-v0`, `blood-v1`, `rattle-v0`, `rust-v0`, `rust-mimalloc` | The servers. Each `NOTES.md` is the agent's own log |
| `rattle-proofs` | The pieces checked with Rattle's proofs, right and wrong |
| `tools` | The judge and the measurement scripts |
| `data` | Raw measurements |

## Run it

Linux x86-64 with Python 3, `redis-server` and `redis-benchmark`. For Rattle, build its compiler first and set `RATTLE`
to its folder.

```bash
rust-v0/build.sh                                             # or blood-v1/build.sh, rattle-v0/build.sh
python3 tools/judge.py rust-v0/mini-redis --label rust       # 500 cases side by side with Redis, plus persistence
python3 tools/bench.py --out speed.jsonl --server rust=$PWD/rust-v0/mini-redis
```

`run_speed.sh`, `builds.py`, `blood_variants.sh` and `proofs.sh` are the scripts as they ran on our machine: they
expect its folders, so adjust the paths.
