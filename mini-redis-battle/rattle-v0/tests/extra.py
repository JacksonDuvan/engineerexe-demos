"""More tests than the visible ones. Usage: python3 extra.py BINARY [PORT]"""
import os, random, resource, socket, subprocess, sys, tempfile, threading, time
sys.path.insert(0, os.path.expanduser("~/battle/kit"))
from persistence import Server, commands, dump, torn
from resp import Conn, encode

BINARY, PORT = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 7013
failed = total = 0


def check(name, ok, detail=""):
    global failed, total
    total += 1
    failed += not ok
    if not ok:
        print("FAIL", name, str(detail)[:600])


MAX, MIN = 2**63 - 1, -(2**63)
INT, SYN = "-ERR value is not an integer or out of range", "-ERR syntax error"
POS, WRONG = "-ERR value is out of range, must be positive", "-WRONGTYPE Operation against a key holding the wrong kind of value"
OVER = "-ERR increment or decrement would overflow"
arity = lambda c: "-ERR wrong number of arguments for '%s' command" % c
when = lambda c: "-ERR invalid expire time in '%s' command" % c
unknown = lambda c, a: "-ERR unknown command '%s', with args beginning with: %s" % (c, a)
EDGES = [
    ("SET k v ex 10 EX 20", "+OK"), ("TTL k", ":20"), ("SET k v", "+OK"), ("TTL k", ":-1"),
    ("SET k v nx nx", "$-1"), ("SET k v NX XX", SYN), ("SET k v EX 10 PX 10", SYN), ("SET k v PXAT", SYN),
    ("SET k v EX abc XX NX", SYN), ("SET k v EX 0", when("set")), ("SET k v PX -1", when("set")),
    ("SET k v EX %d" % MAX, when("set")), ("SET k v PX %d" % MAX, when("set")), ("SET k v PXAT %d" % MAX, "+OK"),
    ("SET k v EX 01", INT), ("SET k v EX +1", INT), ("SET k v NX EX 0", when("set")), ("GET k", "$1\r\nv"),
    ("SET k v PXAT 1", "+OK"), ("GET k", "$-1"), ("EXISTS k", ":0"),
    ("INCRBY n %d" % MIN, ":%d" % MIN), ("INCRBY n -1", OVER), ("INCRBY n %d" % MAX, ":-1"), ("INCRBY n -0", INT),
    ("INCRBY n %d" % (MAX + 1), INT), ("INCRBY n", arity("incrby")), ("INCRBY n x y", arity("incrby")),
    ("SET n 007", "+OK"), ("INCR n", INT), ("SET n -0", "+OK"), ("INCR n", INT), ("SET n 5 EX 100", "+OK"), ("INCR n", ":6"),
    ("TTL n", ":100"), ("EXPIRE n %d" % MAX, when("expire")), ("EXPIRE n %d" % MIN, when("expire")),
    ("EXPIRE n %d" % (MAX // 1000), when("expire")), ("EXPIRE nokey %d" % MAX, when("expire")), ("EXPIRE n x", INT), ("EXPIRE nokey x", INT),
    ("EXPIRE n", arity("expire")), ("PEXPIREAT n %d" % MIN, ":1"), ("GET n", "$-1"), ("PEXPIREAT n 5", ":0"),
    ("SET n 1", "+OK"), ("PEXPIREAT n %d" % MAX, ":1"), ("TTL n", None), ("PERSIST n", ":1"), ("PERSIST n", ":0"), ("PERSIST no", ":0"),
    ("SET n 1", "+OK"), ("EXPIRE n 0", ":1"), ("DBSIZE", ":0"),
    ("RPUSH l a b c d e", ":5"), ("LPOP l 0", "*0"), ("LPOP l -1", POS), ("LPOP l x", POS), ("LPOP l 1 2", arity("lpop")),
    ("LPOP nol", "$-1"), ("LPOP nol 0", "*-1"), ("RPOP nol 3", "*-1"), ("LPOP nol -1", POS), ("RPOP l 2", "*2\r\n$1\r\ne\r\n$1\r\nd"),
    ("LRANGE l -100 100", "*3\r\n$1\r\na\r\n$1\r\nb\r\n$1\r\nc"), ("LRANGE l %d %d" % (MIN, MAX), "*3\r\n$1\r\na\r\n$1\r\nb\r\n$1\r\nc"),
    ("LRANGE l 1 1", "*1\r\n$1\r\nb"), ("LRANGE l 3 5", "*0"), ("LRANGE l 0 -4", "*0"), ("LRANGE l x 1", INT), ("LRANGE nol 0 -1", "*0"), ("LRANGE nol 0 x", INT),
    ("EXPIRE l 100", ":1"), ("LPUSH l z", ":4"), ("TTL l", ":100"), ("LPOP l %d" % MAX, "*4\r\n$1\r\nz\r\n$1\r\na\r\n$1\r\nb\r\n$1\r\nc"),
    ("EXISTS l", ":0"), ("RPUSH l q", ":1"), ("TTL l", ":-1"), ("INCR l", WRONG), ("INCRBY l x", INT), ("GET l", WRONG), ("LPOP l x", POS),
    ("SET l s", "+OK"), ("LLEN l", WRONG), ("LPUSH l", arity("lpush")), ("RPOP l", WRONG), ("LPOP l 0", WRONG), ("LRANGE l 0 0", WRONG),
    ("SET l s XX", "+OK"), ("DEL", arity("del")), ("EXISTS", arity("exists")), ("DBSIZE x", arity("dbsize")), ("PING a b", arity("ping")),
    ("GeT", arity("get")), ("APPEND k v", unknown("APPEND", "'k' 'v' ")), ("PEXPIREATX a", unknown("PEXPIREATX", "'a' ")),
    ("F" * 200 + " x", unknown("F" * 128, "'x' ")), ("FOO " + "a" * 200 + " b", unknown("FOO", "'" + "a" * 128 + "' ")),
    ("FOO " + "a" * 100 + " " + "b" * 100 + " c", unknown("FOO", "'" + "a" * 100 + "' '" + "b" * 25 + "' ")),
    ("FOO a\\0b c", unknown("FOO", "'a' 'c' ")), ("F\\r\\nO a\\r\\nb", unknown("F  O", "'a  b' ")),
    ("FLUSHALL", "+OK"), ("DBSIZE", ":0"),
]


def edges():
    s, c = Server(BINARY, PORT), None
    c = Conn(PORT)
    for text, want in EDGES:
        args = [a.replace("\\0", "\0").replace("\\r\\n", "\r\n") for a in text.split(" ")]
        got = c.cmd(*args)
        if want is not None:
            check("edge " + text[:80], got == want.encode() + b"\r\n", "want %r got %r" % (want, got))
    check("empty name", c.cmd("", "x") == unknown("", "'x' ").encode() + b"\r\n")
    c.cmd("SET", "", "")
    check("empty key and value", c.cmd("GET", "") == b"$0\r\n\r\n")
    c.send(b"*0\r\n*-1\r\n" + encode([b"PING"]))
    check("empty requests are skipped", c.reply() == b"+PONG\r\n")

    err = b"-ERR Protocol error: "
    for data, want in [(b"*x\r\n", b"invalid multibulk length"), (b"*1\r\n$x\r\n", b"invalid bulk length"), (b"*1\r\n$-1\r\n", b"invalid bulk length"),
                       (b"*1\r\n$536870913\r\n", b"invalid bulk length"), (b"*2147483648\r\n", b"invalid multibulk length"), (b"*1\r\n:4\r\n", b"expected '$', got ':'"),
                       (b"*1\r\n$4\r\nPINGxx", b""), (b"*" + b"1" * 70000, b"too big mbulk count string"), (b"PING\r\n", b""), (b"*1\n$4\r\n", b""), (b"\0\xff", b"")]:
        c2 = Conn(PORT)
        c2.send(encode([b"PING"]) + data)
        ok = c2.reply() == b"+PONG\r\n"
        try:
            rest = c2.f.read()
        except ConnectionResetError:
            rest = b"reset"
        check("malformed %r" % data[:20], ok and (rest == b"reset" or rest.startswith(err + want)), rest)
    check("alive after malformed requests", c.cmd("PING") == b"+PONG\r\n")

    c3 = socket.create_connection(("127.0.0.1", PORT))
    c3.sendall(encode([b"PING"]) * 10000 + b"*1\r\n$4\r\nPI")
    c3.shutdown(socket.SHUT_WR)
    check("half-closed client gets its replies", c3.makefile("rb").read() == b"+PONG\r\n" * 10000)

    big = os.urandom(1 << 20) * 63
    check("SET 63 MiB", c.cmd("SET", "big", big) == b"+OK\r\n")
    check("GET 63 MiB", c.cmd("GET", "big") == b"$%d\r\n%s\r\n" % (len(big), big))
    start = time.time()
    n = 4_000_000
    c.s.settimeout(60)
    c.send(b"*%d\r\n$5\r\nRPUSH\r\n$1\r\nm\r\n" % (n + 2) + b"$1\r\nx\r\n" * n)
    check("RPUSH of 4M values", c.reply() == b":%d\r\n" % n)
    check("... in good time", time.time() - start < 10, time.time() - start)
    c.cmd("FLUSHALL")

    # A client that sends a lot before it reads anything, while others are served.
    c.cmd("SET", "v", b"x" * 100000)
    slow = Conn(PORT, 60)
    slow.send(encode([b"GET", b"v"]) * 1000)
    time.sleep(0.3)
    start = time.time()
    check("others are served", c.cmd("PING") == b"+PONG\r\n" and time.time() - start < 0.5)
    check("slow reader", all(slow.reply() == b"$100000\r\n" + b"x" * 100000 + b"\r\n" for _ in range(1000)))

    conns = [Conn(PORT, 30) for _ in range(1000)]
    for i, k in enumerate(conns):
        k.send(encode([b"SET", b"c%d" % i, b"%d" % i]) + encode([b"GET", b"c%d" % i]))
    good = all(k.reply() == b"+OK\r\n" and k.reply() == b"$%d\r\n%d\r\n" % (len(str(i)), i) for i, k in enumerate(conns))
    check("1000 connections", good and c.cmd("DBSIZE") == b":1001\r\n")
    for k in conns:
        k.s.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, b"\1\0\0\0\0\0\0\0")
        k.send(encode([b"GET", b"v"]) * 20)
        k.close()
    check("alive after 1000 resets", c.cmd("PING") == b"+PONG\r\n")

    # More clients than descriptors: the rest wait, and are served once others leave.
    cpu = lambda: sum(map(int, open("/proc/%d/stat" % s.p.pid).read().split()[13:15]))
    resource.setrlimit(resource.RLIMIT_NOFILE, (4096, resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
    many = [socket.create_connection(("127.0.0.1", PORT), timeout=20) for _ in range(1100)]
    before = cpu()
    time.sleep(1)
    check("no spinning when out of descriptors", cpu() - before < 20, cpu() - before)
    for k in many[:200]:
        k.close()
    many[-1].sendall(encode([b"PING"]))
    check("waiting client is served", many[-1].recv(100) == b"+PONG\r\n")
    for k in many:
        k.close()
    before = cpu()
    time.sleep(1)
    check("idle server is idle", cpu() - before < 3, cpu() - before)
    s.kill()
    resource.setrlimit(resource.RLIMIT_NOFILE, (1024, resource.getrlimit(resource.RLIMIT_NOFILE)[1]))


class Model:
    """What Redis does, written independently, without the errors that the edge cases cover."""

    def __init__(self):
        self.d = {}

    def run(self, a):
        name, k = a[0].upper(), a[1] if len(a) > 1 else None
        v = self.d.get(k)
        wrong = WRONG.encode() + b"\r\n"
        bulk = lambda x: b"$-1\r\n" if x is None else b"$%d\r\n%s\r\n" % (len(x), x)
        arr = lambda xs: b"*%d\r\n" % len(xs) + b"".join(map(bulk, xs))
        num = lambda n: b":%d\r\n" % n
        if name == b"SET":
            opts = [x.upper() for x in a[3:]]
            if (b"NX" in opts and v) or (b"XX" in opts and not v):
                return b"$-1\r\n"
            self.d[k] = [a[2], int(a[-1]) if b"PXAT" in opts else None]
            return b"+OK\r\n"
        if name == b"GET":
            return bulk(None) if not v else wrong if isinstance(v[0], list) else bulk(v[0])
        if name == b"DEL":
            return num(sum(self.d.pop(x, None) is not None for x in a[1:]))
        if name == b"EXISTS":
            return num(sum(x in self.d for x in a[1:]))
        if name == b"INCRBY":
            if v and isinstance(v[0], list):
                return wrong
            try:
                old = int(v[0]) if v else 0
                assert not v or str(old).encode() == v[0]
                assert MIN <= old <= MAX
            except (ValueError, AssertionError):
                return INT.encode() + b"\r\n"
            new = old + int(a[2])
            if not MIN <= new <= MAX:
                return OVER.encode() + b"\r\n"
            self.d.setdefault(k, [b"", None])[0] = b"%d" % new
            return num(new)
        if name == b"PEXPIREAT":
            if not v:
                return num(0)
            if int(a[2]) < time.time() * 1000:
                del self.d[k]
            else:
                v[1] = int(a[2])
            return num(1)
        if name == b"PERSIST":
            had = bool(v and v[1])
            if had:
                v[1] = None
            return num(had)
        if name == b"TTL":
            return num(-2) if not v else num(-1) if v[1] is None else b"far"
        if name == b"DBSIZE":
            return num(len(self.d))
        if name == b"FLUSHALL":
            self.d.clear()
            return b"+OK\r\n"
        if v and not isinstance(v[0], list):
            return wrong
        if name in (b"LPUSH", b"RPUSH"):
            l = self.d.setdefault(k, [[], None])[0]
            for x in a[2:]:
                l.insert(0, x) if name == b"LPUSH" else l.append(x)
            return num(len(l))
        if name in (b"LPOP", b"RPOP"):
            if not v:
                return b"$-1\r\n" if len(a) == 2 else b"*-1\r\n"
            out = [v[0].pop(0 if name == b"LPOP" else -1) for _ in range(min(len(v[0]), 1 if len(a) == 2 else int(a[2])))]
            if not v[0]:
                del self.d[k]
            return bulk(out[0]) if len(a) == 2 else arr(out)
        if name == b"LLEN":
            return num(len(v[0]) if v else 0)
        if name == b"LRANGE":
            l, i, j = v[0] if v else [], int(a[2]), int(a[3])
            i, j = max(i + len(l), 0) if i < 0 else i, j + len(l) if j < 0 else j
            return arr(l[i:j + 1] if j >= 0 else [])


FAR = b"4102444800000"


def random_command(r):
    key = lambda: b"k%d" % r.randrange(8)
    val = lambda: r.choice([b"", b"1", b"-5", b"007", b"abc", b"%d" % MAX, b"%d" % MIN, r.randbytes(r.randrange(60)), b"%d" % r.randrange(10**9), b"\r\n$3\r\n"])
    n = lambda: b"%d" % r.choice([0, 1, 2, 3, -1, -2, -3, 10, -10, MAX, MIN])
    name = r.choice([b"SET", b"SET", b"GET", b"DEL", b"EXISTS", b"INCRBY", b"PEXPIREAT", b"PERSIST", b"TTL", b"DBSIZE", b"LPUSH", b"RPUSH", b"LPUSH", b"RPUSH",
                     b"LPOP", b"RPOP", b"LLEN", b"LRANGE", b"LRANGE"] + [b"FLUSHALL"] * (r.random() < 0.05))
    rest = {b"SET": lambda: [key(), val()] + r.choice([[], [], [b"NX"], [b"xx"], [b"PXAT", FAR], [b"nx", b"pxat", FAR]]),
            b"DEL": lambda: [key() for _ in range(r.randrange(1, 4))], b"EXISTS": lambda: [key() for _ in range(r.randrange(1, 4))],
            b"INCRBY": lambda: [key(), n()], b"PEXPIREAT": lambda: [key(), r.choice([FAR, FAR, b"1", b"-9"])], b"DBSIZE": list, b"FLUSHALL": list,
            b"LPUSH": lambda: [key()] + [val() for _ in range(r.randrange(1, 6))], b"RPUSH": lambda: [key()] + [val() for _ in range(r.randrange(1, 6))],
            b"LPOP": lambda: [key()] + r.choice([[], [b"%d" % r.randrange(6)]]), b"RPOP": lambda: [key()] + r.choice([[], [b"%d" % r.randrange(6)]]),
            b"LRANGE": lambda: [key(), n(), n()]}.get(name, lambda: [key()])()
    return [r.choice([name, name.lower()])] + rest


def fuzz(seed, fsync):
    r = random.Random(seed)
    with tempfile.TemporaryDirectory() as d:
        aof, m = d + "/a.aof", Model()
        for _ in range(4):
            s = Server(BINARY, PORT, aof, fsync)
            c = Conn(PORT, 30)
            for _ in range(40):
                cmds = [random_command(r) for _ in range(r.randrange(1, 200))]
                data, i = b"".join(map(encode, cmds)), 0
                while i < len(data):
                    step = r.choice([1, 7, 100, 5000, 200000])
                    c.send(data[i:i + step])
                    i += step
                for a in cmds:
                    want, got = m.run(a), c.reply()
                    if want == b"far":
                        ok = int(got[1:]) > 10**8
                    else:
                        ok = want == got
                    if not ok:
                        check("fuzz %d %s" % (seed, fsync), False, (a, want, got))
                        s.kill()
                        return
            s.kill()  # The next round starts from the file.
            data = open(aof, "rb").read()
            check("fuzz file is whole", not data or commands(data)[-1] == len(data))
        check("fuzz", True)


def expiry_and_replay():
    with tempfile.TemporaryDirectory() as d:
        aof = d + "/a.aof"
        s = Server(BINARY, PORT, aof)
        c = Conn(PORT)
        c.cmd("SET", "a", "5", "PX", "300")
        c.cmd("INCR", "a")
        c.cmd("PERSIST", "a")  # On replay the time has passed, yet the key has to survive.
        c.cmd("SET", "b", "5", "PX", "100")
        c.cmd("SET", "z", "5", "PX", "100")
        time.sleep(0.4)
        check("list over an expired string", c.cmd("RPUSH", "b", "x") == b":1\r\n")
        size = os.path.getsize(aof)
        for a in (["GET", "a"], ["LPOP", "b", "0"], ["DEL", "no"], ["PERSIST", "a"], ["SET", "a", "1", "NX"], ["LPUSH", "a", "1"], ["EXPIRE", "no", "1"], ["PING"]):
            c.cmd(*a)
        check("only changes are logged", os.path.getsize(aof) == size)
        c.cmd("EXPIRE", "a", "100")
        data = open(aof, "rb").read()
        check("times are absolute", b"PEXPIREAT" in data and b"PXAT" in data and b"EXPIRE\r\n" not in data and b"$2\r\nPX\r\n" not in data)
        before = dump(PORT, ["a", "b", "z"])
        s.kill()
        s = Server(BINARY, PORT, aof)
        after = dump(PORT, ["a", "b", "z"])
        check("replay after expiry", before == after, (before, after))
        s.kill()


def every_cut():
    steps = [[b"SET", b"a", b"1"], [b"RPUSH", b"l", b"x", b"y\r\n$1"], [b"LPOP", b"l"], [b"DEL", b"a"]]
    with tempfile.TemporaryDirectory() as d:
        s = Server(BINARY, PORT, d + "/a.aof")
        c = Conn(PORT)
        states = [dump(PORT, ["a", "l"])]
        for st in steps:
            c.send(encode(st))
            c.reply()
            states.append(dump(PORT, ["a", "l"]))
        s.kill()
        data = open(d + "/a.aof", "rb").read()
    ends = commands(data)
    bad = torn(BINARY, PORT, data, range(len(data) + 1), ["a", "l"], lambda cut: states[sum(e <= cut for e in ends)])
    check("file cut at every byte", not bad, bad)


def order_of_calls():
    """The write to the file, and its sync, come before the replies."""
    with tempfile.TemporaryDirectory() as d:
        for fsync in ("always", "everysec", "no"):
            env = {**os.environ, "BIND": "127.0.0.1:%d" % PORT, "AOF": d + "/" + fsync, "FSYNC": fsync}
            p = subprocess.Popen(["strace", "-qq", "-e", "trace=write,sendto,fdatasync,clone,clone3", "-o", d + "/trace", BINARY], env=env, stdout=subprocess.PIPE)
            check("prints ready", p.stdout.readline() == b"ready\n")
            c = Conn(PORT)
            c.send(encode([b"SET", b"a", b"1"]) * 5)
            for _ in range(5):
                c.reply()
            time.sleep(1.4)
            pid = int(subprocess.check_output(["pgrep", "-P", str(p.pid)]))
            os.kill(pid, 9)
            p.wait()
            names = [l.split("(")[0] for l in open(d + "/trace") if "(" in l and "ready" not in l]
            want = {"always": ["write", "fdatasync", "sendto"], "everysec": ["write", "sendto", "fdatasync"], "no": ["write", "sendto"]}[fsync]
            check("calls with " + fsync, names == want, names)


edges()
expiry_and_replay()
every_cut()
for seed in range(6):
    fuzz(seed, ("always", "everysec", "no")[seed % 3])
order_of_calls()
print("%d/%d passed" % (total - failed, total))
sys.exit(failed > 0)
