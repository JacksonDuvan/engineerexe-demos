"""Derives the numbers the video shows from the raw benchmark files.

Every value is a median over the 5 interleaved rounds of one benchmark run.
CPU per request is measured in the open loop (every variant under the same
400 requests per second), as CPU seconds per 1000 requests = ms per request.
The video uses bench-3.json: all five variants in one run, order rotated every
round, each measurement waited up to 120 s for the 1-min load average to drop below
2.5 (start loads 1.32-4.95, median 2.44). bench.json and bench-2.json
are earlier runs, kept for the record.

Usage: python3 tools/summary.py  ->  assets/data/results.json
"""

import json
import statistics
from pathlib import Path

DATA = Path(__file__).resolve().parent.parent / "assets" / "data"


def med(values):
    return round(statistics.median(values), 3)


def table(run):
    out = {}
    workloads = [w.split()[0] for w in run["meta"]["workloads"]]
    for variant in sorted({r["variant"] for r in run["runs"]}):
        rows = [r for r in run["runs"] if r["variant"] == variant]
        out[variant] = {
            "idle_rss_mb": med([r["idle"]["rss_mb"] for r in rows]),
            "idle_footprint_mb": med([r["idle"]["footprint_mb"] for r in rows]),
            "peak_rss_mb": med([r["peak"]["rss_mb"] for r in rows]),
            "processes": rows[0]["idle"]["processes"],
            "workloads": {w: {
                "max_rps": med([r["workloads"][w]["closed"]["rps"] for r in rows]),
                "cpu_ms_per_request": med([r["workloads"][w]["open"]["cpu_s_per_1k"] for r in rows]),
                "p50_ms": med([r["workloads"][w]["open"]["p50_ms"] for r in rows]),
                "p99_ms": med([r["workloads"][w]["open"]["p99_ms"] for r in rows]),
            } for w in workloads},
        }
    return out


def relative(t, variant, base="py-original"):
    rel = {}
    for w, v in t[variant]["workloads"].items():
        b = t[base]["workloads"][w]
        rel[w] = {
            "cpu_change_pct": round((v["cpu_ms_per_request"] / b["cpu_ms_per_request"] - 1) * 100, 1),
            "throughput_x": round(v["max_rps"] / b["max_rps"], 1),
        }
    rel["median_cpu_change_pct"] = round(statistics.median(x["cpu_change_pct"] for x in rel.values()), 1)
    rel["idle_rss_change_pct"] = round((t[variant]["idle_rss_mb"] / t[base]["idle_rss_mb"] - 1) * 100, 1)
    return rel


def main():
    run = json.loads((DATA / "bench-3.json").read_text())
    t = table(run)
    loads = [r["load_at_start"] for r in run["runs"]]
    out = {
        "note": __doc__.strip().splitlines()[0],
        "source": "bench-3.json",
        "meta": run["meta"],
        "load_at_start": {"min": min(loads), "max": max(loads), "median": med(loads)},
        "table": t,
        "vs_py_original": {v: relative(t, v) for v in t if v != "py-original"},
    }
    (DATA / "results.json").write_text(json.dumps(out, indent=2))
    print("load at start", out["load_at_start"])
    for v, row in t.items():
        print(f"{v:12} idle rss {row['idle_rss_mb']} fp {row['idle_footprint_mb']} peak {row['peak_rss_mb']} procs {row['processes']}")
        for w, x in row["workloads"].items():
            print(f"    {w:10} {x}")
    for v, rel in out["vs_py_original"].items():
        print(f"{v:12}", "median cpu", rel["median_cpu_change_pct"], "%  idle rss", rel["idle_rss_change_pct"],
              "%", {w: (x["cpu_change_pct"], x["throughput_x"]) for w, x in rel.items() if isinstance(x, dict)})


if __name__ == "__main__":
    main()
