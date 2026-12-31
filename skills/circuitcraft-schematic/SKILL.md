---
name: circuitcraft-schematic
description: Draw a schematic in CircuitCraft over MCP - parts, wires, net names, child sheets and library parts.
---
# Drawing a schematic

Each line in a code block is one tool call: the tool, then its arguments. `$name = ` keeps the `id` from the reply (the
`clip` for `edit.copy`); replace `"$name"` with it in later calls. A designator (`"R1"`) or sheet name (`"Main"`) works in place
of an id. `find_commands {"query": "align"}` finds commands by words.

## Units

- Lengths are integers in nm; y points **down**. The grid is 1270000 nm (50 mil). Keep pins and wires on it.
- Angles are thousandths of a degree: 90 degrees is `90000`.

## Parts and wires

Built-in parts: `R C L V I GND VCC 1N4148 LED 2N3904 2N3906 NMOS OPAMP`. `R C L V I` have pin 1 at the top and pin 2 at
the bottom, 2 grid steps from the centre. Every circuit needs a `GND`.

```
search_parts {"query": "led"}
call_command {"id": "project.new"}
$v1 = call_command {"id": "schematic.place", "params": {"part": "V", "at": {"x": 0, "y": 0}, "value": "5"}}
$r1 = call_command {"id": "schematic.place", "params": {"part": "R", "at": {"x": 12700000, "y": 0}, "value": "330"}}
$gnd = call_command {"id": "schematic.place", "params": {"part": "GND", "at": {"x": 0, "y": 7620000}}}
call_command {"id": "schematic.connect", "params": {"from": "V1.1", "to": "R1.1"}}
call_command {"id": "schematic.connect", "params": {"from": "V1.2", "to": "#PWR1.1"}}
call_command {"id": "schematic.set_field", "params": {"id": "$r1", "key": "value", "value": "1k"}}
call_command {"id": "schematic.move", "params": {"id": "$r1", "to": {"x": 15240000, "y": 0}}}
```

- `schematic.net` connects any number of pins to a net by name, each with a short labelled wire, or a ground symbol for
  `GND`. It is the quickest way to draw a netlist and never touches another pin.
- `schematic.connect` draws a wire between two pins of the same sheet. Wires follow when a symbol moves.
- Points connect when they coincide or when an end lies on a wire. Two wires that cross do **not** connect; add
  `schematic.junction` at the crossing.
- A pin that is meant to stay open gets `schematic.no_connect {"pins": ["U1.13"]}`.

```
$c1 = call_command {"id": "schematic.place", "params": {"part": "C", "designator": "C1", "at": {"x": 30480000, "y": 0}, "value": "100n"}}
call_command {"id": "schematic.net", "params": {"name": "SUPPLY", "pins": ["C1.1"]}}
call_command {"id": "schematic.net", "params": {"name": "GND", "pins": ["C1.2"]}}
look {"what": "schematic"}
```

## Net names

A label belongs to a wire. Wires with the same label on one sheet are one net. `net.rename` changes all labels of the
net on that sheet; an empty name clears that wire only. Sheet and
port names must be unique and cannot contain `/`.

```
$out = call_command {"id": "schematic.wire", "params": {"path": [{"x": 15240000, "y": 2540000}, {"x": 20320000, "y": 2540000}], "net_name": "out"}}
call_command {"id": "net.list"}
```

## Child sheets

A child sheet is a box on its parent. A port on the edge of the box joins what touches it on the parent with the wire that
has the same label inside the child. Labels are local to a sheet; `GND` and `VCC` are global. A net that exists only in a
child is called `<sheet>/<label>`.

```
$load = call_command {"id": "schematic.sheet_add", "params": {"name": "Load", "at": {"x": 20320000, "y": 0}, "size": {"x": 12700000, "y": 7620000}}}
call_command {"id": "schematic.sheet_port", "params": {"sheet": "$load", "name": "in", "at": {"x": 20320000, "y": 2540000}}}
$r2 = call_command {"id": "schematic.place", "params": {"part": "R", "at": {"x": 0, "y": 0}, "value": "1k", "sheet": "$load"}}
$g2 = call_command {"id": "schematic.place", "params": {"part": "GND", "at": {"x": 0, "y": 5080000}, "sheet": "$load"}}
call_command {"id": "schematic.connect", "params": {"from": "R2.2", "to": "#PWR3.1"}}
$in = call_command {"id": "schematic.wire", "params": {"path": [{"x": 0, "y": -2540000}, {"x": -5080000, "y": -2540000}], "net_name": "in", "sheet": "$load"}}
call_command {"id": "net.rename", "params": {"sheet": "$load", "wire": "$in", "name": "in"}}
call_command {"id": "erc.run"}
```

The same circuit several times: `schematic.sheet_set {"sheet": "Load", "channels": 4}` turns one box into four channels, whose parts
are called `R2_Load1` to `R2_Load4`. A port named `Repeat(in)` gives each channel its own net, the bus `in[1..4]`
outside; any other port joins all of them. `channel.assign` gives one channel its own values, `board.copy_layout` copies the
finished layout of one to the others.

