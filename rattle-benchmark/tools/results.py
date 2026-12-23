"""Medians and ratios behind the figures of the script, from the second EC2 session (rustc 1.100.1).

Writes assets/data/ec2/r2/results.json.
"""
import json
from pathlib import Path
from statistics import median

DATA = Path(__file__).resolve().parent.parent / "assets/data/ec2/r2"
bench, tail, builds = (json.loads((DATA / f"{n}.json").read_text()) for n in ("bench", "tail", "builds"))
proofs = [json.loads(l) for l in (DATA / "proofs.jsonl").read_text().splitlines() if l.strip()]
servers, latency = {}, {}
for name in dict.fromkeys(r["variant"] for r in bench["runs"]):
    runs = [r for r in bench["runs"] if r["variant"] == name]
    med = lambda f: median(f(r) for r in runs)
    servers[name] = {
        "rounds": len(runs),
        "idle_mb": round(med(lambda r: r["idle"]["footprint_mb"]), 2),
        "max_rps": {w: round(med(lambda r: r["workloads"][w]["closed"]["rps"])) for w in runs[0]["workloads"]},
        "rps_range": {w: [round(f(r["workloads"][w]["closed"]["rps"] for r in runs)) for f in (min, max)] for w in runs[0]["workloads"]},
        "cpu_ms_per_request_get_400rps": round(med(lambda r: r["workloads"]["get"]["open"]["cpu_s_per_1k"]), 3),
    }
for name in dict.fromkeys(r["variant"] for r in tail["runs"]):
    runs = [r for r in tail["runs"] if r["variant"] == name]
    latency[name] = {"rounds": len(runs), **{k: round(median(r[k] for r in runs), 2) for k in ("p50_ms", "p99_ms", "p999_ms")}}
rps = lambda v, w="get": servers[v]["max_rps"][w]
workloads = servers["rattle"]["max_rps"]
out = {"servers": servers, "tail_64k_1000rps": latency, "build_medians_s": builds["medians"], "proofs": proofs,
       "ratios": {f"rattle_vs_{v}_{w}": round(rps("rattle", w) / rps(v, w), 3)
                  for v in servers if v != "rattle" for w in workloads if w in servers[v]["max_rps"]}
       | {f"rattle_src_rustc_vs_axum_{w}": round(rps("rattle-src-rustc", w) / rps("rust-axum", w), 3) for w in workloads}}
(DATA / "results.json").write_text(json.dumps(out, indent=1))
print(json.dumps(out, indent=1))
