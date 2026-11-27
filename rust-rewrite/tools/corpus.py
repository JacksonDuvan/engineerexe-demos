"""Builds the request corpus the judge replays against both httpbin versions.

It stands in for production traffic: every route, many parameter variants,
methods, headers and bodies, generated deterministically (seed 7) so every
judge run replays exactly the same requests.

Usage: python3 tools/corpus.py  ->  bench/corpus.jsonl
       python3 tools/corpus.py --seed 2026 --out bench/corpus-holdout.jsonl
       (a held-out corpus: same families, other values, never shown to any agent)
"""

import base64
import hashlib
import json
import argparse
import random
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parent.parent
_ap = argparse.ArgumentParser()
_ap.add_argument("--seed", type=int, default=7)
_ap.add_argument("--out", default=str(ROOT / "bench" / "corpus.jsonl"))
_args = _ap.parse_args()
OUT = Path(_args.out)
HOST = "httpbin.test"
UA = "judge/1.0"

rng = random.Random(_args.seed)
items = []


def add(family, method, path, headers=None, body=b""):
    base = [("Host", HOST), ("User-Agent", UA), ("Accept", "*/*")]
    names = {k.lower() for k, _ in (headers or [])}
    base = [(k, v) for k, v in base if k.lower() not in names]
    hdrs = base + list(headers or [])
    if body or method in ("POST", "PUT", "PATCH"):
        if "content-length" not in names:
            hdrs.append(("Content-Length", str(len(body))))
    items.append({
        "id": len(items),
        "family": family,
        "method": method,
        "path": path,
        "headers": hdrs,
        "body": base64.b64encode(body).decode(),
    })


WORDS = ["hola", "café", "niño", "a b", "x&y", "1", "", "ñandú", "emoji😀", "<b>", "%41", "plus+sign"]


def word():
    return rng.choice(WORDS)


def query(n):
    return "&".join(
        f"{quote(rng.choice(['a', 'b', 'q', 'name', 'ID', 'x']))}={quote(word())}" for _ in range(n)
    )


EXTRA_HEADERS = [
    [],
    [("X-Forwarded-For", "203.0.113.9")],
    [("X-Forwarded-Proto", "https")],
    [("X-Forwarded-Ssl", "on")],
    [("Accept-Language", "es-CO,es;q=0.9")],
    [("X-Custom", "valor con espacios"), ("X-Custom", "segundo")],
    [("Origin", "https://example.com")],
    [("X-Real-Ip", "198.51.100.4"), ("Via", "1.1 proxy")],
    [("Cookie", "a=1; b=dos; _gauges_unique=1")],
]


def extra():
    return rng.choice(EXTRA_HEADERS)


# --- request inspection and methods -------------------------------------------------
for _ in range(40):
    q = query(rng.randint(0, 4))
    add("get", "GET", "/get" + ("?" + q if q else ""), extra())
add("get", "GET", "/get?show_env=1", [("X-Forwarded-For", "203.0.113.9"), ("X-Real-Ip", "1.2.3.4")])
add("get", "GET", "/get?show_env", [("Via", "1.1 x")])
add("get", "GET", "/get?a=1&a=2&a=3")
add("get", "HEAD", "/get?a=1")
add("get", "POST", "/get")
for p in ("/headers", "/ip", "/user-agent"):
    for _ in range(8):
        add(p.strip("/"), "GET", p + rng.choice(["", "?show_env=1"]), extra())
add("user-agent", "GET", "/user-agent", [("User-Agent", "Mozilla/5.0 (Macintosh) ñ")])
for _ in range(5):
    add("uuid", "GET", "/uuid")


def json_body():
    obj = {"n": rng.randint(-5, 10**6), "s": word(), "l": [1, 2.5, None, True], "o": {"k": word()}}
    return json.dumps(obj, ensure_ascii=rng.random() < 0.5).encode()


def multipart():
    b = "XyZBoundary%d" % rng.randint(0, 999)
    parts = [
        f'--{b}\r\nContent-Disposition: form-data; name="campo"\r\n\r\n{word()}\r\n',
        f'--{b}\r\nContent-Disposition: form-data; name="archivo"; filename="a.txt"\r\n'
        f"Content-Type: text/plain\r\n\r\ncontenido {word()}\r\n",
    ]
    if rng.random() < 0.5:
        parts.append(
            f'--{b}\r\nContent-Disposition: form-data; name="bin"; filename="b.bin"\r\n'
            "Content-Type: application/octet-stream\r\n\r\n"
        )
        body = "".join(parts).encode() + bytes([0, 255, 128, 10]) + f"\r\n--{b}--\r\n".encode()
    else:
        body = ("".join(parts) + f"--{b}--\r\n").encode()
    return [("Content-Type", f"multipart/form-data; boundary={b}")], body


