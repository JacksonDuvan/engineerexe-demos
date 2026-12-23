"""Runs httpbin's own test suite (test_httpbin.py) over HTTP against a server
and logs the pass rate, so it can be compared with the judge's match rate.

Usage: python3 tools/run_tests.py --target http://127.0.0.1:18082 --label port-v0
"""

import argparse
import datetime
import json
import os
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PY = ROOT / "bench" / "httpbin-py"
RUNS = ROOT / "assets" / "data" / "test-runs.jsonl"

ap = argparse.ArgumentParser()
ap.add_argument("--target", required=True)
ap.add_argument("--label", required=True)
ap.add_argument("--no-log", action="store_true")
args = ap.parse_args()

env = dict(os.environ, HTTPBIN_TEST_TARGET_URL=args.target)
p = subprocess.run([str(PY / ".venv/bin/python"), "-m", "unittest", "test_httpbin"],
                   cwd=PY, env=env, capture_output=True, text=True, timeout=900)
out = p.stderr
ran = int(re.search(r"Ran (\d+) tests", out).group(1))
skipped = int((re.search(r"skipped=(\d+)", out) or [0, 0])[1])
failures = int((re.search(r"failures=(\d+)", out) or [0, 0])[1])
errors = int((re.search(r"errors=(\d+)", out) or [0, 0])[1])
run = ran - skipped
passed = run - failures - errors
failed_names = re.findall(r"^(?:FAIL|ERROR): (\w+)", out, re.M)
summary = {
    "label": args.label,
    "time": datetime.datetime.now().isoformat(timespec="seconds"),
    "tests_run": run,
    "passed": passed,
    "pass_rate": round(passed / run, 4) if run else 0,
    "skipped_local_only": skipped,
    "failed": failed_names,
}
if not args.no_log:
    RUNS.parent.mkdir(parents=True, exist_ok=True)
    with RUNS.open("a") as f:
        f.write(json.dumps(summary) + "\n")
print(json.dumps({k: v for k, v in summary.items() if k != "failed"}), "| failed:", len(failed_names))
