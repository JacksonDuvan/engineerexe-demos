"""Extra end-to-end checks. Usage: python3 edge.py BINARY [PORT]. Uses the kit's client."""
import os, random, signal, socket, subprocess, sys, tempfile, threading, time
sys.path.insert(0, os.path.expanduser("~/battle/kit"))
from resp import Conn, encode
from persistence import Server, wait_port

BINARY, PORT = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 7012
failed = total = 0


def check(name, got, want):
    global failed, total
    total += 1
    if got != want:
        failed += 1
        print("FAIL", name, "\n   want %r\n   got  %r" % (want if len(repr(want)) < 400 else "...", got if len(repr(got)) < 400 else "..."))


def raw(data, half_close=True):
    s = socket.create_connection(("127.0.0.1", PORT), timeout=5)
    s.sendall(data)
    if half_close:
        s.shutdown(socket.SHUT_WR)
    out = b""
    try:
        while True:
            b = s.recv(65536)
            if not b:
                return out
            out += b
    except (ConnectionResetError, TimeoutError) as e:
        return out + b"!!" + type(e).__name__.encode()


MAX, MIN = 2**63 - 1, -(2**63)
NOTINT = b"-ERR value is not an integer or out of range\r\n"
WRONG = b"-WRONGTYPE Operation against a key holding the wrong kind of value\r\n"
SYNTAX = b"-ERR syntax error\r\n"
arity = lambda n: b"-ERR wrong number of arguments for '%s' command\r\n" % n
expiry = lambda n: b"-ERR invalid expire time in '%s' command\r\n" % n