def body_variant():
    kind = rng.choice(["json", "form", "multipart", "text", "binary", "empty", "badjson", "jsontype-text"])
    if kind == "json":
        return [("Content-Type", "application/json")], json_body()
    if kind == "form":
        return [("Content-Type", "application/x-www-form-urlencoded")], query(rng.randint(1, 4)).encode()
    if kind == "multipart":
        return multipart()
    if kind == "text":
        return [("Content-Type", "text/plain; charset=utf-8")], ("texto " + word()).encode()
    if kind == "binary":
        return [("Content-Type", "application/octet-stream")], bytes(rng.randrange(256) for _ in range(16))
    if kind == "badjson":
        return [("Content-Type", "application/json")], b'{"roto": '
    if kind == "jsontype-text":
        return [("Content-Type", "text/plain")], json_body()
    return [], b""


for method in ("POST", "PUT", "PATCH", "DELETE"):
    for _ in range(18):
        h, body = body_variant()
        q = query(rng.randint(0, 2))
        add(method.lower(), method, f"/{method.lower()}" + ("?" + q if q else ""), h + extra(), body)
    add(method.lower(), "GET", f"/{method.lower()}")

for method in ("GET", "POST", "PUT", "PATCH", "DELETE", "QUERY", "TRACE", "OPTIONS", "HEAD"):
    for _ in range(5):
        h, body = body_variant() if method not in ("GET", "HEAD", "OPTIONS", "TRACE") else ([], b"")
        sub = rng.choice(["", "/x", "/a/b/c", "/%C3%B1", "/%20e"])
        add("anything", method, "/anything" + sub + "?" + query(1), h + extra(), body)
for method in ("GET", "POST", "PROPFIND", "QUERY", "PUT"):
    h, body = body_variant() if method in ("POST", "PUT", "QUERY") else ([], b"")
    add("dump", method, "/dump/request?a=1", h + extra(), body)

# --- compression ----------------------------------------------------------------------
for p in ("/gzip", "/deflate", "/brotli", "/zstd"):
    for _ in range(4):
        add(p.strip("/"), "GET", p, extra())

# --- redirects --------------------------------------------------------------------------
for n in (1, 2, 5):
    add("redirect", "GET", f"/redirect/{n}")
    add("redirect", "GET", f"/redirect/{n}?absolute=true")
    add("relative-redirect", "GET", f"/relative-redirect/{n}")
    add("absolute-redirect", "GET", f"/absolute-redirect/{n}")
add("redirect", "GET", "/redirect/0")
TARGETS = [
    "http://example.com/",
    "https://example.com/a?b=c",
    "/get",
    "//example.org/x",
    "https://bücher.example/ñ",
    "javascript:alert(1)",
    "http://127.0.0.1/admin",
    "http://169.254.169.254/latest",
    "http://10.0.0.1/",
    "ftp://example.com/",
    "",
    "http://example.com/%41%20b",
]
for t in TARGETS:
    add("redirect-to", "GET", "/redirect-to?url=" + quote(t, safe=""))
    add("redirect-to", "GET", "/redirect-to?url=" + quote(t, safe="") + "&status_code=" + rng.choice(["301", "307", "200", "abc", "0x12f", "308"]))
add("redirect-to", "GET", "/redirect-to")
for method in ("POST", "PUT", "PATCH"):
    add("redirect-to", method, "/redirect-to", [("Content-Type", "application/x-www-form-urlencoded")],
        b"url=" + quote("https://example.com/", safe="").encode() + b"&status_code=303")

# --- streams, status, response headers -------------------------------------------------
for n in (0, 1, 3, 10):
    add("stream", "GET", f"/stream/{n}?a=1", extra())
CODES = ["200", "201", "204", "301", "302", "304", "400", "401", "402", "404", "406", "407", "418",
         "500", "503", "599", "999", "abc", "200:1", "100"]
for c in CODES:
    add("status", "GET", f"/status/{c}")
    add("status", "GET", f"/status/{c}?body=1", [("Accept", "application/json")])
    add("status", "GET", f"/status/{c}?body=true", [("Accept", "text/plain")])
