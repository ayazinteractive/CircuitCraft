---
name: circuitcraft-schematic
description: Draw a schematic in CircuitCraft over MCP - parts, wires, net names, child sheets and library parts.
---
# Drawing a schematic

Each line in a code block is one tool call: the tool, then its arguments. `$name = ` keeps the `id` from the reply;
replace `"$name"` with that id in later calls.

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

- `schematic.connect` draws a wire between two pins of the same sheet. Wires follow when a symbol moves.
- Points connect when they coincide or when an end lies on a wire. Two wires that cross do **not** connect; add
  `schematic.junction` at the crossing.
- A pin that is meant to stay open gets `schematic.no_connect` at its position.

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
call_command {"id": "schematic.connect", "params": {"from": "R2.2", "to": "#PWR2.1"}}
$in = call_command {"id": "schematic.wire", "params": {"path": [{"x": 0, "y": -2540000}, {"x": -5080000, "y": -2540000}], "net_name": "in", "sheet": "$load"}}
call_command {"id": "net.rename", "params": {"sheet": "$load", "wire": "$in", "name": "in"}}
call_command {"id": "erc.run"}
```

## Many steps at once

`batch` is all or nothing and a single undo step. The error names the failing step, counted from 0. A step cannot use an
id made by an earlier step of the same batch.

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

Next: `skill_reference {"skill": "checking"}`, then `{"skill": "pcb"}`.
