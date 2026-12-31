"""The same logic mistake in the three servers: INCR answers correctly but the line that writes it to the file is missing.
SET visits 100, five INCR, clean wait, restart: what does the counter say? Works on copies."""
import json, os, shutil, subprocess, tempfile, time
from pathlib import Path
from persistence import Server
from resp import Conn

HERE = Path(__file__).resolve().parent
EDITS = {
    "rust": ("rust-v0", "src/command.rs", "    db.journal.record_raw(request.raw());\n    resp::write_int(out, sum);", "    resp::write_int(out, sum);"),
    "blood": ("blood-v1", "commands.blood", "    db.log_request(req)\n    resp.push_integer(mut out, sum)", "    resp.push_integer(mut out, sum)"),
    "rattle": ("rattle-v0", "src/store.rt", '        log.record(&[b"INCRBY", key, &decimal(amount)]);\n', ""),
}


def counter(binary):
    with tempfile.TemporaryDirectory(dir=Path.home()) as d:
        s = Server(str(binary), 7601, d + "/a.aof", "always")
        c = Conn(7601)
        c.cmd("SET", "visits", "100")
        for _ in range(5):
            c.cmd("INCR", "visits")
        before = c.cmd("GET", "visits").decode()
        s.kill()
        s = Server(str(binary), 7601, d + "/a.aof", "always")
        after = Conn(7601).cmd("GET", "visits").decode()
        s.kill()
        return before.split("\r\n")[1], after.split("\r\n")[1]


for name, (folder, file, old, new) in EDITS.items():
    work = HERE / f"mut-forgotten-{name}"
    shutil.rmtree(work, ignore_errors=True)
    shutil.copytree(HERE / folder, work, ignore=shutil.ignore_patterns("target", ".blood", "mini-redis*"))
    text = (work / file).read_text()
    assert text.count(old) == 1, (name, text.count(old))
    (work / file).write_text(text.replace(old, new))
    for mode in ("release", "dev"):
        env = {**os.environ, "DEV": "1" if mode == "dev" else "0"}
        build = subprocess.run(["sh", "build.sh"], cwd=work, env=env, capture_output=True, text=True)
        out = build.stdout + build.stderr
        row = {"language": name, "mode": mode, "compiles": build.returncode == 0, "compiler_says": out[-600:]}
        if build.returncode == 0:
            binary = "mini-redis" + ("-dev" if mode == "dev" else "")
            row["before_restart"], row["after_restart"] = counter(work / binary)
            row["correct_version"] = counter(HERE / folder / binary)
        print(json.dumps(row), flush=True)
