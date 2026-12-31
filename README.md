# Engineer.exe demos

Small, measured, deterministic demos that go with the videos of the Engineer.exe channel
([@engineerexe](https://www.youtube.com/@engineerexe)). Each folder is self-contained: read the code, run the tests,
run the benchmarks and compare the numbers with your own machine.

| Folder | What it shows |
| --- | --- |
| [`open-world-city/`](open-world-city/) | How an open-world city can afford crowds, traffic and streaming in one frame: neighbour search with a uniform grid, time slicing, A* on a coarse road graph, and a single-thread frame budget. |
| [`rust-rewrite/`](rust-rewrite/) | Is it worth rewriting in Rust? httpbin ported twice by an AI agent, a differential judge ("shadow mode") against the original, and a CPU, latency and memory benchmark of all versions. |
| [`roman-pipeline/`](roman-pipeline/) | A real raw image from NASA's Roman Space Telescope calibrated on a Mac with the official pipeline (romancal): time per step, why 14 reads, and a pixel-by-pixel comparison with the official image. |
| [`rattle-benchmark/`](rattle-benchmark/) | Rattle, Anthropic's new language, against Rust, Go and Python: httpbin ported by an AI agent, checked by the same judge, with build times, load, latency and memory, the same source compiled with rustc, and a proof that rejects a bug. |
| [`mini-redis-battle/`](mini-redis-battle/) | The same mini Redis in Blood, Rattle and Rust, judged against the real Redis: 500 hidden tests, build times, speed with and without the append-only file, and the catch each one hides. |

Licensed under the [MIT License](LICENSE), except code derived from third-party projects, which keeps its own license (see each folder).