add("status", "POST", "/status/201")
add("status", "GET", "/status/404/extra/path")
add("status", "GET", "/status/200,x")

RH = [
    "a=1",
    "X-Test=hola&X-Test=dos",
    "Content-Type=text/plain",
    "content-type=text/html&x=<b>",
    "Content-Type=application/json&Content-Type=text/plain",
    "status=404&X-A=1",
    "status=204",
    "status=302&Location=/get",
    "Location=/get",
    "Set-Cookie=a%3D1",
    "Set-Cookie=a%3D1%3B%20Domain%3Devil.com",
    "Content-Length=5",
    "Transfer-Encoding=chunked",
    "freeform=",
    "X-Unicode=%C3%B1",
    "Content-Type=image/svg%2Bxml&x=<script>",
]
for q in RH:
    add("response-headers", "GET", "/response-headers?" + q)
add("response-headers", "POST", "/response-headers?a=1")

# --- cookies ------------------------------------------------------------------------------
for c in ("", "a=1", "a=1; b=2; __utma=x", "k=con%20espacio"):
    add("cookies", "GET", "/cookies" + rng.choice(["", "?show_env=1"]), [("Cookie", c)] if c else [])
for name, val in (("a", "1"), ("ñ", "x"), ("k", "v v")):
    add("cookies-set", "GET", f"/cookies/set/{quote(name)}/{quote(val)}")
for q in ("a=1&b=2", "a=1&secure=true", "a=1&path=/x", "a=1&domain=httpbin.test", "a=1&domain=evil.com",
          "a=1&samesite=Lax", "a=1&max_age=60", "a=1&httponly=1"):
    add("cookies-set", "GET", "/cookies/set?" + q)
    add("cookies-delete", "GET", "/cookies/delete?" + q)

# --- auth -----------------------------------------------------------------------------------
def basic(u, p):
    return "Basic " + base64.b64encode(f"{u}:{p}".encode()).decode()


for method in ("GET", "POST", "DELETE"):
    add("basic-auth", method, "/basic-auth/user/pass", [("Authorization", basic("user", "pass"))])
add("basic-auth", "GET", "/basic-auth/user/pass", [("Authorization", basic("user", "mal"))])
add("basic-auth", "GET", "/basic-auth/user/pass")
add("basic-auth", "GET", "/basic-auth/user/pass", [("Authorization", "Basic !!!")])
add("hidden-basic-auth", "GET", "/hidden-basic-auth/user/pass", [("Authorization", basic("user", "pass"))])
add("hidden-basic-auth", "GET", "/hidden-basic-auth/user/pass")
for a in (None, "Bearer abc.def", "Bearer ", "Basic x", "bearer abc"):
    add("bearer", "GET", "/bearer", [("Authorization", a)] if a else [])


