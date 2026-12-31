# Status

What works today and what remains, as of 2026-12-31. The target is in [SPEC.md](SPEC.md); where the command names here
differ from [CONTRACTS.md](CONTRACTS.md), this file describes what is implemented.

## World and connectivity

- Units are nm, y points down. The schematic grid is 1_270_000 nm (50 mil).
- Connectivity: a shared point, or a point strictly inside a wire segment. Crossing does not connect; `junctions` do.
- Ground: a single-pin part with `spice.nodes == ["0"]`; its net name is "0".
- Power port (VCC): single pin, prefix "#PWR"; its net name is the part name.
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
| `schematic.junction` | {at:Pt} |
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
| `pour.create` | {net, layer:int} (from the board edge) |
| `pour.fill` | {} |
| `sim.deck` | {analysis?:Analysis} → {deck} |
| `sim.run` | {analysis?:Analysis} → {axis, x, vectors, phase} |
| `library.search` | {query} → {parts:[{id, name, pins}]} |
| `library.import_kicad` | {path} |
| `export.gerber` | {path (folder), overwrite?} |
| `export.kicad_pcb` | {path (file), overwrite?} |
| `export.bom` | {} → {csv} |

An unknown parameter name is an error. Every command that makes a change is a single undo step; an error does not change
the project. Without `overwrite: true`, writing over an existing file fails with `exists`.

## Current status

Done: agent bridge to the open project and permission gate, MCP folder limits, `overwrite` confirmation, net name
transfer, marking fills stale, zone/keepout/hole/via DRC, silkscreen text and solder paste, background jobs and
cancellation, `Pin.dir`.

`kicad-cli pcb drc` (sample board, both sides filled, one GND via): 0 errors, 0 unconnected, 1 `silk_overlap` warning.
Without the via, the bottom pour stays connected to a single pad and KiCad reports `starved_thermal`; our DRC does not
detect this.

## Remaining work

1. The router does not know the `hole-to-hole` and `via-size` rules while routing; only `drc.run` catches them.
2. DRC: no diff pair gap or length matching. In pours, a `Scope::Area` rule is read only at corner points.
3. No trial with a real ACP agent has been done. The commands of one agent message are not grouped into a single undo step.
4. The Gerber output has not been opened in a third-party viewer. Ş, İ, µ and Ω appear as boxes on the silkscreen.
5. On a large board, `drc.run`, the ratsnest and net extraction run on the UI thread.
6. Missing: hierarchical sheet ports, push routing, diff pair, 3D, the Library screen, Preferences.
7. Labels overlap in the schematic (1N4148 and R2); some text is not in the text catalog; IBM Plex is not loaded.
