"""Cuts an append-only file at every byte and checks the recovery, then a crude throughput figure."""
import os, sys, tempfile, time
sys.path.insert(0, os.path.expanduser("~/battle/kit"))
from resp import Conn, encode
from persistence import Server, close_enough, commands, dump
B, P = sys.argv[1], 7012
keys = ["a", "l", "b"]
with tempfile.TemporaryDirectory() as d:
    f = d + "/a.aof"
    s = Server(B, P, f); c = Conn(P)
    for a in [["SET", "a", "1"], ["RPUSH", "l", "x", "y\r\n*1"], ["INCR", "a"], ["EXPIRE", "l", "500"], ["LPOP", "l"], ["SET", "b", "z", "EX", "900"], ["FLUSHALL"], ["SET", "b", "q" * 12]]:
        c.cmd(*a)
    s.kill(); data = open(f, "rb").read(); ends = [0] + commands(data); want = {}
    for e in ends:
        open(f, "wb").write(data[:e]); s = Server(B, P, f); want[e] = dump(P, keys); s.kill()
    bad = 0
    for cut in range(len(data) + 1):
        open(f, "wb").write(data[:cut]); s = Server(B, P, f); got = dump(P, keys)
        e = max(x for x in ends if x <= cut); size = os.path.getsize(f)
        Conn(P).cmd("SET", "after", "1"); s.kill()
        # Compare TTLs with the tolerance of the kit: time passes between the two readings.
        bad += not close_enough(got, want[e]) or size != e or open(f, "rb").read() != data[:e] + encode([b"SET", b"after", b"1"])
    print("torn: %d cuts, %d bad" % (len(data) + 1, bad))
    for aof in ("", d + "/bench.aof"):
        s = Server(B, P, aof); c = Conn(P, 60)
        for name, cmd in [("SET", lambda i: [b"SET", b"key:%d" % (i % 10000), b"x" * 32]), ("GET", lambda i: [b"GET", b"key:%d" % (i % 10000)]), ("INCR", lambda i: [b"INCR", b"n:%d" % (i % 100)]), ("LPUSH", lambda i: [b"LPUSH", b"l", b"x" * 32]), ("LPOP", lambda i: [b"LPOP", b"l"])]:
            blob = b"".join(encode(cmd(i)) for i in range(200000)); t = time.time()
            c.send(blob); need = 200000; got = 0
            while got < need:
                line = c.f.readline()
                if line[:1] == b"$" and line != b"$-1\r\n": c.f.readline()
                got += 1
            print("%-6s aof=%-5s %.0f k/s (client in Python)" % (name, bool(aof), need / (time.time() - t) / 1000))
        cpu = sum(map(int, open("/proc/%d/stat" % s.p.pid).read().split()[13:15]))
        print("server CPU for 1M commands: %.2f s" % (cpu / 100)); s.kill()
