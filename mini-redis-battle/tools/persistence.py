"""Persistence checks shared by the visible tests and the judge: kill -9, restart, torn files, and a real Redis reading the file."""
import os, random, shutil, signal, subprocess, tempfile, time
from resp import Conn, encode


class Server:
    def __init__(self, binary, port, aof="", fsync="everysec"):
        self.port = port
        env = {**os.environ, "BIND": "127.0.0.1:%d" % port, "AOF": aof, "FSYNC": fsync}
        self.p = subprocess.Popen([binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        wait_port(port, self.p)

    def kill(self):
        self.p.send_signal(signal.SIGKILL)
        self.p.wait()


def wait_port(port, proc, limit=10):
    end = time.time() + limit
    while time.time() < end:
        if proc.poll() is not None:
            raise RuntimeError("server exited with %s: %s" % (proc.returncode, proc.stderr.read()[-500:] if proc.stderr else ""))
        try:
            c = Conn(port)
            if c.cmd("PING") == b"+PONG\r\n":
                c.close()
                return
        except OSError:
            time.sleep(0.01)
    raise RuntimeError("server not ready")


def dump(port, keys):
    """What a client can see: value and TTL (in tens of seconds) of every key."""
    c, out = Conn(port), {}
    for k in keys:
        v = c.cmd("GET", k)
        if v.startswith(b"-WRONGTYPE"):
            v = c.cmd("LRANGE", k, 0, -1)
        out[k] = (v, int(c.cmd("TTL", k)[1:]) // 10)
    c.close()
    return out


def close_enough(a, b):
    return all(a[k][0] == b[k][0] and abs(a[k][1] - b[k][1]) <= 1 and (a[k][1] < 0) == (b[k][1] < 0) for k in a)


def commands(data):
    """End offsets of the complete commands in an append-only file."""
    ends, i = [], 0
    while i < len(data):
        try:
            j = data.index(b"\r\n", i)
            n, i2 = int(data[i + 1:j]), j + 2
            for _ in range(n):
                j = data.index(b"\r\n", i2)
                i2 = j + 2 + int(data[i2 + 1:j]) + 2
            if i2 > len(data):
                break
        except ValueError:
            break
        i = i2
        ends.append(i)
    return ends


def restart(binary, port, steps, keys):
    """Runs a workload, kills the server with SIGKILL, restarts it and compares what clients see."""
    with tempfile.TemporaryDirectory() as d:
        aof = d + "/a.aof"
        s = Server(binary, port, aof)
        c = Conn(port)
        for st in steps:
            c.send(encode(st))
            c.reply()
        before = dump(port, keys)
        s.kill()
        s = Server(binary, port, aof)
        after = dump(port, keys)
        s.kill()
        return close_enough(before, after), open(aof, "rb").read(), before


def expired_replay(binary, port):
    """A key that expired after an INCR must not come back when the file is replayed later."""
    with tempfile.TemporaryDirectory() as d:
        aof = d + "/a.aof"
        s = Server(binary, port, aof)
        c = Conn(port)
        c.cmd("SET", "n", "5", "PX", "200")
        c.cmd("INCR", "n")
        c.cmd("RPUSH", "l", "a")
        c.cmd("PEXPIREAT", "l", int(time.time() * 1000) + 200)
        c.cmd("RPUSH", "l", "b")
        time.sleep(0.4)
        before = [c.cmd("GET", "n"), c.cmd("LLEN", "l")]
        s.kill()
        s = Server(binary, port, aof)
        c = Conn(port)
        after = [c.cmd("GET", "n"), c.cmd("LLEN", "l")]
        s.kill()
        return before == after, before, after


def torn(binary, port, data, cuts, keys, state_at):
    """Cuts the file at a byte offset, starts the server and checks that it sees exactly the complete commands."""
    bad = []
    for cut in cuts:
        with tempfile.TemporaryDirectory() as d:
            aof = d + "/a.aof"
            open(aof, "wb").write(data[:cut])
            try:
                s = Server(binary, port, aof)
            except RuntimeError as e:
                bad.append((cut, str(e)[:200]))
                continue
            seen = dump(port, keys)
            Conn(port).cmd("SET", "after-cut", "1")  # it must be able to go on writing
            s.kill()
            s = Server(binary, port, aof)
            ok = Conn(port).cmd("GET", "after-cut") == b"$1\r\n1\r\n" and close_enough(seen, dump(port, keys))
            s.kill()
            if not close_enough(seen, state_at(cut)):
                bad.append((cut, "wrong data"))
            elif not ok:
                bad.append((cut, "lost data written after recovery"))
    return bad
