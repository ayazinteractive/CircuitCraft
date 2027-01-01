# Questions and problems

Every notice you have missed is in **Messages**, under the three dots at the top right.

## Starting

### The system warns about the program

The packages are not signed by a known developer yet. See
[Install CircuitCraft](getting-started.md#install-circuitcraft).

### No part libraries were found

Install KiCad, then press **Check again** on the start page. If your libraries are
elsewhere, add the folder under **Preferences**, **Libraries**. If KiCad was installed while the program ran, press
**Read again** there.

### ngspice was not found

The packages have it inside: keep the files of a package together. If you built CircuitCraft yourself, install ngspice, see
[Getting started](getting-started.md#install-what-it-works-with). If it is installed but not found, set the environment variable `NGSPICE_PATH` to
its program file and start CircuitCraft again.

## Schematic

### Two wires cross but are not connected

That is intended. End a wire on the other one to connect them.

### A pin is reported as open although a wire touches it

The end of the wire is beside the pin. Zoom in and draw it
again from the pin.

## Simulation

### The run fails or gives nonsense

Look for the note in the log first, then see
[When it does not run](simulation.md#when-it-does-not-run).

### Every AC result is zero

Give one source an **AC amplitude**, usually 1, under **Source value**.

### A part is ignored

It has no model. Select it in the schematic and press **Attach a model…**.

## Board

### A part does not arrive on the board

It has no footprint. Select it in the schematic and choose one, then press
**Update PCB**.

### The autorouter leaves nets open

**Show details** in the notice gives the reason. Usual ones: a rule that is wider than
the gap between two pads, a locked track in the way, or parts too close together. Move the parts, route the difficult
nets by hand, or use more layers.

### The board cannot be exported

The window says why: fill the zones with **Refill zones**, or fix what **Checks** lists.

### KiCad finds errors that CircuitCraft does not

KiCad judges a whole track where CircuitCraft judges the part inside a
stricter area. Look at each one. If you think it is a real error, report it.

## Assistant

### No agent is listed

Install one with the command that the panel shows, then press **Look again**. Or use a service with an API key.

### The service does not accept the key

Check that you copied all of it and that it belongs to this service. A subscription such as Claude Pro or ChatGPT Plus does
not include an API key; use its agent instead.

### The agent says it cannot read or write a file

Over MCP it reaches only the folders after `--allow-path`. See
[AI agents](ai-agents.md#any-agent-over-mcp).

## What it cannot do yet

- Altium's file formats, rigid-flex boards, parts inside the board
- Live prices and stock
- Windows and Linux are tested by programs, but hardly by people so far

## Report a problem

Write to the [issues page](https://github.com/ayazinteractive/CircuitCraft/issues). Say what you did, what you expected
and what happened, and give the version from **About CircuitCraft**. After a crash, that window also shows where the
**Crash logs** are. A log is on your computer only; read it before you attach it.

[Back to the guide](README.md)
