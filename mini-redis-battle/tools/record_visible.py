"""Records what a real Redis (port 7199) answers to the visible cases."""
import base64, json
from cases import visible
from resp import run_case

e = lambda b: base64.b64encode(b).decode()
with open("visible.jsonl", "w") as f:
    for c in visible():
        f.write(json.dumps({"name": c["name"], "mode": c["mode"], "steps": [[e(x) for x in s] for s in c["steps"]], "want": [e(x) for x in run_case(7199, c)]}) + "\n")
