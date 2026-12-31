# Status

What works today and what remains, as of 2026-12-31. The target is in [SPEC.md](SPEC.md); where the command names here
differ from [CONTRACTS.md](CONTRACTS.md), this file describes what is implemented.

## World and connectivity

- Units are nm, y points down. The schematic grid is 1_270_000 nm (50 mil).
- Connectivity: a shared point, or a point strictly inside a wire segment. Crossing does not connect; `junctions` do.
- Ground: a single-pin part with `spice.nodes == ["0"]`; its net name is "0".
- Power port (VCC): single pin, prefix "#PWR"; its net name is the part name.
- Child sheets are used once. A port joins the wires of that name inside the child to whatever touches the port outside.
- Net labels are local to their sheet; ground and power ports are global. A net named only inside a child is called
  `<sheet>/<label>`; otherwise the parent's name wins.
- Net name priority: `wire.net_name` > power port > "N001"… (deterministic).

## Commands

The source is `crates/cc-engine/src/table.rs`. Ids are 32-digit hex text; lengths are integer nm;
Pt = `{"x":..,"y":..}`; Angle is in thousandths of a degree. `?` marks an optional parameter.

| id | parameters → reply |
|---|---|
| `project.new` | {} |
| `project.sample` | {} (divider) |
| `project.open` | {path} |
| `project.save` | {path, overwrite?} |
| `project.inspect` | {} → full summary |
| `edit.undo`, `edit.redo` | {} |
| `edit.delete` | {items:[Item]} (the serde form of `Item`: Symbol, Wire, Footprint, Track, Via or Zone) |
| `schematic.place` | {part:name, at:Pt, rot?, designator?, value?, sheet?} → {id, designator} |
| `schematic.move` | {id, to:Pt} |
| `schematic.rotate`, `schematic.mirror` | {id} |
| `schematic.wire` | {path:[Pt], net_name?, sheet?} → {id} |
| `schematic.connect` | {from:"R1.1", to:"D1.1"} → {id} (L-shaped wire) |
| `schematic.set_field` | {id, key, value} (including "value" and "designator") |
| `schematic.junction`, `schematic.no_connect` | {at:Pt, sheet?} |
| `schematic.unmark` | {at:Pt, sheet?} (removes a junction or no-connect mark) |
| `schematic.sheet_add` | {name, at:Pt, size?:Pt, parent?} → {id} |
| `schematic.sheet_set` | {sheet, name?, at?:Pt, size?:Pt} (ports follow the box) |
| `schematic.sheet_port` | {sheet, name, at:Pt} (on the edge of the box) |
| `schematic.port_delete` | {sheet, name} |
| `net.rename` | {sheet, wire, name} (an empty name clears this wire's label) |
| `rule.set` | {id?, name, scope:Scope, limits:Limits} → {id} |
| `rule.delete`, `class.delete` | {id} |
| `class.set` | {id?, name, nets:[name], limits:Limits} → {id} |
| `net.list` | {} → {nets} |
| `erc.run`, `drc.run` | {} → {findings} |
| `board.update_from_schematic` | {} → {changes:[..]} |
| `board.outline` | {width, height} |
| `board.move` | {id, to:Pt} |
| `board.rotate`, `board.flip` | {id} |
| `route.track` | {layer:int, net?, path:[Pt], width?} |
| `route.via` | {at:Pt, net?} |
| `route.auto` | {nets?:[name], seed?} → {tracks, vias, failed:[[net, reason]]} |
| `route.unroute` | {} |
| `route.push` | {layer:int, net?, path:[Pt], width?} → {ids, moved} (shoves other nets aside) |
| `route.pair` | {a, b, layer:int, path:[Pt]} → {ids} (path is the centre line) |
| `route.tune` | {net, length} → {length} |
| `pour.create` | {net, layer:int} (from the board edge) |
| `pour.fill` | {} |
| `sim.deck` | {analysis?:Analysis} → {deck} |
| `sim.run` | {analysis?:Analysis} → {axis, x, vectors, phase} |
| `library.search` | {query} → {parts:[{id, name, pins}]} |
| `library.import_kicad` | {path} |
| `library.part_save` | {id?, part:Part} → {id} |
| `export.gerber` | {path (folder), overwrite?} |
| `export.kicad_pcb` | {path (file), overwrite?} |
| `export.bom` | {} → {csv} |

An unknown parameter name is an error. Every command that makes a change is a single undo step; an error does not change
the project. Without `overwrite: true`, writing over an existing file fails with `exists`.

## Current status

Everything in the v1 scope of `SPEC.md` has a working first version except the items below.

Checked on 2026-12-31 with KiCad 10.0.9 and ngspice 47:

- A two-sheet circuit built only over MCP simulates to the hand-calculated value, autoroutes, and gives 0 violations and
  0 unconnected items in `kicad-cli pcb drc`.
- Copper, mask, paste and edge layers differ from KiCad's own plots by at most 0.0025 % of the board area. An independent
  parser reads every Gerber file without errors.
- A dense board (30 parts, 40 nets, 2 layers) autoroutes completely with 0 new DRC findings in about 0.5 s (release).
- 20,000 tracks: full DRC in about 0.1 s, board canvas in about 3.4 ms per frame (release, GPU time not measured).

## Remaining work

1. The assistant panel has not been tried with a real ACP agent.
2. IBM Plex is not bundled; the app uses egui's default fonts.
3. CI has only been checked as YAML until its first run.
4. Not in the app yet: editable area rules, keepout and hole tools, stackup editor, buses, align, copy and paste, PDF
   output, Specctra DSN/SES, an MCP screenshot tool.
5. Library editor: no courtyard tool, no pad rotation, SPICE cards are edited line by line.
6. Text on copper and mask layers is not written to Gerber.
7. A running ratsnest or project save cannot be cancelled.
8. Windows and Linux have not been tried by hand.