def replies():
    c = Conn(PORT)
    x = c.cmd
    x("FLUSHALL")
    for args, want in [
        (["ping"], b"+PONG\r\n"), (["PING", ""], b"$0\r\n\r\n"), (["ping", "a", "b"], arity(b"ping")),
        (["GeT"], arity(b"get")), (["dbsize", "x"], arity(b"dbsize")), (["LPOP", "a", "1", "2"], arity(b"lpop")),
        (["FLUSHALL", "x"], SYNTAX), (["expire", "a"], arity(b"expire")), (["expire", "a", "1", "foo"], b"-ERR Unsupported option foo\r\n"),
        (["FOO"], b"-ERR unknown command 'FOO', with args beginning with: \r\n"),
        (["FO\r\nO", "a\nb", "c\0d"], b"-ERR unknown command 'FO  O', with args beginning with: 'a b' 'c' \r\n"),
        (["X" * 200, "y" * 100, "z" * 100, "w"], b"-ERR unknown command '" + b"X" * 128 + b"', with args beginning with: '" + b"y" * 100 + b"' '" + b"z" * 25 + b"' \r\n"),
        ([""], b"-ERR unknown command '', with args beginning with: \r\n"),
        (["SET", "k", "v", "EX", "10", "EX", "20"], b"+OK\r\n"), (["TTL", "k"], b":20\r\n"),
        (["SET", "k", "v", "EX", "10", "PX", "20"], SYNTAX), (["SET", "k", "v", "PXAT", "abc", "foo"], SYNTAX),
        (["SET", "k", "v", "NX", "NX"], b"$-1\r\n"), (["SET", "k", "v", "KEEPTTL"], SYNTAX), (["SET", "k", "v", "EX"], SYNTAX),
        (["SET", "k", "v", "EX", MAX // 1000], expiry(b"set")), (["SET", "k", "v", "EX", MAX // 1000 + 1], expiry(b"set")),
        (["SET", "k", "v", "PX", MAX], expiry(b"set")), (["SET", "k", "v", "PX", "-1", "NX"], expiry(b"set")), (["SET", "k", "v", "PXAT", MAX], b"+OK\r\n"),
        (["SET", "k", "v", "EX", "NX"], NOTINT), (["SET", "k", "v", "PXAT", "1"], b"+OK\r\n"), (["GET", "k"], b"$-1\r\n"), (["TTL", "k"], b":-2\r\n"),
        (["SET", "n", MAX], b"+OK\r\n"), (["INCRBY", "n", 0], b":%d\r\n" % MAX), (["INCRBY", "n", MIN], b":-1\r\n"),
        (["INCRBY", "n", MIN], b"-ERR increment or decrement would overflow\r\n"), (["INCRBY", "n", MAX + 1], NOTINT),
        (["INCRBY", "n", "+1"], NOTINT), (["INCRBY", "n", " 1"], NOTINT), (["INCRBY", "n", "01"], NOTINT), (["INCRBY", "n", "-0"], NOTINT), (["INCRBY", "n", ""], NOTINT), (["INCRBY", "n", "-"], NOTINT),
        (["SET", "n", "0012"], b"+OK\r\n"), (["INCR", "n"], NOTINT), (["SET", "n", ""], b"+OK\r\n"), (["INCR", "n"], NOTINT), (["GET", "n"], b"$0\r\n\r\n"),
        (["RPUSH", "l", "a", "b", "c", "d"], b":4\r\n"), (["INCRBY", "l", "x"], NOTINT), (["INCRBY", "l", "1"], WRONG), (["GET", "l"], WRONG), (["LPUSH", "n", "a"], WRONG), (["LLEN", "n"], WRONG), (["LPOP", "n"], WRONG), (["LPOP", "n", "0"], WRONG),
        (["LRANGE", "l", "x", "1"], NOTINT), (["LRANGE", "nope", "x", "1"], NOTINT), (["LRANGE", "nope", 0, 1], b"*0\r\n"), (["LRANGE", "n", 0, 1], WRONG),
        (["LRANGE", "l", -3, -2], b"*2\r\n$1\r\nb\r\n$1\r\nc\r\n"), (["LRANGE", "l", MIN, 0], b"*1\r\n$1\r\na\r\n"), (["LRANGE", "l", 3, MAX], b"*1\r\n$1\r\nd\r\n"), (["LRANGE", "l", 4, 9], b"*0\r\n"), (["LRANGE", "l", 2, 1], b"*0\r\n"), (["LRANGE", "l", 0, -9], b"*0\r\n"), (["LRANGE", "l", MAX, MIN], b"*0\r\n"),
        (["LPOP", "l", "0"], b"*0\r\n"), (["LPOP", "nope", "0"], b"*-1\r\n"), (["LPOP", "nope"], b"$-1\r\n"), (["RPOP", "l", "-1"], b"-ERR value is out of range, must be positive\r\n"), (["RPOP", "l", "x"], b"-ERR value is out of range, must be positive\r\n"),
        (["LPUSH", "l", "1", "2"], b":6\r\n"), (["RPOP", "l", "2"], b"*2\r\n$1\r\nd\r\n$1\r\nc\r\n"), (["LPOP", "l", MAX], b"*4\r\n$1\r\n2\r\n$1\r\n1\r\n$1\r\na\r\n$1\r\nb\r\n"), (["EXISTS", "l"], b":0\r\n"), (["DBSIZE"], b":1\r\n"),
        (["DEL", "n", "n", "zz"], b":1\r\n"), (["SET", "e", "1"], b"+OK\r\n"), (["EXISTS", "e", "e", "q"], b":2\r\n"), (["TTL", "e"], b":-1\r\n"), (["PERSIST", "e"], b":0\r\n"),
        (["EXPIRE", "e", MAX], expiry(b"expire")), (["EXPIRE", "e", MAX // 1000], expiry(b"expire")), (["EXPIRE", "nope", "x"], NOTINT), (["EXPIRE", "nope", MAX], expiry(b"expire")), (["PEXPIREAT", "e", MAX], b":1\r\n"),
        (["INCR", "e"], b":2\r\n"), (["PERSIST", "e"], b":1\r\n"), (["EXPIRE", "e", "100"], b":1\r\n"), (["INCR", "e"], b":3\r\n"), (["TTL", "e"], b":100\r\n"), (["SET", "e", "5"], b"+OK\r\n"), (["TTL", "e"], b":-1\r\n"),
        (["EXPIRE", "e", "-1"], b":1\r\n"), (["EXISTS", "e"], b":0\r\n"), (["EXPIRE", "e", MIN], expiry(b"expire")), (["SET", "e", "x", "XX"], b"$-1\r\n"),
        ([b"set", b"\0\xff\r\n", b"\r\n\0"], b"+OK\r\n"), (["GET", b"\0\xff\r\n"], b"$3\r\n\r\n\0\r\n"),
    ]:
        check(args, x(*args), want)
    x("SET", "p", "1", "PX", "60")
    x("RPUSH", "pl", "1")
    x("EXPIRE", "pl", "1")
    time.sleep(0.08)
    check("expired incr", x("INCR", "p"), b":1\r\n")
    check("expired incr has no ttl", x("TTL", "p"), b":-1\r\n")
    c.close()


def protocol():
    perr = lambda m: b"-ERR Protocol error: " + m + b"\r\n"
    ping = b"*1\r\n$4\r\nPING\r\n"
    for data, want in [
        (b"*1\r\n$abc\r\n", perr(b"invalid bulk length")), (b"*1\r\n$-1\r\n", perr(b"invalid bulk length")), (b"*1\r\n$536870913\r\n", perr(b"invalid bulk length")),
        (b"*x\r\n", perr(b"invalid multibulk length")), (b"*2147483648\r\n", perr(b"invalid multibulk length")), (b"*1\r\n:3\r\n", perr(b"expected '$', got ':'")),
        (ping + b"*1\r\n%4\r\n" + ping, b"+PONG\r\n" + perr(b"expected '$', got '%'")),
        (b"*0\r\n*-1\r\n" + ping, b"+PONG\r\n"), (ping * 3 + ping[:9], b"+PONG\r\n" * 3),
        (b"*" + b"1" * 70000, perr(b"too big mbulk count string")), (b"*1\r\n$" + b"1" * 70000, perr(b"too big bulk count string")),
        (b"*2147483647\r\n$1\r\na\r\n", b""),
    ]:
        check(data[:60], raw(data), want)
    s = socket.create_connection(("127.0.0.1", PORT), timeout=5)
    s.sendall(b"*1\r\n$zz\r\n")
    check("closes after bad RESP", s.recv(1000) + s.recv(1000), perr(b"invalid bulk length"))


def big():
    c = Conn(PORT, timeout=60)
    v = os.urandom(1 << 20) * 63
    t = time.time()
    check("63 MiB set", c.cmd("SET", "big", v), b"+OK\r\n")
    check("63 MiB get", c.cmd("GET", "big"), b"$%d\r\n" % len(v) + v + b"\r\n")
    t1 = time.time()
    many = [b"RPUSH", b"many"] + [b"%d" % i for i in range(4000000)]
    check("4M arguments", c.cmd(*many), b":4000000\r\n")
    t2 = time.time()
    got = c.cmd("LRANGE", "many", -2, -1)
    check("4M arguments kept", got, b"*2\r\n$7\r\n3999998\r\n$7\r\n3999999\r\n")
    print("big set+get %.2fs, 4M rpush %.2fs" % (t1 - t, t2 - t1))
    c.cmd("FLUSHALL")
    # A client that sends everything before it reads anything.
    c.cmd("SET", "m", b"x" * 100000)
    n = 2000
    c.send(encode([b"GET", b"m"]) * n)
    one = b"$100000\r\n" + b"x" * 100000 + b"\r\n"
    check("unread pipeline", c.f.read(len(one) * n) == one * n, True)
    # Half-closed client still gets everything.
    s = socket.create_connection(("127.0.0.1", PORT), timeout=20)
    s.sendall(encode([b"GET", b"m"]) * 300)
    s.shutdown(socket.SHUT_WR)
    time.sleep(0.2)
    got = b""
    while True:
        b = s.recv(1 << 20)
        if not b:
            break
        got += b
    check("half-close", got == one * 300, True)
    c.close()


def many_clients(pid):
    conns = [Conn(PORT) for _ in range(1000)]
    for i, c in enumerate(conns):
        c.send(encode([b"INCR", b"cc"]))
    check("1000 clients", sorted(int(c.reply()[1:]) for c in conns), list(range(1, 1001)))
    for c in conns:
        c.close()
    # Rude clients: partial commands, resets, unread replies.
    for i in range(500):
        s = socket.create_connection(("127.0.0.1", PORT))
        s.sendall(random.choice([b"*3\r\n$3\r\nSE", encode([b"GET", b"m"]) * 50, encode([b"INCR", b"rude"]), b"*"]))
        if i % 2:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, b"\1\0\0\0\0\0\0\0")
        s.close()
    time.sleep(0.3)
    check("alive after rude clients", Conn(PORT).cmd("PING"), b"+PONG\r\n")
    time.sleep(0.1)
    fds = len(os.listdir("/proc/%d/fd" % pid))
    check("descriptors released (%d)" % fds, fds < 12, True)
    check("one thread", len(os.listdir("/proc/%d/task" % pid)), 1)
    stat = lambda: sum(map(int, open("/proc/%d/stat" % pid).read().split()[13:15]))
    a = stat(); time.sleep(1); check("idle uses no CPU", stat() - a <= 1, True)


def persistence():
    for fsync in ("always", "everysec", "no"):
        with tempfile.TemporaryDirectory() as d:
            aof = d + "/a.aof"
            s = Server(BINARY, PORT, aof, fsync)
            c = Conn(PORT)
            for a in [["SET", "gone", "1", "PX", "50"], ["SET", "kept", "5", "PX", "150"], ["PERSIST", "kept"], ["SET", "c", "5", "PX", "50"],
                      ["RPUSH", "l", "a", "b"], ["LPOP", "l", "2"], ["RPUSH", "l", "z"], ["SET", "nx", "1", "NX", "EX", "100"], ["GET", "nx"], ["SET", "nx", "2", "NX"], ["EXPIRE", "l", "100"], ["DEL", "zz"]]:
                c.cmd(*a)
            time.sleep(0.2)
            c.cmd("INCR", "c")
            c.cmd("GET", "gone")
            size = os.path.getsize(aof)
            for a in [["GET", "nx"], ["LRANGE", "l", 0, -1], ["DEL", "zz"], ["PERSIST", "c"], ["LPOP", "l", "0"], ["EXPIRE", "zz", "1"], ["INCR", "l"], ["PING"]]:
                c.cmd(*a)
            check("reads are not logged", os.path.getsize(aof), size)
            keys = ["gone", "kept", "c", "l", "nx", "zz"]
            state = lambda c: [(c.cmd("GET", k), c.cmd("LRANGE", k, 0, -1), c.cmd("TTL", k)) for k in keys]
            before = state(c)
            s.kill()
            data = open(aof, "rb").read()
            s = Server(BINARY, PORT, aof, fsync)
            check("same state after restart, " + fsync, state(Conn(PORT)), before)
            s.kill()
            check("restart leaves the file alone", open(aof, "rb").read(), data)
    print(data)


s = Server(BINARY, PORT)
replies(); protocol(); big(); many_clients(s.p.pid)
s.kill()
persistence()
print("%d/%d passed" % (total - failed, total))
sys.exit(failed > 0)
