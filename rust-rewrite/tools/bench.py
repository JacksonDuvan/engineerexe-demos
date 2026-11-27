"""Measures the three httpbin versions under the same load.

Variants:
  py-original  the Dockerfile's production config: gunicorn, gevent worker, 1 worker
  py-tuned     same Python code, server tuned: gunicorn, gevent, one worker per core
  rust         port A: the agent ported Python, Werkzeug and gunicorn byte for byte, with a
               hand-written HTTP/1.1 server on tokio (release build)
  rust-cached  port A after one performance round: regexes compiled once instead of per request
  rust-axum    port B: an idiomatic axum rewrite guided by the source and the tests (release)

For each run: start the server, warm it up, then for each workload
  1) closed loop: oha with fixed concurrency for a fixed time -> max throughput
  2) open loop: oha at a fixed request rate every variant can sustain -> latency
     p50/p99 at equal load, and CPU seconds per 1000 requests (CPU time of the
     whole server process tree, measured with psutil, divided by requests)
Memory: sum of RSS (counts shared fork pages more than once) and of physical footprint (`footprint`, what Activity
Monitor shows) of the server's process tree, idle after warm-up and the peak
under load. Runs are interleaved (round-robin over variants) and repeated.

Usage:
  uv run --with psutil python3 tools/bench.py --rounds 5 --duration 15 --rate 400 --out assets/data/bench-3.json
  uv run --with psutil python3 tools/bench.py --dry   (short smoke run)
Writes assets/data/bench.json (every run kept) and bench/bench-log.txt.
"""

import argparse
import datetime
import json
import os
import platform
import re
import signal
import subprocess
import time
from pathlib import Path

import psutil

ROOT = Path(__file__).resolve().parent.parent
PY = ROOT / "bench" / "httpbin-py"
RS = ROOT / "bench" / "httpbin-rs" / "target" / "release" / "httpbin-rs"
RS_PERF = ROOT / "bench" / "httpbin-rs" / "target-perf" / "release" / "httpbin-rs"
RS_AXUM = ROOT / "bench" / "httpbin-rs-axum" / "target" / "release" / "httpbin-rs-axum"
OUT = ROOT / "assets" / "data" / "bench.json"
LOG = ROOT / "bench" / "bench-log.txt"
PORT = 18100
CORES = os.cpu_count()

VARIANTS = {
    "py-original": [str(PY / ".venv/bin/gunicorn"), "-b", f"127.0.0.1:{PORT}", "--no-control-socket",
                    "httpbin:app", "-k", "gevent"],
    "py-tuned": [str(PY / ".venv/bin/gunicorn"), "-b", f"127.0.0.1:{PORT}", "--no-control-socket",
                 "httpbin:app", "-k", "gevent", "-w", str(CORES)],
    "rust": [str(RS)],
    "rust-cached": [str(RS_PERF)],
    "rust-axum": [str(RS_AXUM)],
}

# (name, method, path, extra oha args) - a mix of what httpbin is used for
WORKLOADS = [
    ("get", "GET", "/get?a=1&b=dos", []),
    ("post-json", "POST", "/post", ["-T", "application/json", "-d", json.dumps(
        {"user": "ana", "items": [1, 2, 3], "note": "hola mundo", "nested": {"k": True}})]),
    ("headers", "GET", "/headers", ["-H", "X-Custom: valor", "-H", "Accept-Language: es-CO"]),
    ("gzip", "GET", "/gzip", []),
    ("bytes", "GET", "/bytes/4096?seed=42", []),
]


def log(msg):
    line = f"[{datetime.datetime.now().isoformat(timespec='seconds')}] {msg}"
    print(line, flush=True)
    with LOG.open("a") as f:
        f.write(line + "\n")


def tree(proc):
    try:
        return [proc] + proc.children(recursive=True)
    except psutil.NoSuchProcess:
        return []


