"""Build times of the ports on the Linux machine, one build at a time, in throwaway copies.

  clean      nothing cached except each toolchain's own library (Rust's and Rattle's come compiled; Go compiles
             the parts of its library that it uses). Sources of the dependencies are already downloaded.
  edit-main  one changed line in the program's main file, everything else cached
  edit-server (same-source pair only) one changed constant in server.rs / server.rt

rattle and rustc-same build the SAME source, so that pair compares compilers. rust-axum and go are the ports a team
would write, with their dependencies. Every build is checked: the binary has to change after an edit.
Usage: python3 tools/builds.py --rounds 5 --out assets/data/ec2/builds.json
"""
import argparse, datetime, hashlib, json, os, re, shutil, subprocess, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
B = ROOT / "bench"
WORK = Path.home() / "build-lab"
RATTLE = Path.home() / "rattle/rattle"
CRATES = "core os access heap global alloc std".split()
RUST = "1.100.1"  # current stable on 2026-12-23
RUSTC = ["rustc", f"+{RUST}", "--edition", "2024", "--crate-name", "httpbin"]


def rattle(out, main, *options):
    return [str(RATTLE / "build/rattle"), "build", "--unproved", *options, "--crate-name", "httpbin", "--output", str(out),
            "--library-crates", ",".join(CRATES), *[f"{c}=bazel-bin/library/{c}/{c}.rti" for c in CRATES],
            f"httpbin={main},core,std"]


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def timed(cmd, cwd, env=None):
    start = time.perf_counter()
    done = subprocess.run(cmd, cwd=cwd, env={**os.environ, **(env or {})}, capture_output=True, text=True)
    seconds = time.perf_counter() - start
    if done.returncode:
        raise RuntimeError(f"{cmd}: {done.stderr[-2000:]}")
    return round(seconds, 4)


def edit_main(path, n):
    """Puts (or renumbers) one print at the start of main."""
    text = Path(path).read_text()
    text = re.sub(r"\n[^\n]*build-edit-\d+[^\n]*", "", text)
    line = f'println("build-edit-{n}")' if str(path).endswith(".go") else f'eprintln!("build-edit-{n}");'
    text, count = re.subn(r"((?:async )?(?:fn|func) main\(\)[^{]*\{)", lambda m: m[1] + "\n    " + line, text, count=1)
    assert count == 1, path
    Path(path).write_text(text)


def edit_server(path, n):
    text, count = re.subn(r"(KEEP_ALIVE: Duration = Duration::from_secs\()\d+", rf"\g<1>{n + 10}", Path(path).read_text())
    assert count == 1, path
    Path(path).write_text(text)


