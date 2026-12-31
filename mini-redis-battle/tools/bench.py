"""Speed of each server with redis-benchmark. The server is pinned to one core and the client to others.
Usage: bench.py --out FILE --server NAME=BINARY ... [--rounds 5] [--fsync off,everysec,always] [--pipelines 1,16]
Rounds interleave the servers and rotate their order, and every run is kept."""
import argparse, csv, io, json, os, subprocess, tempfile, time
from persistence import wait_port

SERVER_CORE, CLIENT_CORES = "2", ["4", "5", "6", "7"]
p = argparse.ArgumentParser()
p.add_argument("--out", required=True)
p.add_argument("--server", action="append", required=True)
p.add_argument("--rounds", type=int, default=5)
p.add_argument("--fsync", default="off")
p.add_argument("--pipelines", default="1,16")
p.add_argument("--tests", default="set,get,incr,lpush,lrange_100")
p.add_argument("--seconds", type=float, default=2, help="approximate length of each test")
p.add_argument("--data", type=int, default=64)
p.add_argument("--dir", default=os.path.expanduser("~"), help="folder for the append-only file (a real disk, not tmpfs)")
a = p.parse_args()
servers = [s.split("=", 1) for s in a.server]
port = 7300


def client(test, n, pipeline):
    """Four single-threaded clients at once (12 connections each). With --threads, redis-benchmark only notices the end every
    250 ms, which rounds the result; separate processes stop on time. Throughput is the sum; latency, the worst of the four."""
    procs = [subprocess.Popen(["taskset", "-c", core, "redis-benchmark", "-p", str(port), "-t", test, "-n", str(n // 4), "-P", str(pipeline),
                               "-c", "12", "-d", str(a.data), "-r", "1000000", "--csv"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
             for core in CLIENT_CORES]
    rows = []
    for proc in procs:
        out = proc.communicate(timeout=120)[0]
        rows.append(list(csv.DictReader(io.StringIO(out[out.index('"test"'):])))[-1])  # LRANGE prints first the LPUSH that fills its list
    worst = lambda k: max(float(r[k]) for r in rows)
    return {"rps": round(sum(float(r["rps"]) for r in rows)), "p50_ms": worst("p50_latency_ms"), "p99_ms": worst("p99_latency_ms"), "max_ms": worst("max_latency_ms")}


def rss_kib(pid):
    return int(next(l for l in open(f"/proc/{pid}/status") if l.startswith("VmRSS")).split()[1])


for rnd in range(a.rounds):
    for fsync in a.fsync.split(","):
        for name, binary in servers[rnd % len(servers):] + servers[:rnd % len(servers)]:
            for pipeline in map(int, a.pipelines.split(",")):
                with tempfile.TemporaryDirectory(dir=a.dir) as d:
                    env = {**os.environ, "BIND": f"127.0.0.1:{port}", "AOF": "" if fsync == "off" else d + "/a.aof", "FSYNC": "no" if fsync == "off" else fsync}
                    proc = subprocess.Popen(["taskset", "-c", SERVER_CORE, binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                    try:
                        wait_port(port, proc)
                        idle = rss_kib(proc.pid)
                        for test in a.tests.split(","):
                            probe = client(test, 20000, pipeline)
                            row = client(test, max(20000, int(probe["rps"] * a.seconds)), pipeline)
                            row = {"round": rnd, "server": name, "fsync": fsync, "pipeline": pipeline, "test": test, **row, "rss_idle_kib": idle, "rss_kib": rss_kib(proc.pid)}
                            print(json.dumps(row), file=open(a.out, "a"), flush=True)
                    finally:
                        proc.kill()
                        proc.wait()
                        time.sleep(0.2)
