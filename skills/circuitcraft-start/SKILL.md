---
name: circuitcraft-start
description: The whole way from an empty CircuitCraft project to manufacturing files over MCP, as one worked example.
---
# From nothing to manufacturing files

Read this first. Each line in a code block is one tool call: the tool, then its arguments. Lengths are integers in nm
(1 mm = 1000000), y points **down**, 90 degrees is `90000`. A designator or sheet name works wherever a command takes an id.

## 1. Find the parts

`search_parts` needs every word to match, so use few: `"AP2112K-3.3"`, `"USB_C Receptacle"`. The `id` goes into
`schematic.place`; `footprint` is what the symbol asks for, empty if you have to choose with `library.footprints`.

```
search_parts {"query": "NE555", "limit": 3}
call_command {"id": "library.footprints", "params": {"part": "Device:R", "query": "R_0603", "limit": 3}}
```

## 2. Place the parts and connect them by net name

Give your own designators, so that later steps can name the parts. The reply lists each part's pins by number and name.
Leave 12 grid steps (15240000 nm) around small parts and more around large ones. `schematic.net` adds a labelled wire at
every pin and a ground symbol for `GND`. Pins that stay open on purpose get
`schematic.no_connect {"pins": ["U1.13", "U2.NC"]}`.

```
call_command {"id": "project.new"}
batch {"commands": [{"id": "schematic.place", "params": {"part": "Connector_Generic:Conn_01x02", "designator": "J1", "at": {"x": 0, "y": 0}, "value": "5V"}}, {"id": "schematic.place", "params": {"part": "Device:R", "designator": "R1", "at": {"x": 25400000, "y": 0}, "value": "1k"}}, {"id": "schematic.place", "params": {"part": "Device:LED", "designator": "D1", "at": {"x": 40640000, "y": 0}, "rot": 90000, "value": "Red"}}]}
batch {"commands": [{"id": "schematic.net", "params": {"name": "VIN", "pins": ["J1.1", "R1.1"]}}, {"id": "schematic.net", "params": {"name": "LED", "pins": ["R1.2", "D1.A"]}}, {"id": "schematic.net", "params": {"name": "GND", "pins": ["J1.2", "D1.K"]}}]}
batch {"commands": [{"id": "schematic.set_footprint", "params": {"ids": ["R1"], "footprint": "Resistor_SMD:R_0603_1608Metric"}}, {"id": "schematic.set_footprint", "params": {"ids": ["D1"], "footprint": "LED_SMD:LED_0603_1608Metric"}}, {"id": "schematic.set_footprint", "params": {"ids": ["J1"], "footprint": "Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical"}}]}
check {}
inspect_project {"view": "nets"}
look {"what": "schematic"}
```

Compare the nets with what you meant: ERC cannot know that two nets were not supposed to be one.

## 3. Simulate

Installed parts have no model until you give one; a connector can carry the supply. `nodes` names the symbol pin for each
model pin in order.

```
call_command {"id": "schematic.set_model", "params": {"id": "J1", "card": ".subckt SUPPLY P N\nV1 P N DC 5\n.ends", "nodes": ["1", "2"]}}
call_command {"id": "schematic.set_model", "params": {"id": "D1", "card": ".model LEDR D(IS=1e-18 N=1.8 RS=2)"}}
simulate {"analysis": "Op", "vectors": ["v(led)", "i(r1.1)"]}
```

## 4. Board

New parts land beside the board. `board.place` makes a first placement; then move what matters yourself. `box` of `inspect_project {"view": "board"}` is `[x0, y0, x1, y1]` of a part with its
courtyard: keep boxes apart and inside the outline. Put decoupling capacitors at the supply pins and the crystal at its pins.

```
call_command {"id": "board.update_from_schematic"}
call_command {"id": "board.outline", "params": {"width": 20000000, "height": 12000000}}
call_command {"id": "board.place"}
batch {"commands": [{"id": "board.move", "params": {"id": "J1", "to": {"x": 5000000, "y": 6000000}}}, {"id": "board.move", "params": {"id": "R1", "to": {"x": 11500000, "y": 6000000}}}, {"id": "board.move", "params": {"id": "D1", "to": {"x": 16000000, "y": 6000000}}}]}
autoroute {}
call_command {"id": "pour.create", "params": {"net": "GND", "layer": 31}}
call_command {"id": "pour.fill"}
check {}
look {"what": "board"}
```

## 5. Files

`clean: true` in `check` is what `export.all` asks for. It writes Gerber, drill, BOM, pick and place, PDF, IPC-2581, ODB++ and
a KiCad board into the folder. File commands reach only the folders the server was started for.

```
call_command {"id": "project.save", "params": {"path": "out/blinker"}}
call_command {"id": "export.all", "params": {"path": "out/blinker-files"}}
```

## Changes later

Edit the schematic, then `board.update_from_schematic`, place what is new, `route.unroute`, `autoroute`, `pour.fill`, `check`.

- Another part in place of one: `schematic.swap {"id": "U2", "part": "Regulator_Linear:AMS1117-3.3", "nets": {"VI": "VBUS", "VO": "3V3"}}`.
  Pins with the same name keep their net; `open_pins` in the reply names what is left.
- Another size: `board.outline`; pours that covered the board follow. Move the parts, then route again.
- A version without some parts: `variant.set`, then `variant.assign` with `fitted: false`, then `variant.activate`. BOM and
  pick and place follow the active variant; the copper stays.

More: `skill_reference` with `schematic`, `pcb` or `checking`.