A bus is a wire named `D[0..7]`. `harness.set` groups different signals: a wire or port `FLASH{SPI}` then carries `FLASH.SCK` and so on.

```
call_command {"id": "harness.set", "params": {"name": "SPI", "members": ["SCK", "MOSI", "MISO", "CS"]}}
call_command {"id": "schematic.sheet_set", "params": {"sheet": "$load", "channels": 2}}
call_command {"id": "net.list"}
```

## Installed libraries

`library.search` also looks through the KiCad libraries on this computer; `installed_error` says why if it could not.
An id looks like `Device:R`. `schematic.place` takes it directly and copies the part into the project.
`library.footprints` lists what fits a part.

```
call_command {"id": "library.search", "params": {"query": "resistor", "limit": 5}}
call_command {"id": "library.footprints", "params": {"part": "Device:R", "query": "0603", "limit": 5}}
$lib = call_command {"id": "schematic.place", "params": {"part": "Device:R", "at": {"x": 45720000, "y": 0}, "value": "10k"}}
call_command {"id": "schematic.set_footprint", "params": {"ids": ["$lib"], "footprint": "Resistor_SMD:R_0603_1608Metric"}}
```

## Selections and the clipboard

Items are written as `{"Symbol": [sheet, id]}`, `{"Wire": [sheet, id]}`, `{"Footprint": id}` and so on. The examples use the
sample project, whose ids are fixed.

- `edit.move` keeps wires to the rest of the sheet attached. It fails with `blocked` when it would join or cut a net.
- `edit.copy` returns a `clip` that also works in another project. `edit.paste` gives new designators where one is taken and
  keeps net labels. `edit.duplicate` does both in one step.
- `edit.align` lines up boxes: `left right top bottom center_x center_y distribute_x distribute_y`.
- `schematic.annotate` numbers `R?` and duplicates (`missing`) or everything by position (`all`).

```
call_command {"id": "project.sample"}
call_command {"id": "edit.move", "params": {"items": [{"Symbol": ["00000000000000000000000000000001", "00000000000000000000000000000004"]}], "by": {"x": 2540000, "y": 0}}}
$clip = call_command {"id": "edit.copy", "params": {"items": [{"Symbol": ["00000000000000000000000000000001", "00000000000000000000000000000002"]}, {"Symbol": ["00000000000000000000000000000001", "00000000000000000000000000000004"]}]}}
call_command {"id": "edit.paste", "params": {"clip": "$clip", "at": {"x": 0, "y": 25400000}}}
call_command {"id": "edit.duplicate", "params": {"items": [{"Symbol": ["00000000000000000000000000000001", "00000000000000000000000000000003"]}], "by": {"x": 0, "y": 38100000}}}
call_command {"id": "edit.align", "params": {"items": [{"Symbol": ["00000000000000000000000000000001", "00000000000000000000000000000003"]}, {"Symbol": ["00000000000000000000000000000001", "00000000000000000000000000000004"]}], "how": "top"}}
call_command {"id": "schematic.annotate", "params": {"scope": "all", "order": "across"}}
call_command {"id": "schematic.set_fields", "params": {"ids": ["00000000000000000000000000000002", "00000000000000000000000000000004"], "fields": {"tolerance": "1%"}}}
call_command {"id": "schematic.replace", "params": {"find": "out", "with": "sense", "key": "net_name"}}
```

## Text, frame and title block

```
$note = call_command {"id": "schematic.shape", "params": {"kind": {"Text": {"at": {"x": 0, "y": -12700000}, "text": "Voltage divider", "height": 2540000, "rot": 0}}}}
call_command {"id": "schematic.set_paper", "params": {"sheet": "00000000000000000000000000000001", "paper": "A4"}}
call_command {"id": "project.set_info", "params": {"fields": {"revision": "B", "date": "2026-12-31"}}}
```

## Many steps at once

`batch` is all or nothing and a single undo step. The error names the failing step, counted from 0. A step cannot use an
id made by an earlier step of the same batch, but it can use the designator you gave there.

```
batch {"commands": [{"id": "schematic.place", "params": {"part": "C", "at": {"x": 30480000, "y": 15240000}, "value": "100n"}}, {"id": "schematic.place", "params": {"part": "LED", "at": {"x": 38100000, "y": 15240000}}}]}
call_command {"id": "edit.undo"}
```

## Your own part

`library.part_save` without `id` adds a part, with `id` it replaces one: wires follow moved pins, and the board changes only
on `board.update_from_schematic`. `describe_command` shows every field.

```
$sensor = call_command {"id": "library.part_save", "params": {"part": {"name": "Sensor", "prefix": "U", "pins": [{"number": "1", "name": "OUT", "at": {"x": 0, "y": 0}, "dir": 0, "kind": "Output"}], "drawings": [], "fields": {}}}}
```

`library.footprint_wizard` makes a footprint from the dimensions in the datasheet. Give the tolerances as ranges, read `assumed` in
the reply, and compare the pads with the land pattern of the datasheet: tell the user that you did, or that it is still to do.
`library.check` judges a part. `library.create` and `library.store` keep it for other projects, `library.compare` and
`library.update` bring later changes back.

Next: `skill_reference {"skill": "checking"}`, then `{"skill": "pcb"}`.