def digest_header(user, pwd, method, uri, qop, algo, nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093"):
    def h(b):
        return {"MD5": hashlib.md5, "SHA-256": hashlib.sha256, "SHA-512": hashlib.sha512}[algo](b).hexdigest()

    ha1 = h(f"{user}:me@kennethreitz.com:{pwd}".encode())
    ha2 = h(f"{method}:{uri}".encode())
    if qop:
        resp = h(f"{ha1}:{nonce}:00000001:0a4f113b:{qop}:{ha2}".encode())
        extra_ = f', qop={qop}, nc=00000001, cnonce="0a4f113b"'
    else:
        resp = h(f"{ha1}:{nonce}:{ha2}".encode())
        extra_ = ""
    return (f'Digest username="{user}", realm="me@kennethreitz.com", nonce="{nonce}", uri="{uri}", '
            f'response="{resp}", opaque="5ccc069c403ebaf9f0171e9517f40e41", algorithm={algo}{extra_}')


for qop in ("auth", "none"):
    for algo in ("MD5", "SHA-256", "SHA-512"):
        uri = f"/digest-auth/{qop}/user/pass/{algo}"
        add("digest-auth", "GET", uri, [("Authorization", digest_header("user", "pass", "GET", uri, qop if qop != "none" else "", algo))])
        add("digest-auth", "GET", uri, [("Authorization", digest_header("user", "mal", "GET", uri, qop if qop != "none" else "", algo))])
        add("digest-auth", "GET", uri)  # challenge: nonce and opaque are random
uri = "/digest-auth/auth/user/pass/MD5/never?require-cookie=1"
add("digest-auth", "GET", uri, [("Authorization", digest_header("user", "pass", "GET", uri, "auth", "MD5"))])
uri = "/digest-auth/auth/user/pass/MD5/2"
add("digest-auth", "GET", uri, [("Authorization", digest_header("user", "pass", "GET", uri, "auth", "MD5")), ("Cookie", "stale_after=2")])

# --- delays and drip (kept short) -------------------------------------------------------------
for d in ("0", "0.01", "0.05", "-1", "abc", "0x0.1", "inf"):
    add("delay", rng.choice(["GET", "POST"]), f"/delay/{d}")
for q in ("duration=0&numbytes=5&delay=0", "duration=0&numbytes=1", "duration=0.02&numbytes=3&delay=0",
          "duration=0&numbytes=0", "duration=0&numbytes=4&code=201", "duration=0&numbytes=4&chunked=true"):
    add("drip", "GET", "/drip?" + q)

# --- data -------------------------------------------------------------------------------------
for v in ("SFRUUEJJTiBpcyBhd2Vzb21l", "w7FhbmTDug==", "!!!", "PGI+aG9sYTwvYj4=", "YQ", ""):
    add("base64", "GET", "/base64/" + v)
add("cache", "GET", "/cache")
add("cache", "GET", "/cache", [("If-Modified-Since", "Wed, 21 Oct 2015 07:28:00 GMT")])
add("cache", "GET", "/cache", [("If-None-Match", '"x"')])
for v in (0, 60, 3600):
    add("cache-n", "GET", f"/cache/{v}")
for h in ([], [("If-None-Match", "abc")], [("If-None-Match", '"abc", "def"')], [("If-None-Match", "*")],
          [("If-Match", "abc")], [("If-Match", "zzz")], [("If-Match", "*")]):
    add("etag", "GET", "/etag/abc", h)
for n in (0, 1, 16, 1024, 200000):
    add("bytes", "GET", f"/bytes/{n}?seed={rng.randint(0, 9999)}")
    add("stream-bytes", "GET", f"/stream-bytes/{n}?seed={rng.randint(0, 9999)}&chunk_size={rng.choice([1, 7, 1024])}")
add("bytes", "GET", "/bytes/32")  # no seed: random
add("stream-bytes", "GET", "/stream-bytes/32")  # no seed: random
for n, rh in ((100, None), (100, "bytes=0-9"), (100, "bytes=10-"), (100, "bytes=-5"), (100, "bytes=50-20"),
              (100, "bytes=0-1000"), (0, None), (200000, None), (26, "bytes=0-25")):
    add("range", "GET", f"/range/{n}", [("Range", rh)] if rh else [])
for n, o in ((5, 0), (5, 2), (0, 0), (300, 1)):
    add("links", "GET", f"/links/{n}/{o}")
add("links", "GET", "/links/3")

# --- formats and images ----------------------------------------------------------------------
for p in ("/html", "/robots.txt", "/deny", "/xml", "/json", "/encoding/utf8", "/legacy", "/forms/post",
          "/image/png", "/image/jpeg", "/image/webp", "/image/svg"):
    add("formats", "GET", p)
    add("formats", "GET", p + "?status=" + rng.choice(["201", "404", "204", "302", "abc", "599"]))
for acc in (None, "image/webp", "image/svg+xml", "image/jpeg", "image/png", "image/*", "*/*", "text/html", "IMAGE/PNG"):
    add("image", "GET", "/image", [("Accept", acc)] if acc else [("Accept", "")])

# --- framework behavior: 404, 405, OPTIONS, HEAD, docs ----------------------------------------
for p in ("/no-existe", "/get/extra", "/status", "/bytes/abc", "/redirect/-1"):
    add("not-found", "GET", p)
add("method", "DELETE", "/get")
add("method", "PUT", "/json")
for p in ("/get", "/post", "/anything"):
    add("options", "OPTIONS", p, [("Origin", "https://a.example"), ("Access-Control-Request-Headers", "X-Uno, X-Dos")])
    add("head", "HEAD", p)
add("docs", "GET", "/")
add("docs", "GET", "/spec.json")
add("docs", "GET", "/flasgger_static/swagger-ui.css")

OUT.parent.mkdir(parents=True, exist_ok=True)
with OUT.open("w") as f:
    for it in items:
        f.write(json.dumps(it, ensure_ascii=False) + "\n")
fams = {}
for it in items:
    fams[it["family"]] = fams.get(it["family"], 0) + 1
print(f"{len(items)} requests, {len(fams)} families -> {OUT}")
