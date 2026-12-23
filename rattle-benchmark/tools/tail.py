"""Tail-latency test: does Go's garbage collector show up in the slowest requests?

Discord moved Read States from Go to Rust because of latency spikes from Go's GC.
This runs each compiled port under the same sustained open-loop load on a route
that allocates a lot per request (POST /post with a ~64 KB JSON body: httpbin
parses it and echoes it back), and records the latency percentiles, the slowest
request and memory. For Go it also captures GODEBUG=gctrace=1 to count GC cycles
and their stop-the-world pause times during the run.

Usage:
  uv run --with psutil python3 tools/tail.py --rounds 3 --duration 60 --rate 3000
Writes assets/data/tail.json (every run kept).
"""

import argparse
import datetime
import json
import os
import re
import signal
import subprocess
import tempfile
import time
from pathlib import Path

import psutil

from bench import LOAD_CPUS, SERVER_CPUS, pinned

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "data" / "tail.json"
PORT = 18110
BINS = {
    "rust-cached": (ROOT / "bench/httpbin-rs/target-perf/release/httpbin-rs", None),
    "rust-axum": (ROOT / "bench/httpbin-rs-axum/target/release/httpbin-rs-axum", ROOT / "bench/httpbin-rs-axum"),
    "rust-axum-mi": (ROOT / "bench/httpbin-rs-axum/target/release/httpbin-rs-axum", ROOT / "bench/httpbin-rs-axum"),
    "go-v2": (ROOT / "bench/httpbin-go-v2.bin", ROOT / "bench/httpbin-go"),
    "go": (ROOT / "bench/httpbin-go/httpbin-go", ROOT / "bench/httpbin-go"),
    "go-gogc": (ROOT / "bench/httpbin-go/httpbin-go", ROOT / "bench/httpbin-go"),
    "rattle": (ROOT / "bench/httpbin-rattle/httpbin-rattle", ROOT / "bench/httpbin-rattle"),
    "rattle-src-rustc": (ROOT / "bench/httpbin-rattle-rustc/httpbin-rattle-rustc", ROOT / "bench/httpbin-rattle-rustc"),
    "rattle-src-rustc-mi": (ROOT / "bench/httpbin-rattle-rustc/httpbin-rattle-rustc", ROOT / "bench/httpbin-rattle-rustc"),
}
MIMALLOC = {"LD_PRELOAD": "/usr/lib/x86_64-linux-gnu/libmimalloc.so.3"}
VARIANT_ENV = {"go-gogc": {"GOGC": "400"}, "rust-axum-mi": MIMALLOC, "rattle-src-rustc-mi": MIMALLOC}
GCTRACE_RE = re.compile(r"gc (\d+) @[\d.]+s \d+%: ([\d.]+)\+([\d.]+)\+([\d.]+) ms clock")


def body(size_kb=64):
    # deterministic payload: a list of small records, like a typical JSON API body
    items = []
    i = 0
    while len(json.dumps(items)) < size_kb * 1024:
        items.append({"id": i, "name": f"item-{i}", "tags": ["a", "b", "c"], "price": i * 1.5, "ok": i % 2 == 0})
        i += 1
    return json.dumps({"items": items})


def oha(path_body, duration, rate):
    cmd = ["oha", "--no-tui", "--output-format", "json", "-z", f"{duration}s", "-m", "POST",
           "-H", "Host: httpbin.test", "-T", "application/json", "-D", path_body,
           "-q", str(rate), "-c", "64", f"http://127.0.0.1:{PORT}/post"]
    r = json.loads(subprocess.run(pinned(LOAD_CPUS, cmd), capture_output=True, text=True).stdout)
    s, pct = r["summary"], r.get("latencyPercentiles", {})
    codes = r.get("statusCodeDistribution", {})
    ms = lambda k: round(pct.get(k, 0) * 1000, 3)
    return {"requests": sum(int(v) for v in codes.values()), "status_codes": codes,
            "rps": round(s["requestsPerSec"], 1), "p50_ms": ms("p50"), "p90_ms": ms("p90"),
            "p99_ms": ms("p99"), "p999_ms": ms("p99.9"), "p9999_ms": ms("p99.99"),
            "max_ms": round(s.get("slowest", 0) * 1000, 3), "errors": r.get("errorDistribution", {})}


