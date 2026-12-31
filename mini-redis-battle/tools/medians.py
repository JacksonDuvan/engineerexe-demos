"""Medians of a bench.py file. Usage: medians.py FILE"""
import json, statistics, sys
from collections import defaultdict
groups = defaultdict(list)
for line in open(sys.argv[1]):
    r = json.loads(line)
    groups[(r["fsync"], r["pipeline"], r["test"], r["server"])].append(r)
for key, rows in sorted(groups.items()):
    rps = [r["rps"] for r in rows]
    m = statistics.median(rps)
    print(*key, f"n={len(rows)} rps={m:,.0f} spread=-{(m-min(rps))/m:.1%}/+{(max(rps)-m)/m:.1%} p99={statistics.median(r['p99_ms'] for r in rows)} max={max(r['max_ms'] for r in rows)}")
