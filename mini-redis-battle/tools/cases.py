"""Builds the test cases: a visible set for the agents and a hidden set for the judge, with different seeds and edge cases."""
import random

B = lambda *a: [x if isinstance(x, bytes) else str(x).encode() for x in a]
BIG = 9223372036854775807


def fixed(name, *steps, mode="normal"):
    return {"name": name, "mode": mode, "steps": [B(*s) for s in steps]}


def visible_fixed():
    return [
        fixed("ping", ("PING",), ("ping", "hi"), ("PING", "a", "b")),
        fixed("set-get", ("SET", "k", "v"), ("GET", "k"), ("GET", "nope"), ("SET", "k"), ("GET",)),
        fixed("set-nx-xx", ("SET", "k", "1", "NX"), ("SET", "k", "2", "NX"), ("SET", "k", "3", "XX"), ("SET", "z", "3", "xx"), ("GET", "k")),
        fixed("set-syntax", ("SET", "k", "v", "EX"), ("SET", "k", "v", "FOO"), ("SET", "k", "v", "NX", "XX"), ("SET", "k", "v", "EX", "abc"), ("SET", "k", "v", "EX", "0")),
        fixed("incr", ("INCR", "n"), ("INCRBY", "n", "41"), ("INCRBY", "n", "-50"), ("SET", "s", "abc"), ("INCR", "s"), ("INCRBY", "n", "1.5")),
        fixed("incr-overflow", ("SET", "n", BIG), ("INCR", "n"), ("GET", "n")),
        fixed("wrong-type", ("RPUSH", "l", "a"), ("GET", "l"), ("INCR", "l"), ("SET", "s", "x"), ("LPUSH", "s", "a"), ("LRANGE", "s", "0", "-1"), ("LLEN", "s")),
        fixed("lists", ("RPUSH", "l", "a", "b", "c"), ("LPUSH", "l", "x", "y"), ("LRANGE", "l", "0", "-1"), ("LPOP", "l"), ("RPOP", "l", "2"), ("LLEN", "l"), ("LPOP", "l", "9"), ("LPOP", "l"), ("EXISTS", "l")),
        fixed("expire", ("SET", "k", "v", "PX", "150"), ("TTL", "k"), ("GET", "k"), ("@sleep", "250"), ("GET", "k"), ("TTL", "k"), ("EXISTS", "k")),
        fixed("ttl", ("SET", "k", "v"), ("TTL", "k"), ("EXPIRE", "k", "100"), ("TTL", "k"), ("PERSIST", "k"), ("PERSIST", "k"), ("TTL", "k"), ("TTL", "no"), ("EXPIRE", "no", "5")),
        fixed("unknown", ("FOO",), ("foo", "bar", "baz")),
        fixed("del-exists", ("SET", "a", "1"), ("SET", "b", "2"), ("EXISTS", "a", "a", "c"), ("DEL", "a", "b", "c", "a"), ("DBSIZE",)),
        fixed("binary", ("SET", b"\x00\r\n\xff", b"a\r\n$3\r\n\x00b"), ("GET", b"\x00\r\n\xff")),
        fixed("split", ("SET", "k", "hello world"), ("GET", "k"), ("RPUSH", "l", "1", "2"), ("LRANGE", "l", "0", "-1"), mode="split"),
        fixed("pipeline", *[("INCR", "n")] * 500, ("GET", "n"), mode="pipeline"),
    ]


