"""Visible tests. Usage: python3 run_tests.py BINARY [--port 7001]. Expected replies were recorded from Redis 8.0.5."""
import argparse, base64, json, random, sys
from pathlib import Path
from resp import run_case, differences
from persistence import Server, restart, torn, commands

p = argparse.ArgumentParser()
p.add_argument("binary")
p.add_argument("--port", type=int, default=7001)
a = p.parse_args()
d = lambda x: base64.b64decode(x)
failed = total = 0


def report(name, ok, detail=""):
    global failed, total
    total += 1
    failed += not ok
    if not ok:
        print("FAIL", name, detail)


s = Server(a.binary, a.port)
for line in open(Path(__file__).parent / "visible.jsonl"):
    case = json.loads(line)
    case["steps"] = [[d(x) for x in st] for st in case["steps"]]
    bad = differences(case, [d(x) for x in case["want"]], run_case(a.port, case))
    report(case["name"], not bad, "".join("\n   %r\n     want %r\n     got  %r" % (b[0], b[1][:200], b[2][:200]) for b in bad[:3]))
s.kill()

steps = [[b"SET", b"a", b"1"], [b"RPUSH", b"l", b"x", b"y"], [b"INCR", b"a"], [b"EXPIRE", b"l", b"500"], [b"LPOP", b"l"], [b"SET", b"b", b"z", b"EX", b"900"], [b"DEL", b"b"], [b"SET", b"b", b"q"]]
keys = ["a", "l", "b"]
ok, data, before = restart(a.binary, a.port, steps, keys)
report("persistence: kill -9 and restart", ok)
ends = commands(data)
report("persistence: the file holds only complete commands", bool(ends) and ends[-1] == len(data))
last = {**before, "b": (b"$-1\r\n", -1)}
if ends:
    bad = torn(a.binary, a.port, data, [len(data) - 3], keys, lambda cut: last)
    report("persistence: last command cut short", not bad, str(bad))
print("%d/%d passed" % (total - failed, total))
sys.exit(failed > 0)
