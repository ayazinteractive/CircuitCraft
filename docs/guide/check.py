#!/usr/bin/env python3
"""Keeps the guide true to the program. Needs only Python 3.

  python3 docs/guide/check.py --write   writes shortcuts.md from the code
  python3 docs/guide/check.py           fails if shortcuts.md is old, a label in **bold** is not in the program,
                                        a command does not exist, or a link or picture is missing
"""
import pathlib
import re
import sys

GUIDE = pathlib.Path(__file__).resolve().parent
ROOT = GUIDE.parent.parent
APP = ROOT / "crates/cc-app/src"
TEXT = r'"((?:[^"\\]|\\.)*)"'

# Keys that are no commands, so no table in the code lists them: place, what it does, key, file, code that handles it.
FIXED = [
    ("Schematic", "Select everything", "Cmd+A", "schematic.rs", "take(Modifiers::COMMAND, Key::A)"),
    ("Schematic", "Go to the filter of the project list", "Cmd+F", "schematic.rs", "take(Modifiers::COMMAND, Key::F)"),
    ("Schematic", "Fit the sheet to the window", "F", "schematic.rs", "take(Modifiers::NONE, Key::F)"),
    ("Schematic", "Move the selection one grid step", "Arrow keys", "schematic.rs", "(Key::ArrowLeft, -GRID, 0)"),
    ("Schematic", "Bend the wire the other way", "Space", "../../cc-canvas/src/schematic.rs", "s.flip ^= keys"),
    ("Schematic", "Take back the last point of a wire", "Backspace", "schematic.rs", "take(Modifiers::NONE, Key::Backspace)"),
    ("PCB", "Select everything", "Cmd+A", "pcb.rs", "consume(Modifiers::COMMAND, Key::A)"),
    ("PCB", "Show the active copper layer only", "Shift+S", "pcb.rs", "consume(Modifiers::SHIFT, Key::S)"),
    ("PCB", "Previous or next copper layer", "[ or ]", "pcb.rs", "hit(Key::OpenBracket)"),
    ("PCB", "Move the selection one grid step", "Arrow keys", "pcb.rs", "(Key::ArrowLeft, -g, 0)"),
    ("PCB", "Move the selection ten grid steps", "Shift+Arrow keys", "pcb.rs", "(Modifiers::SHIFT, 10)"),
    ("PCB", "While routing: set the width", "Tab", "pcb.rs", "consume_key(Modifiers::NONE, Key::Tab)"),
    ("PCB", "While routing: bend the other way", "Space", "../../cc-canvas/src/board/tools.rs", "if key(Key::Space)"),
    ("PCB", "While drawing: take back the last corner", "Backspace", "../../cc-canvas/src/board/tools.rs", "if key(Key::Backspace)"),
    ("PCB", "While drawing an outline: lines or arcs", "A", "../../cc-canvas/src/board/tools.rs", "key(Key::A) => s.arc"),
    ("Simulate", "Play or pause the run on the schematic", "Space", "simulate.rs", "key(egui::Key::Space)"),
    ("Simulate", "Zoom the plot", "+ or -", "../../cc-canvas/src/plot.rs", "(Key::Plus, 0.4)"),
    ("Library", "Rotate the selected pin or pad", "R", "library/view.rs", "hit(Key::R)"),
    ("Library", "Fit the drawings", "F", "library/view.rs", "hit(Key::F)"),
]


def read(path):
    return path.read_text(encoding="utf-8")


def commands():
    """Id to (label, default key or None)."""
    out = {}
    # A command is written out, or as id, label, icon and perhaps a key in one of the macros.
    field = r"(?:(?:id|label|icon|shortcut): )?"
    spec = r"[{(]\s*" + "".join(field + TEXT + r",\s*" for _ in range(3)) + field + r"(?:Some\(" + TEXT + r"\)|\w)"
    for path in sorted((ROOT / "crates/cc-engine/src").rglob("*.rs")):
        out.update({m[1]: (m[2], m[4]) for m in re.finditer(spec, read(path)) if "." in m[1]})
    return out


