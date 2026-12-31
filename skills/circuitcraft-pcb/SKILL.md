---
name: circuitcraft-pcb
description: Lay out a board in CircuitCraft over MCP - placement, rules, routing, copper pours and export.
---
# Laying out a board

Each line in a code block is one tool call: the tool, then its arguments. `$name = ` keeps the `id` from the reply;
replace `"$name"` with that id in later calls. The examples use the sample project, whose ids are fixed.

Lengths are integers in nm (1 mm = 1000000) and y points **down**. Layers: `0` is the front copper, `31` the back copper, `1` to
`30` the inner ones. `inspect_project {"view": "rules"}` lists them. A designator works in place of a footprint's id.

## Transfer and placement

`board.update_from_schematic` adds, removes and renames footprints to match the schematic. New footprints land to the right of
the board; move them inside the outline. Run it again after every schematic change and read `changes`.

```
call_command {"id": "project.sample"}
call_command {"id": "board.update_from_schematic"}
call_command {"id": "board.outline", "params": {"width": 50000000, "height": 30000000}}
call_command {"id": "board.move", "params": {"id": "00000000000000000000000000000004", "to": {"x": 38000000, "y": 15000000}}}
call_command {"id": "board.rotate", "params": {"id": "R2"}}
inspect_project {"view": "board"}
look {"what": "board"}
```

Several items at once: `edit.move`, `edit.align`, `edit.copy` and `edit.paste` take footprints, tracks, vias, zones and board
shapes. The tracks on the pads of a moved part follow. A locked item refuses to move until `edit.lock` unlocks it.

```
call_command {"id": "edit.align", "params": {"items": [{"Footprint": "00000000000000000000000000000001"}, {"Footprint": "00000000000000000000000000000003"}], "how": "center_y"}}
call_command {"id": "edit.lock", "params": {"items": [{"Footprint": "00000000000000000000000000000001"}], "locked": true}}
```

In `inspect_project`, `box` is `[x0, y0, x1, y1]` of a part with its courtyard: boxes must not overlap. `look` shows what is not
routed in magenta and numbers the DRC findings; `region` zooms in until the pads show their nets.

## Four layers

Set the stack before routing. Copper ids rise from 0 over 1 and 2 to 31, with a dielectric between neighbours. Then pour ground
on an inner layer and the supply on the other.

```
call_command {"id": "board.stackup", "params": {"layers": [{"id": 0, "name": "F.Cu", "kind": "Copper", "thickness": 35000}, {"id": 100, "name": "Prepreg 1", "kind": "Dielectric", "thickness": 200000, "epsilon_r": 4.5}, {"id": 1, "name": "In1.Cu", "kind": "Copper", "thickness": 35000}, {"id": 101, "name": "Core", "kind": "Dielectric", "thickness": 1100000, "epsilon_r": 4.5}, {"id": 2, "name": "In2.Cu", "kind": "Copper", "thickness": 35000}, {"id": 102, "name": "Prepreg 2", "kind": "Dielectric", "thickness": 200000, "epsilon_r": 4.5}, {"id": 31, "name": "B.Cu", "kind": "Copper", "thickness": 35000}]}}
call_command {"id": "pour.create", "params": {"net": "GND", "layer": 1}}
```

## Several at once

`board.array` sets parts, vias or holes in a grid or a circle, `board.swap` exchanges two parts, `board.copy_layout` gives the
layout of one channel to the others, `board.dimension` draws a dimension that follows what it measures. `route.set` changes net,
width, layer or drill of tracks and vias in place, `route.connected` lists the copper that touches one piece. `pour.thermal`
puts vias under the exposed pad of a part. A reply with `stale_zones` asks for `pour.fill` before `check`.

`board.hole` places a mounting hole, `board.outline_path` sets any shape with cut-outs, `board.finish` the solder mask, the pads and
how vias are covered. `board.impedance` gives the width for a target impedance. After routing, `pour.stitch` joins ground zones with
vias and `route.teardrops` widens tracks at pads; fill again afterwards.

```
call_command {"id": "board.hole", "params": {"at": {"x": 3000000, "y": 3000000}, "drill": 3200000}}
call_command {"id": "board.impedance", "params": {"layer": 0, "width": 250000, "target": 50}}
call_command {"id": "board.finish", "params": {"mask": "green", "pads": "gold"}}
```

`panel.auto` picks a panel for a largest size, `panel.check` judges it, and `export.all` then writes it into `panel/`.

## Rules before copper

`rule.set` limits all nets, an area, a net or a pair; `class.set` limits a list of nets. Priority: pair, net, class, area,
all, built-in default. `width` is `[min, preferred, max]`, `via` is `[size, drill]`. Call them again with `id` to change one.

```
$power = call_command {"id": "class.set", "params": {"name": "Power", "nets": ["in"], "limits": {"width": [300000, 400000, 1000000]}}}
$all = call_command {"id": "rule.set", "params": {"name": "Spacing", "scope": "All", "limits": {"clearance": 200000}}}
call_command {"id": "class.set", "params": {"id": "$power", "name": "Power", "nets": ["in", "0"], "limits": {"width": [300000, 400000, 1000000]}}}
```

## Routing

Route by hand what matters, then let `autoroute` do the rest. Read `failed` in its reply: it lists the nets it could not finish.

```
autoroute {"seed": 1}
call_command {"id": "route.via", "params": {"at": {"x": 3000000, "y": 26000000}, "net": "0"}}
```

| Command | Parameters | Use |
|---|---|---|
| `route.track` | `layer, net, path, width?` | Lay copper exactly as given, without checking the rules |
| `route.push` | `layer, net, path, width?` | Lay a track and shove unlocked tracks and vias away |
| `route.pair` | `a, b, layer, path` | Two nets side by side along a centre line |
| `route.tune` | `net, length` | Lengthen a routed net with meanders |
| `route.unroute` | none | Remove all unlocked tracks and vias |

`route.push`, `route.pair` and `route.tune` change nothing when they cannot keep the rules; they fail with `no_route`.

## Pour, check, export

A pour covers the whole board. Any copper edit makes the fills stale, so fill last, then check.

```
$ground = call_command {"id": "pour.create", "params": {"net": "0", "layer": 31}}
call_command {"id": "pour.fill"}
call_command {"id": "drc.run"}
call_command {"id": "export.bom"}
call_command {"id": "export.gerber", "params": {"path": "out/gerber"}}
call_command {"id": "export.kicad_pcb", "params": {"path": "out/board.kicad_pcb"}}
call_command {"id": "project.save", "params": {"path": "out/project"}}
```

`export.all` writes everything a manufacturer needs into one folder, and refuses while `check` is not `clean`. Single files:
`export.step`, `export.pdf`, `export.pick_place`, `export.ipc2581`, `export.odb` and `export.ipc356`.

```
check {}
```

Writing over existing files fails with `exists`; pass `"overwrite": true` only when the user wants that.
