#!/usr/bin/env python3
"""Lists the crates that CircuitCraft is built from.

licences.py                 writes the list that the About window shows
licences.py --texts <file>  writes that list with the text of every licence, which goes with each package
"""
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LIST = ROOT / "crates/cc-app/src/shell/licences.txt"

meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT))
crates = sorted((p for p in meta["packages"] if p["source"]), key=lambda p: (p["name"], p["version"]))
rows = [f"{p['name']} {p['version']}\t{p['license'] or 'see its licence file'}" for p in crates]

if len(sys.argv) == 3 and sys.argv[1] == "--texts":
    # Most crates carry the same few texts: each is written once, with the crates it belongs to.
    texts = {}
    for p in crates:
        folder = Path(p["manifest_path"]).parent
        for f in sorted(folder.rglob("*")):
            name = f.name.upper()
            if f.is_file() and name.startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "OFL", "UFL")) \
                    and f.suffix.lower() not in (".rs", ".py", ".html"):
                text = f.read_text("utf-8", "replace").replace("\r\n", "\n").strip()
                texts.setdefault(text, []).append(f"{p['name']} {p['version']}")
    parts = ["CircuitCraft contains these open source crates:\n\n" + "\n".join(rows)]
    parts += ["\n".join(sorted(set(who))) + "\n\n" + text for text, who in texts.items()]
    Path(sys.argv[2]).write_text(("\n\n" + "=" * 100 + "\n\n").join(parts) + "\n", "utf-8")
elif len(sys.argv) == 1:
    LIST.write_text("\n".join(rows) + "\n", "utf-8")
else:
    sys.exit(__doc__)