def run(variant, path_body, duration, rate):
    binary, cwd = BINS[variant]
    env = dict(os.environ, BIND=f"127.0.0.1:{PORT}", **VARIANT_ENV.get(variant, {}))
    trace = None
    if variant.startswith("go"):
        env["GODEBUG"] = "gctrace=1"
        trace = tempfile.NamedTemporaryFile("w+", suffix=".gctrace", delete=False)
    p = subprocess.Popen(pinned(SERVER_CPUS, [str(binary)]), cwd=cwd, env=env, stdout=subprocess.DEVNULL,
                         stderr=trace or subprocess.DEVNULL, start_new_session=True)
    proc = psutil.Process(p.pid)
    try:
        for _ in range(100):
            if subprocess.run(["curl", "-sf", "-o", "/dev/null", f"http://127.0.0.1:{PORT}/get"]).returncode == 0:
                break
            time.sleep(0.1)
        oha(path_body, 3, rate // 2)  # warm-up
        mark = trace.tell() if trace else 0
        if trace:
            trace.flush()
            mark = os.path.getsize(trace.name)
        c0 = sum(proc.cpu_times()[:2])
        res = oha(path_body, duration, rate)
        res["cpu_s_per_1k"] = round((sum(proc.cpu_times()[:2]) - c0) / max(res["requests"], 1) * 1000, 4)
        res["rss_mb_after"] = round(proc.memory_info().rss / 2**20, 2)
        if trace:
            trace.flush()
            with open(trace.name) as f:
                f.seek(mark)
                cycles = [m for m in GCTRACE_RE.finditer(f.read())]
            stw = [float(m.group(2)) + float(m.group(4)) for m in cycles]  # sweep term + mark term (stop-the-world)
            res["gc"] = {"cycles": len(cycles), "stw_ms_total": round(sum(stw), 3),
                         "stw_ms_max": round(max(stw), 3) if stw else 0,
                         "concurrent_mark_ms_total": round(sum(float(m.group(3)) for m in cycles), 3)}
        res["variant"] = variant
        return res
    finally:
        os.killpg(p.pid, signal.SIGTERM)
        p.wait(timeout=10)
        if trace:
            trace.close()
            os.unlink(trace.name)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--duration", type=int, default=60)
    ap.add_argument("--rate", type=int, default=3000)
    ap.add_argument("--size-kb", type=int, default=64)
    ap.add_argument("--variants", nargs="*", default=list(BINS))
    ap.add_argument("--out", default=str(OUT))
    args = ap.parse_args()
    payload = ROOT / "bench" / f"tail-body-{args.size_kb}k.json"
    payload.write_text(body(args.size_kb))
    meta = {"date": datetime.datetime.now().isoformat(timespec="seconds"),
            "go": subprocess.run(["go", "version"], capture_output=True, text=True).stdout.strip(),
            "workload": f"POST /post, {payload.stat().st_size} byte JSON body, open loop {args.rate} rps, c=64",
            "load_before": [round(x, 2) for x in os.getloadavg()],
            "duration_s": args.duration, "rounds": args.rounds, "order": "rotated every round",
            "server_cpus": SERVER_CPUS, "load_cpus": LOAD_CPUS,
            "go_gc": "defaults (GOGC=100); gctrace stop-the-world = sweep termination + mark termination"}
    runs = []
    for r in range(args.rounds):
        order = args.variants[r % len(args.variants):] + args.variants[:r % len(args.variants)]
        for v in order:
            t0 = time.time()
            while os.getloadavg()[0] > 2.5 and time.time() - t0 < 600:
                time.sleep(5)
            load = round(os.getloadavg()[0], 2)
            res = run(v, str(payload), args.duration, args.rate)
            res["round"] = r
            res["load_at_start"] = load
            runs.append(res)
            print(json.dumps({k: res.get(k) for k in ("variant", "rps", "p50_ms", "p99_ms", "p999_ms", "max_ms", "gc")}), flush=True)
    Path(args.out).write_text(json.dumps({"meta": meta, "runs": runs}, indent=2))


if __name__ == "__main__":
    main()
