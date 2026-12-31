"""End-to-end edge cases over real sockets. Usage: python3 edge.py BINARY PORT"""
import atexit, os, resource, signal, socket, struct, subprocess, sys, tempfile, time

BINARY, PORT = sys.argv[1], int(sys.argv[2])
_, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
resource.setrlimit(resource.RLIMIT_NOFILE, (min(hard, 4096), hard))


def encode(*args):
    args = [a if isinstance(a, bytes) else str(a).encode() for a in args]
    return b"*%d\r\n" % len(args) + b"".join(b"$%d\r\n%s\r\n" % (len(a), a) for a in args)


def start(aof="", fsync="everysec"):
    env = {**os.environ, "BIND": "127.0.0.1:%d" % PORT, "AOF": aof, "FSYNC": fsync}
    p = subprocess.Popen([BINARY], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    atexit.register(p.kill)
    line = p.stdout.readline()
    assert line == b"ready\n", (line, p.stderr.read())
    return p


def stop(p):
    assert p.poll() is None, "the server died"
    p.send_signal(signal.SIGKILL)
    p.wait()


def connect():
    s = socket.create_connection(("127.0.0.1", PORT), timeout=30)
    s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    return s


def read_exactly(s, n):
    parts = []
    while n:
        part = s.recv(min(n, 1 << 20))
        assert part, "closed early"
        parts.append(part)
        n -= len(part)
    return b"".join(parts)


def expect(s, data, want):
    s.sendall(data)
    got = read_exactly(s, len(want))
    assert got == want, (got[:100], want[:100])


def read_to_end(s):
    out = b""
    while part := s.recv(65536):
        out += part
    return out


def cpu(p):
    fields = open("/proc/%d/stat" % p.pid).read().split()
    return int(fields[13]) + int(fields[14])


def huge_value():
    s, v = connect(), os.urandom(1 << 20) * 63
    t = time.time()
    expect(s, encode("SET", "big", v), b"+OK\r\n")
    expect(s, encode("GET", "big"), b"$%d\r\n%s\r\n" % (len(v), v))
    print("   63 MiB SET+GET %.2f s" % (time.time() - t))


def many_args():
    s, n = connect(), 4_000_000
    t = time.time()
    expect(s, encode("RPUSH", "many", *[b"abcde"] * n), b":%d\r\n" % n)
    print("   RPUSH with 4M items %.2f s" % (time.time() - t))
    expect(s, encode("LRANGE", "many", -2, -1), b"*2\r\n$5\r\nabcde\r\n$5\r\nabcde\r\n")
    expect(s, encode("DEL", "many"), b":1\r\n")


def slow_reader():
    s, v = connect(), b"x" * 1000
    expect(s, encode("SET", "v", v), b"+OK\r\n")
    n = 60_000  # The client sends everything before it reads anything, and other clients are served meanwhile.
    s.sendall(encode("GET", "v") * n)
    expect(connect(), encode("PING"), b"+PONG\r\n")
    assert read_exactly(s, n * 1009) == (b"$1000\r\n" + v + b"\r\n") * n


def malformed():
    for bad, message in [
        (b"*1\r\n$x\r\n", b"invalid bulk length"),
        (b"*1\r\n+PING\r\n", b"expected '$', got '+'"),
        (b"*abc\r\n", b"invalid multibulk length"),
        (b"*1\r\n$4\r\nPINGPING", b"expected CRLF"),
        (b"GET k\r\n", b"expected '*', got 'G'"),
    ]:
        s = connect()
        s.sendall(encode("PING") + bad)
        assert read_to_end(s) == b"+PONG\r\n-ERR Protocol error: " + message + b"\r\n", bad


def half_close():
    s = connect()
    s.sendall(encode("GET", "v") * 20_000)
    s.shutdown(socket.SHUT_WR)
    assert len(read_to_end(s)) == 20_000 * 1009


def rude_clients():
    for i in range(300):
        s = connect()
        s.sendall([encode("GET", "big"), encode("SET", "a", "b")[:-3], b"*", b""][i % 4])
        if i % 2:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        s.close()
    expect(connect(), encode("PING"), b"+PONG\r\n")


def thousand_connections():
    conns = [connect() for _ in range(1500)]
    for _ in range(3):
        for c in conns:
            c.sendall(encode("INCR", "shared"))
        for c in conns:
            assert c.recv(100).startswith(b":")
    expect(conns[0], encode("GET", "shared"), b"$4\r\n4500\r\n")
    for c in conns:
        c.close()


def idle(p):
    time.sleep(1.2)
    fds = len(os.listdir("/proc/%d/fd" % p.pid))
    assert fds < 10, "%d descriptors left open" % fds
    before = cpu(p)
    time.sleep(1)
    assert cpu(p) - before <= 1, "busy while idle"


def persistence(fsync):
    with tempfile.TemporaryDirectory() as d:
        aof = d + "/a.aof"
        p = start(aof, fsync)
        s = connect()
        now = int(time.time() * 1000)
        expect(s, encode("SET", "n", 5, "PX", 300) + encode("INCR", "n") + encode("RPUSH", "l", "a", "b"), b"+OK\r\n:6\r\n:2\r\n")
        expect(s, encode("SET", "t", 1, "PXAT", now + 10**6) + encode("INCR", "t"), b"+OK\r\n:2\r\n")
        size = os.path.getsize(aof)
        expect(s, encode("GET", "t") + encode("EXISTS", "l") + encode("LPOP", "none"), b"$1\r\n2\r\n:1\r\n$-1\r\n")
        assert os.path.getsize(aof) == size, "reads were logged"
        stop(p)
        time.sleep(0.4)
        p = start(aof, fsync)
        s = connect()
        expect(s, encode("GET", "n") + encode("GET", "t") + encode("LLEN", "l"), b"$-1\r\n$1\r\n2\r\n:2\r\n")
        expect(s, encode("TTL", "t"), b":1000\r\n")
        stop(p)
        open(aof, "ab").write(b"*x\r\n")
        broken = subprocess.run([BINARY], env={**os.environ, "BIND": "127.0.0.1:%d" % PORT, "AOF": aof}, capture_output=True)
        assert broken.returncode == 1 and b"cannot replay" in broken.stderr, broken


p = start()
for test in [huge_value, many_args, slow_reader, malformed, half_close, rude_clients, thousand_connections]:
    test()
    print("ok", test.__name__)
idle(p)
print("ok idle")
stop(p)
for fsync in ["always", "everysec", "no"]:
    persistence(fsync)
    print("ok persistence", fsync)