class Session:
    """`rattle build --incremental`: one build for each line of its input."""
    def __init__(self, out, main):
        self.p = subprocess.Popen(rattle(out, main, "--incremental"), cwd=RATTLE, text=True, bufsize=1,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)

    def answer(self):
        for line in self.p.stdout:
            if line.strip() in ("ok", "failed"):
                assert line.strip() == "ok"
                return
        raise RuntimeError("the session ended")

    def build(self):
        start = time.perf_counter()
        self.p.stdin.write("\n")
        self.answer()
        return round(time.perf_counter() - start, 4)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=5)
    ap.add_argument("--slow-rounds", type=int, default=3, help="for cargo's clean builds")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    results = {}

    def add(tool, mode, kind, seconds):
        results.setdefault(f"{tool}|{mode}|{kind}", []).append(seconds)
        print(tool, mode, kind, seconds, flush=True)

    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir()
    skip = shutil.ignore_patterns("target", "target-perf", "captured")
    for name in ("httpbin-rs-axum", "httpbin-go", "httpbin-rattle", "httpbin-rattle-rustc"):
        shutil.copytree(B / name, WORK / name, ignore=skip)
    axum, go = WORK / "httpbin-rs-axum", WORK / "httpbin-go"
    rt, rs = WORK / "httpbin-rattle/src", WORK / "httpbin-rattle-rustc/src"

    for n in range(args.rounds):  # the same source, whole
        for mode, options in (("dev", []), ("release", ["-O3"])):
            add("rattle", mode, "clean", timed(rattle(WORK / f"rattle-{mode}", rt / "main.rt", *options), RATTLE))
        # dev is cargo's default (debug info + incremental cache). Rattle's clean build writes neither, so dev-noinc
        # and dev-bare take them away one by one.
        for mode, options in (("dev", ["-C", "debuginfo=2"]), ("dev-noinc", ["-C", "debuginfo=2"]), ("dev-bare", []),
                              ("release", ["-C", "opt-level=3"]),
                              ("release-lto", ["-C", "opt-level=3", "-C", "codegen-units=1", "-C", "lto=fat"])):
            inc = WORK / "inc"
            if mode == "dev":
                shutil.rmtree(inc, ignore_errors=True)
            extra = ["-C", f"incremental={inc}"] if mode == "dev" else []
            add("rustc-same", mode, "clean", timed([*RUSTC, *options, *extra, "-o", str(WORK / f"rustc-{mode}"), str(rs / "main.rs")], WORK))

    session = Session(WORK / "rattle-inc", rt / "main.rt")
    session.answer()  # it builds once when it starts
    for n in range(args.rounds):  # the same source, after an edit
        for kind, edit, stem in (("edit-main", edit_main, "main"), ("edit-server", edit_server, "server")):
            edit(rt / f"{stem}.rt", n)
            edit(rs / f"{stem}.rs", n)
            jobs = [
                ("rattle-session", "dev", WORK / "rattle-inc", session.build),
                ("rattle", "dev", WORK / "rattle-dev", lambda: timed(rattle(WORK / "rattle-dev", rt / "main.rt"), RATTLE)),
                ("rattle", "release", WORK / "rattle-release", lambda: timed(rattle(WORK / "rattle-release", rt / "main.rt", "-O3"), RATTLE)),
                ("rustc-same", "dev", WORK / "rustc-dev", lambda: timed(
                    [*RUSTC, "-C", "debuginfo=2", "-C", f"incremental={WORK / 'inc'}", "-o", str(WORK / "rustc-dev"), str(rs / "main.rs")], WORK)),
            ]
            for tool, mode, binary, build in jobs:
                before = digest(binary)
                add(tool, mode, kind, build())
                assert digest(binary) != before, (tool, kind)
    session.p.stdin.close()
    session.p.wait(timeout=20)

    for n in range(args.slow_rounds):  # the ports with dependencies
        for mode, options in (("dev", []), ("release", ["--release"])):
            target = WORK / f"target-{mode}"
            shutil.rmtree(target, ignore_errors=True)
            cmd = ["cargo", f"+{RUST}", "build", "--offline", *options]
            env = {"CARGO_TARGET_DIR": str(target)}
            add("rust-axum", mode, "clean", timed(cmd, axum, env))
            binary = target / ("release" if options else "debug") / "httpbin-rs-axum"
            before = digest(binary)
            edit_main(axum / "src/main.rs", n + (10 if options else 0))
            add("rust-axum", mode, "edit-main", timed(cmd, axum, env))
            assert digest(binary) != before
        cache = WORK / "gocache"
        subprocess.run(["go", "clean", "-cache"], env={**os.environ, "GOCACHE": str(cache)}, check=False)
        cmd, env = ["go", "build", "-o", str(WORK / "go-bin"), "."], {"GOCACHE": str(cache), "GOFLAGS": "-mod=mod"}
        add("go", "default", "clean", timed(cmd, go, env))
        before = digest(WORK / "go-bin")
        edit_main(go / "main.go", n)
        add("go", "default", "edit-main", timed(cmd, go, env))
        assert digest(WORK / "go-bin") != before

    sizes = {name: (WORK / name).stat().st_size for name in ("rattle-dev", "rattle-release", "rustc-dev", "rustc-release", "rustc-release-lto", "go-bin")}
    sizes["rust-axum-release"] = (WORK / "target-release/release/httpbin-rs-axum").stat().st_size
    median = lambda v: sorted(v)[len(v) // 2]
    out = {"date": datetime.datetime.now().isoformat(timespec="seconds"), "cpus": os.cpu_count(), "rustc": RUST,
           "seconds": results, "medians": {k: median(v) for k, v in results.items()}, "binary_bytes": sizes}
    Path(args.out).write_text(json.dumps(out, indent=2))
    print(json.dumps(out["medians"], indent=1), sizes)


if __name__ == "__main__":
    main()
