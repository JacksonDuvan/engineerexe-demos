"""kill -9 while a client is writing. A client sends INCR in batches without stopping; the process is killed at a random moment; after a
restart the counter has to be at least the last confirmed value. 20 rounds per server, AOF on, FSYNC everysec. Process death, not power loss."""
import json, random, tempfile, threading, time
from pathlib import Path
from persistence import Server
from resp import Conn

HERE = Path(__file__).resolve().parent
random.seed(2027)
ONE = b"*2\r\n$4\r\nINCR\r\n$6\r\nvisits\r\n"
for name in ("rust-v0", "blood-v1", "rattle-v0"):
    ok = in_flight = 0
    examples = []
    for i in range(20):
        with tempfile.TemporaryDirectory(dir=Path.home()) as d:
            s = Server(str(HERE / name / "mini-redis"), 7604, d + "/a.aof")
            c, state = Conn(7604), {"sent": 0, "tail": b"", "confirmed": 0}

            def write():
                buffer = b""
                try:
                    while True:
                        c.s.sendall(ONE * 200)
                        state["sent"] += 200
                        while state["confirmed"] < state["sent"]:
                            part = c.s.recv(65536)
                            if not part:
                                return
                            buffer += part
                            lines = buffer.split(b"\r\n")
                            buffer = lines.pop()
                            if lines:
                                state["confirmed"] = int(lines[-1][1:])
                except OSError:
                    pass

            t = threading.Thread(target=write)
            t.start()
            time.sleep(random.uniform(0.05, 0.4))
            s.kill()
            t.join()
            s = Server(str(HERE / name / "mini-redis"), 7604, d + "/a.aof")
            found = int(Conn(7604).cmd("GET", "visits").split(b"\r\n")[1])
            s.kill()
            ok += found >= state["confirmed"]
            in_flight += state["sent"] > state["confirmed"]
            examples.append([state["sent"], state["confirmed"], found])
    print(json.dumps({"server": name, "rounds": 20, "nothing_confirmed_lost": ok, "killed_with_commands_in_flight": in_flight, "sent_confirmed_found": examples}), flush=True)