def shortcuts():
    """The page with every key."""
    known = commands()
    # Only these keys of the schematic have code that listens to them.
    keys = re.search(r"const KEYS.*?\];", read(APP / "schematic.rs"), re.S)[0]
    app = re.search(r"const APP_ACTIONS.*?\];", read(APP / "prefs.rs"), re.S)[0]
    rows = {p: [] for p in ["Everywhere", "Schematic", "PCB", "Simulate", "Library"]}
    for m in re.finditer(r"\(\s*" + ",\\s*".join([TEXT] * 3) + r",?\s*\)", app):
        rows["Everywhere"].append((m[2], m[3]))
    places = {"schematic": "Schematic", "board": "PCB", "route": "PCB", "pour": "PCB"}
    for name, (label, key) in known.items():
        if name.startswith("schematic.") and f'"{name}"' not in keys:
            continue
        # Its button is in the schematic too, so prefs::workspace makes it work everywhere.
        everywhere = name == "board.update_from_schematic"
        rows["Everywhere" if everywhere else places.get(name.split(".")[0], "Everywhere")].append((label, key))
    for place, label, key, file, code in FIXED:
        assert code in read(APP / file), f"{file} no longer has {code}: is {key} still right?"
        rows[place].append((label, key))
    hand = re.search(r"const HAND.*?\];", read(APP / "shell/more.rs"), re.S)[0]
    mouse = [(m[1], m[2]) for m in re.finditer(r"\(" + TEXT + ", " + TEXT + r"\)", hand)]
    out = [
        "# Keyboard shortcuts", "",
        "<!-- Written by check.py from the program. Do not edit: run `python3 docs/guide/check.py --write`. -->", "",
        "`Cmd` is `Ctrl` on Windows and Linux. These are the defaults. To change one, open **Preferences**, then",
        "**Shortcuts**, click a command and press the new key. `F1` shows the keys as they are set on your computer.", "",
    ]
    for place, keys in [*rows.items(), ("Mouse and trackpad", mouse)]:
        out += [f"## {place}", "", "| Action | Key |" if keys != mouse else "| Action | How |", "|---|---|"]
        out += [f"| {label} | `{key}` |" if keys != mouse else f"| {label} | {key} |" for label, key in keys if key]
        out.append("")
    out.append("[Back to the guide](README.md)")
    return "\n".join(out) + "\n"


def problems():
    known = commands()
    files = [*APP.rglob("*.rs"), *(ROOT / "crates/cc-ui/src").rglob("*.rs"), *(ROOT / "crates/cc-library/src").rglob("*.rs")]
    code = "\n".join(map(read, files))
    seen = {label for label, _ in known.values()}
    there = lambda label: label in seen or f'"{label}"' in code or f'"{label}…"' in code
    names = {c.split(".")[0] for c in known}
    for page in sorted(GUIDE.glob("*.md")):
        text = read(page)
        prose = re.sub(r"```.*?```", "", text, flags=re.S)
        for m in re.finditer(r"\*\*(.+?)\*\*", prose, re.S):
            label = " ".join(m[1].split()).rstrip("…")
            if not there(label):
                yield f"{page.name}: **{label}** is not a text of the program"
        for m in re.finditer(r"`([a-z]+\.[a-z0-9_]+)`", prose):
            if m[1].split(".")[0] in names and m[1] not in known and not m[1].endswith((".ccraft", ".json")):
                yield f"{page.name}: {m[1]} is not a command"
        for m in re.finditer(r"\]\(([^)#]+)(?:#[^)]*)?\)", text):
            if "://" not in m[1] and not (GUIDE / m[1]).exists():
                yield f"{page.name}: {m[1]} does not exist"
    for picture in (GUIDE / "images").glob("*"):
        if picture.stat().st_size > 120_000:
            yield f"{picture.name} is larger than 120 kB"
        if not any(picture.name in read(p) for p in GUIDE.glob("*.md")):
            yield f"{picture.name} is not used"


def main():
    page = GUIDE / "shortcuts.md"
    if sys.argv[1:] == ["--write"]:
        page.write_text(shortcuts(), encoding="utf-8", newline="\n")
    wrong = list(problems())
    if not page.exists() or read(page) != shortcuts():
        wrong.append("shortcuts.md is old: run python3 docs/guide/check.py --write")
    print("\n".join(wrong) or "The guide matches the program.")
    return bool(wrong)


if __name__ == "__main__":
    sys.exit(main())
