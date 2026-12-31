"""Throws damaged requests at the server and checks that it lives. Usage: python3 garbage.py BINARY [PORT]"""
import os, random, sys
sys.path.insert(0, os.path.expanduser("~/battle/kit"))
from persistence import Server
from resp import Conn, encode

port = int(sys.argv[2]) if len(sys.argv) > 2 else 7013
s, r = Server(sys.argv[1], port), random.Random(1)
words = [b"SET", b"k", b"l", b"RPUSH", b"LPOP", b"LRANGE", b"0", b"-1", b"9223372036854775807", b"EX", b"NX", b"GET", b"", b"EXPIRE", b"INCRBY", b"DEL", b"-9223372036854775808"]
for _ in range(4000):
    data = bytearray(b"".join(encode([r.choice(words) for _ in range(r.randrange(1, 7))]) for _ in range(5)))
    for _ in range(r.randrange(4)):
        i = r.randrange(len(data))
        data[i:i + r.randrange(3)] = r.choice([b"", b"\r", b"\n", b"$", b"*", b"9", b"-", r.randbytes(2)])
    c = Conn(port)
    try:
        c.send(bytes(data))
        if r.random() < 0.5:
            c.s.shutdown(1)
            c.f.read()
    except OSError:
        pass
    c.close()
ok = s.p.poll() is None and Conn(port).cmd("PING") == b"+PONG\r\n"
s.kill()
print("garbage:", "alive" if ok else "FAIL")
sys.exit(not ok)
