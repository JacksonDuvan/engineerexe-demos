"""Minimal RESP client used by the tests and the judge. Replies are compared as raw bytes."""
import socket, time


def encode(args):
    return b"*%d\r\n" % len(args) + b"".join(b"$%d\r\n%s\r\n" % (len(a), a) for a in args)


class Conn:
    def __init__(self, port, timeout=5):
        self.s = socket.create_connection(("127.0.0.1", port), timeout=timeout)
        self.s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.f = self.s.makefile("rb")

    def send(self, data):
        self.s.sendall(data)

    def reply(self):
        line = self.f.readline()
        if not line:
            raise EOFError("connection closed")
        kind, rest = line[:1], line[1:-2]
        if kind == b"$" and rest != b"-1":
            line += self.f.read(int(rest) + 2)
        elif kind == b"*" and rest != b"-1":
            line += b"".join(self.reply() for _ in range(int(rest)))
        return line

    def cmd(self, *args):
        self.send(encode([a if isinstance(a, bytes) else str(a).encode() for a in args]))
        return self.reply()

    def close(self):
        self.f.close()
        self.s.close()


def run_case(port, case):
    """Runs one case on an empty database and returns the raw replies."""
    c = Conn(port)
    c.cmd("FLUSHALL")
    out, mode = [], case.get("mode", "normal")
    try:
        if mode == "pipeline":
            cmds = [s for s in case["steps"]]
            c.send(b"".join(encode(s) for s in cmds))
            for _ in cmds:
                out.append(c.reply())
        else:
            for step in case["steps"]:
                if step[0] == b"@sleep":
                    time.sleep(int(step[1]) / 1000)
                    continue
                data = encode(step)
                if mode == "split":
                    for i in range(len(data)):
                        c.send(data[i:i + 1])
                        if i % 7 == 0:
                            time.sleep(0.0003)
                else:
                    c.send(data)
                out.append(c.reply())
    except (EOFError, OSError, ValueError) as e:
        out.append(b"!! " + repr(e).encode())
    c.close()
    return out


def same(step, a, b):
    if a == b:
        return True
    if step[0].upper() == b"TTL" and a[:1] == b[:1] == b":":  # a second may pass between the two runs
        x, y = int(a[1:]), int(b[1:])
        slack = 30 * 86400 if x > 10**9 else 1  # recorded replies to an absolute date (PXAT 2100) shrink as days go by
        return x > 0 and y > 0 and abs(x - y) <= slack
    return False


def differences(case, want, got):
    steps = [s for s in case["steps"] if s[0] != b"@sleep"]
    bad = [(s, w, g) for s, w, g in zip(steps, want, got) if not same(s, w, g)]
    if len(want) != len(got):
        bad.append((steps[min(len(got), len(steps)) - 1], b"%d replies" % len(want), b"%d replies" % len(got)))
    return bad
