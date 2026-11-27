"""Builds a held-out corpus with NO request in common with bench/corpus.jsonl.

Runs tools/corpus.py with seeds 2026, 2027, ... and keeps only requests whose
(method, path, headers, body) is not in the main corpus nor already kept, until
it has --size requests (or runs out of seeds). Ids are renumbered from 100000.
The fixed requests (same in every seed, e.g. /status/304) are thereby excluded,
so 25 of the 46 families would never appear. To cover every family, it first
adds hand-written NEW variants of those families (other status codes, other
non-ASCII cookie names, other "<>" in /response-headers, other spellings of
infinity for /delay, other etags, ranges, auth users...), none of them in the
main corpus, then fills up to --size with the seeded random requests.

Usage: python3 tools/holdout.py  ->  bench/corpus-holdout.jsonl
"""

import argparse
import base64
import hashlib
import json
import subprocess
import sys
import tempfile
from urllib.parse import quote
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def key(item):
    return json.dumps([item["method"], item["path"], item["headers"], item["body"]])


def variants():
    """New requests for the families whose corpus.py requests are fixed (identical in every seed)."""
    out = []

    def add(family, method, path, headers=None, body=b""):
        base = [("Host", "httpbin.test"), ("User-Agent", "judge/1.0"), ("Accept", "*/*")]
        names = {k.lower() for k, _ in (headers or [])}
        hdrs = [(k, v) for k, v in base if k.lower() not in names] + list(headers or [])
        if body or method in ("POST", "PUT", "PATCH"):
            hdrs.append(("Content-Length", str(len(body))))
        out.append({"id": 0, "family": family, "method": method, "path": path, "headers": hdrs,
                    "body": base64.b64encode(body).decode()})

    def basic(u, p):
        return "Basic " + base64.b64encode(f"{u}:{p}".encode()).decode()

    def digest(user, pwd, method, uri, qop, algo, nonce="0e8b11d0f600bfb0c093dcd98b7102dd2f"):
        def h(b):
            return {"MD5": hashlib.md5, "SHA-256": hashlib.sha256, "SHA-512": hashlib.sha512}[algo](b).hexdigest()
        ha1, ha2 = h(f"{user}:me@kennethreitz.com:{pwd}".encode()), h(f"{method}:{uri}".encode())
        if qop:
            resp = h(f"{ha1}:{nonce}:00000002:7b2e04a1:{qop}:{ha2}".encode())
            ext = f', qop={qop}, nc=00000002, cnonce="7b2e04a1"'
        else:
            resp, ext = h(f"{ha1}:{nonce}:{ha2}".encode()), ""
        return (f'Digest username="{user}", realm="me@kennethreitz.com", nonce="{nonce}", uri="{uri}", '
                f'response="{resp}", opaque="9f0171e9517f40e415ccc069c403ebaf", algorithm={algo}{ext}')

    for c in ("202", "203", "205", "206", "300", "303", "305", "307", "308", "403", "405", "408", "410", "429",
              "451", "502", "504", "101", "102", "103", "199", "600", "-1", "1e2"):  # no "a:w,b:w" or "a,b": random by design
        add("status", "GET", f"/status/{c}", [("Accept", "text/html")])
    for c in ("304", "100", "204"):
        add("status", "PUT", f"/status/{c}")
        add("status", "DELETE", f"/status/{c}?x=1")
    for q in ("X-Other=<i>", "a=<>&b=>", "Content-Type=text/xml&y=<x>", "status=418", "status=301&Location=https://example.com/",
              "X-A=1&X-A=2&X-A=3", "Cache-Control=no-cache", "X-Unicode=%C3%A9", "Content-Type=text/plain;%20charset=latin-1",
              "x=%3Cscript%3E", "Server=otro", "Date=ayer", "status=304&ETag=abc", "Content-Encoding=gzip"):
        add("response-headers", "GET", "/response-headers?" + q)
    add("response-headers", "PUT", "/response-headers?b=2")
    for name, val in (("é", "1"), ("ü", "über"), ("ñandú", "sí"), ("名", "v"), ("a b", "c"), ("x", "<b>")):
        add("cookies-set", "GET", "/cookies/set/" + quote(name) + "/" + quote(val))
    for q in ("x=9&secure=false", "x=9&path=/", "x=9&samesite=Strict", "x=9&samesite=None", "x=9&max_age=0",
              "x=%C3%B1", "c=1&d=2&e=3"):
        add("cookies-set", "GET", "/cookies/set?" + q)
        add("cookies-delete", "GET", "/cookies/delete?" + q, [("Cookie", "x=9; c=1")])
    for tag, h in (("xyz", [("If-None-Match", "xyz")]), ("xyz", [("If-None-Match", 'W/"xyz"')]), ("xyz", [("If-None-Match", '"xyz"')]),
                   ("xyz", [("If-Match", "xyz")]), ("xyz", [("If-Match", "nope")]), ("%C3%B1", []), ("a%20b", [("If-None-Match", "a b")]),
                   ("xyz", [("If-None-Match", "*"), ("If-Match", "xyz")])):
        add("etag", "GET", f"/etag/{tag}", h)
    for h in ([("If-Modified-Since", "Thu, 01 Jan 2026 00:00:00 GMT")], [("If-None-Match", "*")],
              [("If-None-Match", "abc"), ("If-Modified-Since", "garbage")], [("Cache-Control", "no-cache")]):
        add("cache", "GET", "/cache", h)
    for v in ("1", "10", "86400", "-1", "abc"):
        add("cache-n", "GET", f"/cache/{v}")
    for p in ("/?a=1", "/flasgger_static/swagger-ui-bundle.js", "/flasgger_static/swagger-ui-standalone-preset.js",
              "/flasgger_static/favicon-32x32.png", "/flasgger_static/no-existe.css"):
        add("docs", "GET", p)
    add("docs", "HEAD", "/")
    add("docs", "GET", "/spec.json", [("Accept", "application/json")])
    for d in ("infinity", "-inf", "INF", "Infinity", "nan", "1e-3", "+0", "0.0"):
        add("delay", "GET", f"/delay/{d}")
    for n in (3, 4, 7):
        add("redirect", "GET", f"/redirect/{n}?absolute=false")
        add("relative-redirect", "GET", f"/relative-redirect/{n}")
        add("absolute-redirect", "GET", f"/absolute-redirect/{n}")
    add("redirect", "POST", "/redirect/1")
    for h in ([("X-Forwarded-For", "203.0.113.7")], [("Accept", "application/json")], [("Origin", "https://b.example")]):
        add("uuid", "GET", "/uuid", h)
    for u, p, given in (("ana", "secreto", ("ana", "secreto")), ("ana", "secreto", ("ana", "Secreto")),
                        ("ñ", "contraseña", ("ñ", "contraseña")), ("u", "p", ("u", ""))):
        add("basic-auth", "GET", f"/basic-auth/{quote(u)}/{quote(p)}",
            [("Authorization", basic(*given))])
        add("hidden-basic-auth", "GET", f"/hidden-basic-auth/{quote(u)}/{quote(p)}",
            [("Authorization", basic(*given))])
    for a in ("Bearer ñ", "Bearer a b", "Token abc", "Bearer  doble"):
        add("bearer", "GET", "/bearer", [("Authorization", a)])
    for qop, algo in (("auth", "MD5"), ("auth", "SHA-256"), ("none", "SHA-512")):
        uri = f"/digest-auth/{qop}/ana/secreto/{algo}"
        add("digest-auth", "GET", uri, [("Authorization", digest("ana", "secreto", "GET", uri, qop if qop != "none" else "", algo))])
        add("digest-auth", "GET", uri, [("Authorization", digest("ana", "otra", "GET", uri, qop if qop != "none" else "", algo))])
    add("digest-auth", "GET", "/digest-auth/auth-int/user/pass/MD5")
    add("digest-auth", "GET", "/digest-auth/auth/user/pass/MD4")
    for q in ("numbytes=7&duration=0", "numbytes=3&duration=0&code=404", "numbytes=2&duration=0&delay=0.01",
              "numbytes=-1&duration=0", "numbytes=2&duration=abc"):
        add("drip", "GET", "/drip?" + q)
    for acc in ("image/avif", "image/webp,*/*", "application/json", "image/png;q=0.5, image/svg+xml"):
        add("image", "GET", "/image", [("Accept", acc)])
    for n, o in ((2, 1), (10, 9), (7, 20), (1, 0)):
        add("links", "GET", f"/links/{n}/{o}")
    for m, p in (("PATCH", "/get"), ("POST", "/ip"), ("DELETE", "/headers"), ("PUT", "/uuid")):
        add("method", m, p)
    for p in ("/status/", "/delay", "/base64", "/ipp", "/redirect/abc", "/links/x/1"):
        add("not-found", "GET", p)
    for p in ("/put", "/delete", "/headers"):
        add("options", "OPTIONS", p, [("Origin", "https://b.example"), ("Access-Control-Request-Method", "PUT")])
    for p in ("/headers", "/ip", "/status/404", "/bytes/10?seed=1", "/json"):
        add("head", "HEAD", p)
    for n, rh in ((50, "bytes=0-0"), (50, "bytes=-1"), (50, "bytes=49-"), (50, "bytes=0-9,20-29"), (50, "items=0-5"),
                  (1000, "bytes=100-199"), (1, None)):
        add("range", "GET", f"/range/{n}", [("Range", rh)] if rh else [])
    for v in ("aG9sYQ==", "aG9sYQ", "-_-_", "8J+YgA==", "bm8gcGFkZGluZw", "%20"):
        add("base64", "GET", "/base64/" + v)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--size", type=int, default=505)
    ap.add_argument("--first-seed", type=int, default=2026)
    ap.add_argument("--seeds", type=int, default=40)
    ap.add_argument("--out", default=str(ROOT / "bench" / "corpus-holdout.jsonl"))
    args = ap.parse_args()
    seen = {key(json.loads(l)) for l in (ROOT / "bench" / "corpus.jsonl").read_text().splitlines()}
    kept = []
    for item in variants():
        k = key(item)
        if k in seen:
            continue
        seen.add(k)
        item["id"] = 100000 + len(kept)
        item["seed"] = "variants"
        kept.append(item)
    with tempfile.TemporaryDirectory() as tmp:
        for seed in range(args.first_seed, args.first_seed + args.seeds):
            path = Path(tmp) / f"c{seed}.jsonl"
            subprocess.run([sys.executable, str(ROOT / "tools" / "corpus.py"), "--seed", str(seed), "--out", str(path)],
                           check=True, capture_output=True)
            for line in path.read_text().splitlines():
                item = json.loads(line)
                k = key(item)
                if k in seen:
                    continue
                seen.add(k)
                item["id"] = 100000 + len(kept)
                item["seed"] = seed
                kept.append(item)
                if len(kept) == args.size:
                    break
            if len(kept) == args.size:
                break
    Path(args.out).write_text("".join(json.dumps(i, ensure_ascii=False) + "\n" for i in kept))
    fams = {i["family"] for i in kept}
    print(f"{len(kept)} new requests, {len(fams)} families, variants + seeds {args.first_seed}..{kept[-1]['seed']} -> {args.out}")


if __name__ == "__main__":
    main()
