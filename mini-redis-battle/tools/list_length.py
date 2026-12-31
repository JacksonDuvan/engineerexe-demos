"""LLEN and LRANGE 0 99 against the size of the list: median of 200 calls each, one client, no file. Also the counter with integer.rt
multiplying by 9 (mut-nine) next to the correct one. Usage: list_length.py > FILE"""
import json, statistics, time
from pathlib import Path
from persistence import Server
from resp import Conn

HERE = Path(__file__).resolve().parent
for name in ("redis-server.sh", "rust-v0/mini-redis", "blood-v0/mini-redis", "blood-v1/mini-redis", "rattle-v0/mini-redis"):
    s = Server(str(HERE / name), 7603)
    c, size = Conn(7603, 30), 0
    for target in (1000, 10000, 100000, 300000):
        while size < target:
            c.cmd("RPUSH", "list", *["item-%012d" % i for i in range(size, size + 1000)])
            size += 1000
        for cmd in (("LLEN", "list"), ("LRANGE", "list", 0, 99)):
            took = []
            for _ in range(200):
                t = time.perf_counter()
                c.cmd(*cmd)
                took.append((time.perf_counter() - t) * 1000)
            print(json.dumps({"server": name.split("/")[0], "items": size, "command": cmd[0], "median_ms": round(statistics.median(took), 4), "max_ms": round(max(took), 3)}), flush=True)
    s.kill()
for name in ("rattle-v0", "mut-nine"):
    s = Server(str(HERE / name / "mini-redis"), 7603)
    c = Conn(7603)
    c.cmd("SET", "visits", "100")
    print(json.dumps({"server": name, "command": "SET visits 100, INCR visits", "reply": c.cmd("INCR", "visits").decode().strip()}), flush=True)
    s.kill()