def cpu_seconds(proc):
    total = 0.0
    for p in tree(proc):
        try:
            t = p.cpu_times()
            total += t.user + t.system
        except psutil.NoSuchProcess:
            pass
    return total


def footprint_mb(pid):
    out = subprocess.run(["footprint", "-p", str(pid)], capture_output=True, text=True).stdout
    m = re.search(r"Footprint:\s+([\d.]+)\s*([KMG]B)", out)
    if not m:
        return None
    v, unit = float(m.group(1)), m.group(2)
    return v / 1024 if unit == "KB" else v * 1024 if unit == "GB" else v


def memory(proc):
    rss = 0.0
    fp = 0.0
    procs = tree(proc)
    for p in procs:
        try:
            rss += p.memory_info().rss / 2**20
            fp += footprint_mb(p.pid) or 0.0
        except psutil.NoSuchProcess:
            pass
    return {"rss_mb": round(rss, 2), "footprint_mb": round(fp, 2), "processes": len(procs)}


def start(variant):
    # gunicorn reads these from the environment: drop them so only the flags above set the workers
    env = {k: v for k, v in os.environ.items() if k not in ("WEB_CONCURRENCY", "GUNICORN_CMD_ARGS")}
    env["BIND"] = f"127.0.0.1:{PORT}"
    p = subprocess.Popen(VARIANTS[variant], cwd=PY if variant.startswith("py") else (RS_AXUM.parents[2] if variant == "rust-axum" else None), env=env,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    proc = psutil.Process(p.pid)
    for _ in range(100):
        try:
            subprocess.run(["curl", "-sf", "-o", "/dev/null", f"http://127.0.0.1:{PORT}/get"], check=True)
            break
        except subprocess.CalledProcessError:
            time.sleep(0.1)
    else:
        raise RuntimeError(f"{variant} did not start")
    return p, proc


def stop(p):
    try:
        os.killpg(p.pid, signal.SIGTERM)
        p.wait(timeout=10)
    except Exception:
        os.killpg(p.pid, signal.SIGKILL)


def oha(method, path, extra, duration, concurrency=None, rate=None):
    cmd = ["oha", "--no-tui", "--output-format", "json", "-z", f"{duration}s", "-m", method,
           "-H", "Host: httpbin.test", *extra]
    if rate:
        cmd += ["-q", str(rate), "-c", "64"]
    else:
        cmd += ["-c", str(concurrency)]
    cmd.append(f"http://127.0.0.1:{PORT}{path}")
    r = json.loads(subprocess.run(cmd, capture_output=True, text=True).stdout)
    s = r["summary"]
    pct = r.get("latencyPercentiles", {})
    codes = r.get("statusCodeDistribution", {})
    return {
        "requests": sum(int(v) for v in codes.values()),
        "status_codes": codes,
        "rps": round(s["requestsPerSec"], 1),
        "p50_ms": round(pct.get("p50", 0) * 1000, 3),
        "p99_ms": round(pct.get("p99", 0) * 1000, 3),
        "success_rate": s["successRate"],
        "errors": r.get("errorDistribution", {}),
    }


def wait_for_quiet(max_load, timeout=120):
    """Waits (up to timeout s) until the 1-minute load average is below max_load."""
    t0 = time.time()
    while os.getloadavg()[0] > max_load and time.time() - t0 < timeout:
        time.sleep(5)
    return round(os.getloadavg()[0], 2)


def version(cmd):
    try:
        return subprocess.run(cmd, capture_output=True, text=True).stdout.strip()
    except OSError:
        return None


def measure(variant, duration, rate, concurrency):
    p, proc = start(variant)
    try:
        for name, method, path, extra in WORKLOADS:  # warm-up
            oha(method, path, extra, 1, concurrency=8)
        time.sleep(1)
        result = {"variant": variant, "idle": memory(proc), "workloads": {}}
        peak = {"rss_mb": 0, "footprint_mb": 0}
        for name, method, path, extra in WORKLOADS:
            c0 = cpu_seconds(proc)
            closed = oha(method, path, extra, duration, concurrency=concurrency)
            closed["cpu_s_per_1k"] = round((cpu_seconds(proc) - c0) / max(closed["requests"], 1) * 1000, 4)
            m = memory(proc)
            peak = {k: max(peak[k], m[k]) for k in peak}
            c0 = cpu_seconds(proc)
            opened = oha(method, path, extra, duration, rate=rate)
            opened["cpu_s_per_1k"] = round((cpu_seconds(proc) - c0) / max(opened["requests"], 1) * 1000, 4)
            m = memory(proc)
            peak = {k: max(peak[k], m[k]) for k in peak}
            result["workloads"][name] = {"closed": closed, "open": opened}
            log(f"{variant:12s} {name:10s} max {closed['rps']:>9} rps | at {rate} rps p50 "
                f"{opened['p50_ms']} ms p99 {opened['p99_ms']} ms cpu/1k {opened['cpu_s_per_1k']} s")
        result["peak"] = peak
        return result
    finally:
        stop(p)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=5)
    ap.add_argument("--duration", type=int, default=15)
    ap.add_argument("--rate", type=int, default=400, help="open-loop requests per second")
    ap.add_argument("--concurrency", type=int, default=32)
    ap.add_argument("--variants", nargs="*", default=list(VARIANTS))
    ap.add_argument("--max-load", type=float, default=2.5, help="wait for the load average to drop below this")
    ap.add_argument("--dry", action="store_true")
    ap.add_argument("--out", default=str(OUT))
    args = ap.parse_args()
    if args.dry:
        args.rounds, args.duration, args.rate = 1, 2, 100

    load = os.getloadavg()
    meta = {
        "date": datetime.datetime.now().isoformat(timespec="seconds"),
        "machine": version(["sysctl", "-n", "machdep.cpu.brand_string"]),
        "memory_gb": int(version(["sysctl", "-n", "hw.memsize"]) or 0) // 2**30,
        "rustc": version(["rustc", "-V"]),
        "python": version([str(PY / ".venv/bin/python"), "-V"]),
        "gunicorn": version([str(PY / ".venv/bin/gunicorn"), "--version"]),
        "build_profiles": {"rust": "opt-level 3, flate2 with system zlib (agent's choice)",
                           "rust-cached": "same as rust",
                           "rust-axum": "opt-level 3, lto thin, codegen-units 1, flate2 default backend (agent's choice)"},
        "order": "rotated every round",
        "macos": platform.mac_ver()[0],
        "cores": CORES,
        "load_before": [round(x, 2) for x in load],
        "rounds": args.rounds, "duration_s": args.duration, "open_rate_rps": args.rate,
        "closed_concurrency": args.concurrency,
        "variants": {k: " ".join(v).replace(str(ROOT) + "/", "") for k, v in VARIANTS.items() if k in args.variants},
        "workloads": [w[0] + " " + w[1] + " " + w[2] for w in WORKLOADS],
        "load_generator": subprocess.run(["oha", "--version"], capture_output=True, text=True).stdout.strip(),
    }
    log(f"start {meta}")
    runs = []
    for r in range(args.rounds):
        # rotate the order every round so no variant always runs first or last
        order = args.variants[r % len(args.variants):] + args.variants[:r % len(args.variants)]
        for v in order:
            load = wait_for_quiet(args.max_load)
            res = measure(v, args.duration, args.rate, args.concurrency)
            res["round"] = r
            res["load_at_start"] = load
            runs.append(res)
    out = {"meta": meta, "runs": runs}
    if not args.dry:
        Path(args.out).write_text(json.dumps(out, indent=2))
        log(f"wrote {args.out}")
    else:
        print(json.dumps(runs[0]["idle"]), json.dumps(runs[0]["peak"]))


if __name__ == "__main__":
    main()
