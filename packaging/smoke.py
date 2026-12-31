#!/usr/bin/env python3
"""Tries a finished package: smoke.py <folder with both programs> <folder for the results>

The command line program makes the manufacturing files of an example, and the application opens its window and takes a
picture of it.
"""
import json
import os
import subprocess
import sys
from pathlib import Path

programs, out = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
out.mkdir(parents=True, exist_ok=True)
end = ".exe" if os.name == "nt" else ""
version = subprocess.check_output([programs / f"circuitcraft{end}", "--version"], text=True, timeout=60)
print(version.strip())

# The example with a finished board, which the application itself offers.
example = Path(__file__).resolve().parent.parent / "crates/cc-app/src/shell/examples/board.json"
for name, content in json.loads(example.read_text("utf-8")).items():
    file = out / "board" / name
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(json.dumps(content), "utf-8")
steps = [
    ("project.open", {"path": "board"}),
    ("export.all", {"path": "files", "overwrite": True}),
    # The same resistor as a polynomial, which ngspice can only run with its code models.
    ("schematic.set_model", {"id": "R1", "nodes": ["1", "2"],
                             "card": ".subckt POLYR a b\nG1 a b POLY(1) a b 0 3.03m\n.ends"}),
    ("sim.run", {"analysis": {"Transient": {"step": 2e-3, "stop": 3, "start": 0}}}),
]
lines = [json.dumps({"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {
    "name": "call_command", "arguments": {"id": id, "params": params}}}) for i, (id, params) in enumerate(steps)]
# Nothing of what is installed here: the package brings its own ngspice.
bare = {k: v for k, v in os.environ.items() if k.upper() in ("SYSTEMROOT", "TEMP", "TMP", "TMPDIR", "HOME", "USERPROFILE")}
run = subprocess.run([programs / f"circuitcraft-cli{end}", "mcp"], input="\n".join(lines) + "\n", cwd=out,
                     capture_output=True, encoding="utf-8", timeout=300, env=bare)
answers = [json.loads(line) for line in run.stdout.splitlines()]
if len(answers) != len(steps):
    sys.exit(f"{len(answers)} of {len(steps)} answers\n{run.stdout}\n{run.stderr}")
for (id, _), answer in zip(steps, answers):
    text = json.dumps(answer)
    print(id, text[:600])
    if "error" in answer or answer["result"].get("isError"):
        sys.exit(f"{id} failed: {text}")
if "v(red)" not in json.dumps(answers[-1]):
    sys.exit(f"The simulation has no result: {answers[-1]}")
files = [f for f in (out / "files").rglob("*") if f.is_file()]
print(len(files), "files")
if len(files) < 10:
    sys.exit(f"Too few: {files}")

picture = out / "window.png"
env = {**os.environ, "CIRCUITCRAFT_SCREENSHOT": str(picture), "CIRCUITCRAFT_WORKSPACE": "pcb"}
window = subprocess.run([programs / f"circuitcraft{end}", out / "board"], env=env, timeout=180)
if window.returncode or not picture.is_file() or picture.stat().st_size < 20_000:
    sys.exit(f"The window did not open: exit code {window.returncode}")
print("window", picture.stat().st_size, "bytes")