def hidden_fixed():
    return [
        fixed("incr-min", ("SET", "n", -BIG - 1), ("INCRBY", "n", "-1"), ("INCRBY", "n", BIG), ("INCRBY", "n", -BIG - 1), ("GET", "n")),
        fixed("incr-forms", *[s for v in ("+5", " 5", "5 ", "05", "-0", "", "0x1", "99999999999999999999", "-", "1e3") for s in (("SET", "n", v), ("INCR", "n"), ("INCRBY", "m", v))]),
        fixed("incr-keeps-ttl", ("SET", "n", "5", "EX", "100"), ("INCR", "n"), ("TTL", "n"), ("SET", "n", "1"), ("TTL", "n")),
        fixed("incr-overflow-keeps", ("SET", "n", BIG - 1), ("INCR", "n"), ("INCR", "n"), ("INCRBY", "n", "5"), ("GET", "n")),
        fixed("lrange-edges", ("RPUSH", "l", *"abcdef"), *[("LRANGE", "l", a, b) for a, b in ((0, 0), (-3, -1), (-100, 100), (4, 2), (6, 9), (5, 5), (-1, -3), (0, -7), (-BIG - 1, BIG), (BIG, BIG))], ("LRANGE", "l", "a", "1"), ("LRANGE", "no", "0", "-1"), ("LRANGE", "l", "0")),
        fixed("pop-count", ("RPUSH", "l", *"abcdef"), ("LPOP", "l", "0"), ("RPOP", "l", "2"), ("LPOP", "l", "-1"), ("LPOP", "l", "x"), ("LPOP", "no", "0"), ("LPOP", "no", "3"), ("RPOP", "no"), ("LPOP", "l", "1", "2"), ("LPOP", "l", BIG), ("LLEN", "l"), ("LPOP", "l", "99999999999999999999")),
        fixed("pop-wrong-type", ("SET", "s", "x"), ("LPOP", "s"), ("LPOP", "s", "0"), ("RPOP", "s", "2"), ("LPOP", "s", "-1")),
        fixed("expire-edges", ("SET", "k", "v"), ("EXPIRE", "k", "0"), ("EXISTS", "k"), ("SET", "k", "v"), ("EXPIRE", "k", "-5"), ("GET", "k"), ("SET", "k", "v"), ("EXPIRE", "k", BIG), ("EXPIRE", "k", "9223372036854775"), ("EXPIRE", "k", "x"), ("GET", "k"), ("TTL", "k")),
        fixed("set-expire-edges", *[("SET", "k", "v", o, v) for o in ("EX", "PX", "PXAT") for v in ("-1", "0", BIG, "9223372036854775807000", "", "1.0")], ("EXISTS", "k")),
        fixed("set-past", ("SET", "k", "v"), ("SET", "k", "w", "PXAT", "1000"), ("GET", "k"), ("EXISTS", "k"), ("PEXPIREAT", "k", "1000"), ("SET", "k", "v"), ("PEXPIREAT", "k", "1000"), ("EXISTS", "k"), ("PEXPIREAT", "k", "abc")),
        fixed("set-options", ("SET", "k", "v", "EX", "100", "NX"), ("TTL", "k"), ("SET", "k", "v", "nx", "px", "100000"), ("SET", "k", "w", "XX", "EX", "50"), ("TTL", "k"), ("SET", "k", "v", "EX", "10", "PX", "10"), ("SET", "k", "v", "EX", "10", "EX", "20"), ("GET", "k")),
        fixed("nx-over-expired", ("SET", "k", "v", "PX", "80"), ("SET", "k", "w", "NX"), ("@sleep", "160"), ("SET", "k", "w", "XX"), ("SET", "k", "w", "NX"), ("GET", "k"), ("TTL", "k")),
        fixed("incr-over-expired", ("SET", "n", "41", "PX", "80"), ("INCR", "n"), ("@sleep", "160"), ("INCR", "n"), ("TTL", "n"), ("RPUSH", "l", "a"), ("PEXPIREAT", "l", "1"), ("RPUSH", "l", "b"), ("LLEN", "l")),
        fixed("set-over-list", ("RPUSH", "l", "a", "b"), ("SET", "l", "v", "NX"), ("SET", "l", "v"), ("GET", "l"), ("LLEN", "l")),
        fixed("del-dup", ("RPUSH", "l", "a"), ("DEL", "l", "l"), ("EXISTS",), ("DEL",), ("DBSIZE", "x"), ("DBSIZE",)),
        fixed("arity", *[(c,) for c in ("SET", "INCR", "INCRBY", "EXPIRE", "PEXPIREAT", "TTL", "PERSIST", "LPUSH", "RPUSH", "LPOP", "RPOP", "LRANGE", "LLEN")], ("lpush", "k"), ("Get", "a", "b"), ("INCRBY", "a"), ("ttl", "a", "b")),
        fixed("unknown-args", ("NOPE", "a" * 200, "b"), ("no\r\npe", "x\r\ny"), ("X" * 200, "1"), ("nope", *["arg%d" % i for i in range(40)]), ("", "a")),
        fixed("empty-strings", ("SET", "", ""), ("GET", ""), ("RPUSH", "l", "", ""), ("LRANGE", "l", "0", "-1"), ("PING", ""), ("INCR", "")),
        fixed("binary-all", ("SET", bytes(range(256)), bytes(range(256)) * 4), ("GET", bytes(range(256))), ("RPUSH", "l", bytes(range(256))), ("LPOP", "l")),
        fixed("big-value", ("SET", "k", b"x\r\n" * 700000), ("GET", "k"), ("RPUSH", "l", b"y" * 1000000, b"z" * 1000000), ("LRANGE", "l", "0", "-1")),
        fixed("many-args", ("RPUSH", "l", *range(5000)), ("LRANGE", "l", "0", "-1"), ("DEL", *range(5000), "l")),
        fixed("pipeline-errors", *[("SET", "s", "x"), ("INCR", "s"), ("LPUSH", "s", "1"), ("NOPE",), ("GET", "s"), ("SET", "s")] * 60, mode="pipeline"),
        fixed("pipeline-big-replies", ("SET", "k", b"q" * 200000), *[("GET", "k")] * 100, mode="pipeline"),
        fixed("split-binary", ("SET", b"\r\n\r\n", b"\r\n$5\r\n"), ("GET", b"\r\n\r\n"), ("NOPE", "a"), ("INCR", b"\r\n\r\n"), mode="split"),
        fixed("persist-list", ("RPUSH", "l", "a", "b"), ("EXPIRE", "l", "100"), ("LPOP", "l"), ("TTL", "l"), ("LPOP", "l"), ("RPUSH", "l", "z"), ("TTL", "l"), ("PERSIST", "l")),
        fixed("flushall", ("SET", "a", "1"), ("RPUSH", "b", "1"), ("FLUSHALL",), ("DBSIZE",), ("GET", "a"), ("FLUSHALL", "x")),
    ]


