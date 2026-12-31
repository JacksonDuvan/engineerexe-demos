"""Median and spread of the speed runs. Usage: summary.py FILE"""
import collections, json, statistics as st, sys
g = collections.defaultdict(list)
for l in open(sys.argv[1]):
    r = json.loads(l)
    g[r["fsync"], r["pipeline"], r["test"], r["server"]].append(r)
names = list(dict.fromkeys(k[3] for k in g))
print("%-9s %3s %-11s" % ("fsync", "P", "test"), *["%22s" % n for n in names])
for key in dict.fromkeys(k[:3] for k in g):
    cells = []
    for n in names:
        rows = g[(*key, n)]
        v = [r["rps"] for r in rows]
        cells.append("%9d ±%2.0f%% p99 %.2f" % (st.median(v), 50 * (max(v) - min(v)) / st.median(v), st.median(r["p99_ms"] for r in rows)))
    print("%-9s %3s %-11s" % key, *["%22s" % c for c in cells])
for n in names:
    rows = [r for k, v in g.items() if k[3] == n for r in v]
    print(n, "runs", len(rows), "idle MiB %.1f" % (st.median(r["rss_idle_kib"] for r in rows) / 1024))
