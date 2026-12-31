"""Build times of the three mini Redis, one build at a time, in throwaway copies.
  clean  nothing of the project cached (empty cargo target; empty Blood store; Rattle has no cache). Rust's and Rattle's libraries come
         compiled; an empty Blood store also makes it compile the parts of its library that it uses.
  edit   one print added or changed at the start of main, everything else cached.
Each edited binary is checked to have changed. Usage: builds.py --rounds 5 --out FILE"""
import argparse, hashlib, json, os, re, shutil, subprocess, time
from pathlib import Path

HERE, WORK, HOME = Path(__file__).resolve().parent, Path.home() / "battle-builds", Path.home()
MAIN = {"rust": "src/main.rs", "blood": "main.blood", "rattle": "src/main.rt"}
SOURCE = {"rust": "rust-v0", "blood": "blood-v1", "rattle": "rattle-v0"}
p = argparse.ArgumentParser()
p.add_argument("--rounds", type=int, default=5)
p.add_argument("--out", required=True)
a = p.parse_args()
shutil.rmtree(WORK, ignore_errors=True)
WORK.mkdir()
for name, folder in SOURCE.items():
    shutil.copytree(HERE / folder, WORK / name, ignore=shutil.ignore_patterns("target", ".blood", "mini-redis*"))


def build(name, mode, clean):
    cwd, dev = WORK / name, mode == "dev"
    out = cwd / f"mini-redis-{mode}"
    env = dict(os.environ)
    if name == "rust":
        target = WORK / f"target-{mode}"
        if clean:
            shutil.rmtree(target, ignore_errors=True)
        env["CARGO_TARGET_DIR"] = str(target)
        cmd = [str(HOME / ".cargo/bin/cargo"), "build", "--offline", *([] if dev else ["--release"])]
        out = target / ("debug" if dev else "release") / "mini-redis"
    elif name == "blood":
        store = WORK / f"blood-store-{mode}"
        if clean:
            shutil.rmtree(store, ignore_errors=True)
        env["XDG_CACHE_HOME"] = str(store / "cache")
        cmd = [str(HOME / ".blood/bin/blood"), "--db", str(store / "db"), "build", "mini_redis.main", *(["--dev"] if dev else []), "-o", str(out)]
    else:
        env.update(DEV="1" if dev else "0", OUTPUT=str(out))
        cmd = ["sh", "build.sh"]
    start = time.perf_counter()
    done = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
    seconds = round(time.perf_counter() - start, 3)
    if done.returncode:
        raise SystemExit(f"{name} {mode}: {(done.stdout + done.stderr)[-1500:]}")
    return seconds, hashlib.sha256(out.read_bytes()).hexdigest(), out.stat().st_size


def edit(name, n):
    path = WORK / name / MAIN[name]
    text = re.sub(r"\n[^\n]*build-edit-\d+[^\n]*", "", path.read_text())
    line = f'    std.sys.Stdio.eprintln("build-edit-{n}")' if name == "blood" else f'    eprintln!("build-edit-{n}");'
    text, count = re.subn(r"(fn main\(\)[^\n]*\{\n)", lambda m: m[1] + line + "\n", text, count=1)
    assert count == 1
    path.write_text(text)


rows = []
for rnd in range(a.rounds):
    for k in range(3):
        name = list(SOURCE)[(k + rnd) % 3]
        for mode in ("dev", "release"):
            clean, before, size = build(name, mode, True)
            edit(name, rnd * 2 + (mode == "dev") + 100)
            again, after, _ = build(name, mode, False)
            assert before != after, name
            rows.append({"round": rnd, "language": name, "mode": mode, "clean_s": clean, "edit_s": again, "binary_bytes": size})
            print(json.dumps(rows[-1]), flush=True)
median = lambda v: sorted(v)[len(v) // 2]
summary = {f"{n} {m}": {k: median([r[k] for r in rows if (r["language"], r["mode"]) == (n, m)]) for k in ("clean_s", "edit_s", "binary_bytes")}
           for n in SOURCE for m in ("dev", "release")}
Path(a.out).write_text(json.dumps({"cpus": os.cpu_count(), "rows": rows, "medians": summary}, indent=1))
print(json.dumps(summary, indent=1))