def random_steps(r, n):
    """A random but valid mix. No expiry shorter than the test, so that both servers see the same."""
    keys = ["k%d" % i for i in range(6)]
    val = lambda: r.choice(["", "a", "42", "-7", "hello", str(BIG), str(-BIG - 1), "x" * r.randint(1, 300), str(r.randint(-10**6, 10**6))])
    num = lambda: str(r.choice([0, 1, -1, 2, 5, -3, 100, BIG, -BIG - 1, r.randint(-20, 20)]))
    out = []
    for _ in range(n):
        k = r.choice(keys)
        c = r.choice("SET SET SETO GET GET DEL EXISTS INCR INCR INCRBY EXPIRE PEXPIREAT TTL PERSIST LPUSH RPUSH RPUSH LPOP RPOP LPOPC LRANGE LRANGE LLEN DBSIZE".split())
        if c == "SET": s = ("SET", k, val())
        elif c == "SETO":
            s = ["SET", k, val()] + r.choice([["NX"], ["XX"], []]) + r.choice([["EX", r.randint(1000, 9000)], ["PX", r.randint(10**6, 10**7)], ["PXAT", 4102444800000], []])
        elif c == "DEL" or c == "EXISTS": s = [c] + [r.choice(keys) for _ in range(r.randint(1, 3))]
        elif c == "INCRBY": s = (c, k, num())
        elif c == "EXPIRE": s = (c, k, r.choice([0, -1, 5000, 100000]))
        elif c == "PEXPIREAT": s = (c, k, r.choice([1, 4102444800000]))
        elif c in ("LPUSH", "RPUSH"): s = [c, k] + [val() for _ in range(r.randint(1, 4))]
        elif c == "LPOPC": s = (r.choice(["LPOP", "RPOP"]), k, r.randint(0, 5))
        elif c == "LRANGE": s = (c, k, num(), num())
        elif c == "DBSIZE": s = (c,)
        else: s = (c, k)
        name = str(s[0])
        s = (r.choice([name, name, name.lower(), name.title()]), *s[1:])
        out.append(B(*s))
    return out


def random_cases(seed, count, length):
    r = random.Random(seed)
    return [{"name": "random-%d-%d" % (seed, i), "mode": r.choice(["normal", "pipeline"]), "steps": random_steps(r, length)} for i in range(count)]


def visible():
    return visible_fixed() + random_cases(1, 25, 40)


def hidden():
    return hidden_fixed() + random_cases(20270107, 474, 60)
