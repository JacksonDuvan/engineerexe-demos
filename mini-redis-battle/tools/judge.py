"""Hidden judge: 500 cases against a real Redis, side by side, plus persistence. Usage: judge.py BINARY --label NAME [--out FILE]"""
import argparse, collections, datetime, json, random, subprocess, tempfile, time
from cases import hidden, random_steps
from resp import Conn, run_case, differences
from persistence import Server, wait_port, restart, torn, commands, expired_replay, dump, close_enough

p = argparse.ArgumentParser()
p.add_argument("binary")
p.add_argument("--label", required=True)
p.add_argument("--port", type=int, default=7100)
p.add_argument("--out")
p.add_argument("--replies-only", action="store_true")
a = p.parse_args()
rport = a.port + 1
tmp = tempfile.mkdtemp()
redis = subprocess.Popen(["redis-server", "--port", str(rport), "--save", "", "--appendonly", "no", "--dir", tmp], stdout=subprocess.DEVNULL)
wait_port(rport, redis)
started, fails = time.time(), []
try:
    server = Server(a.binary, a.port)
    cases = hidden()
    for case in cases:
        bad = differences(case, run_case(rport, case), run_case(a.port, case))
        if bad:
            fails.append({"case": case["name"], "steps": [[repr(x[:80]) for x in b[0][:4]] for b in bad[:3]], "want": repr(bad[0][1][:160]), "got": repr(bad[0][2][:160])})
        if server.p.poll() is not None:
            fails[-1]["crashed"] = server.p.returncode
            server = Server(a.binary, a.port)
    server.kill()

    persist = {}
    if not a.replies_only:
        keys = ["k%d" % i for i in range(6)]
        r = random.Random(77)

        def redis_state(data):
            """What a real Redis sees after replaying these bytes."""
            c = Conn(rport)
            c.cmd("FLUSHALL")
            ends = commands(data)
            c.send(data[:ends[-1]] if ends else b"")
            for _ in ends:
                c.reply()
            c.close()
            return dump(rport, keys)

        ok = readable = 0
        for i in range(20):
            good, data, before = restart(a.binary, a.port, random_steps(r, 200), keys)
            ok += good
            readable += close_enough(before, redis_state(data))
        persist["restart_after_kill"] = "%d/20" % ok
        persist["redis_reads_its_file"] = "%d/20" % readable
        cuts = sorted(r.sample(range(len(data)), 200))
        bad = torn(a.binary, a.port, data, cuts, keys, lambda cut: redis_state(data[:cut]))
        persist["torn_file"] = "%d/200" % (200 - len(bad))
        persist["torn_file_examples"] = bad[:3]
        good, x, y = expired_replay(a.binary, a.port)
        persist["expired_key_stays_dead"] = good
        persist["expired_key_detail"] = [repr(x), repr(y)]
finally:
    redis.kill()
result = {"time": datetime.datetime.now().isoformat(timespec="seconds"), "label": a.label, "passed": len(cases) - len(fails), "cases": len(cases),
          "persistence": persist, "seconds": round(time.time() - started, 1), "failures": fails}
print(json.dumps({**result, "failures": fails[:12]}, indent=1))
if a.out:
    open(a.out, "a").write(json.dumps(result) + "\n")
