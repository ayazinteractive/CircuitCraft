#!/usr/bin/env python3
"""Prints the text of a release: notes.py <version>. What is new comes from the list that the app shows."""
import sys
from pathlib import Path

version = sys.argv[1]
news = (Path(__file__).resolve().parent.parent / "crates/cc-app/src/shell/news.txt").read_text("utf-8")
new = [part.split("\n", 1)[1].strip() for part in news.split("## ")[1:] if part.split("\n", 1)[0].strip() == version]
if not new:
    sys.exit(f"news.txt says nothing about {version}")
guide = "https://github.com/ayazinteractive/CircuitCraft/blob/main/docs/guide"
print(f"""Schematic capture, SPICE simulation and PCB layout in one app. The simulator, ngspice, is included.

| System | File | Install |
|---|---|---|
| macOS 11 or later, Apple and Intel | `CircuitCraft-{version}-macos-universal.dmg` | Open it and drag CircuitCraft to Applications |
| Windows, 64-bit | `CircuitCraft-{version}-windows-x86_64.zip` | Unpack it and start `circuitcraft.exe` |
| Linux, 64-bit | `CircuitCraft-{version}-linux-x86_64.tar.gz` | Unpack it and run `./install.sh` |

The packages are not signed, so macOS and Windows warn at the first start; [Getting started]({guide}/getting-started.md)
says what to do. KiCad's part libraries are found if [KiCad](https://www.kicad.org) is installed.

> [!WARNING]
> This is an early version. Before you order a board, open its files in an independent viewer and
> [check them]({guide}/outputs.md#before-you-order).

## New

{new[0]}

`ngspice-47.tar.gz` is the unchanged source of the included simulator, for those who want it; you do not need it.""")
