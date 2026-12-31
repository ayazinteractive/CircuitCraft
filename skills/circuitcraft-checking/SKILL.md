---
name: circuitcraft-checking
description: Prove that a CircuitCraft project is right over MCP - ERC, DRC, simulation, and reading large projects.
---
# Checking the work

Each line in a code block is one tool call: the tool, then its arguments. Write down what you expect, with numbers, before you
run a check. Report what still fails; a check you did not run is not a pass.

## Look first

`look` shows a sheet or the board as an image; findings are numbered in it. `inspect_project` gives a short form; `view` picks one
part in full (`schematic`, `nets`, `board`, `copper`, `rules`), `of` some designators, `summary` only counts. Lists stop at 100
rows: `page.more` says whether anything is left, `limit` and `offset` read on.

```
call_command {"id": "project.sample"}
inspect_project {"summary": true}
inspect_project {"view": "nets"}
inspect_project {"of": ["R1"]}
look {"what": "schematic"}
inspect_project {"limit": 2}
inspect_project {"limit": 2, "offset": 2}
call_command {"id": "net.list"}
```

## Rules

`check` runs ERC and DRC and counts `unrouted` connections. `clean` is true if there is no error, nothing is unrouted and the board
matches the schematic; read the warnings too. At most 8 findings of a kind are listed, the rest is counted in `not_listed`.

```
check {}
```

| Code | Usual cause |
|---|---|
| `no-ground` | No `GND` symbol, so there is no simulation either |
| `floating-pin`, `single-pin-net` | Missing wire, or a wire end that is off the grid. Intended: `schematic.no_connect` |
| `missing-value` | R, C, L, V or I without a value |
| `conflicting-net-names` | Two labels on one net |
| `short`, `clearance` | Copper of two nets touches or is too close |
| `zone-unfilled` | Copper changed after the fill: run `pour.fill` |

`unrouted_first` names the open nets. `board_differs` says what `board.update_from_schematic` would change.

```
autoroute {}
check {}
```

## Simulation

Every electrical number comes from ngspice. Voltages are `v(<net>)`, pin currents `i(<designator>.<pin>)` into the pin, all in
lower case. The reply has the figures of each curve: `min`, `max`, `mean`, `hz` (from crossings of the middle), and for `Ac`
`minus_3db_hz` (relative to the largest value). Name curves in `vectors`; `points` returns that many samples of each. A result belongs to the circuit it ran on: run it again
after an edit.

```
simulate {"analysis": "Op"}
simulate {"analysis": {"Transient": {"step": 0.00001, "stop": 0.001, "start": 0}}}
simulate {"analysis": {"DcSweep": {"source": "V1", "from": 0, "to": 5, "step": 0.5}}}
simulate {"analysis": {"Ac": {"points_per_decade": 10, "from_hz": 10, "to_hz": 100000}}, "vectors": ["v(out)"], "points": 5}
call_command {"id": "sim.deck", "params": {"analysis": "Op"}}
```

Parts without a model are skipped, and `warnings` names them. `schematic.set_model` gives a part a model from text or a file; a
source for `Ac` needs `AC 1`, for example `.subckt GEN P N`, `V1 P N DC 0 AC 1`, `.ends` on the input connector.

`measure.set` keeps a figure in the project; every later run reports it. `sim.sweep` varies one part, `sim.monte_carlo` all of
them within the field `tolerance` (else R 1 %, C 10 %, L 20 %). Judge a design by its worst run, not by the nominal one.
`sim.set_analysis` stores the analysis that the window shows and that a run without one uses.

```
call_command {"id": "measure.set", "params": {"name": "Output", "kind": "max", "signal": "v(out)"}}
call_command {"id": "sim.set_analysis", "params": {"analysis": {"Transient": {"step": 0.00001, "stop": 0.001, "start": 0}}}}
call_command {"id": "sim.monte_carlo", "params": {"analysis": {"Transient": {"step": 0.00001, "stop": 0.001, "start": 0}}, "runs": 20, "seed": 1}}
call_command {"id": "sim.sweep", "params": {"analysis": "Op", "vary": "R1", "from": 1000, "to": 10000, "points": 4}}
```

If ngspice is missing the call fails. Say so; do not estimate the result.

## Currents and fast signals on the board

`pi.set` says where current enters and leaves a net; `pi.drop` then solves its copper: the voltage at each load, and tracks and
vias near their current limit. Set the ground net too, or the return path is not counted. `si.report` estimates impedance, delay,
stubs and crosstalk with formulas: good for finding a mistake, not a proof.

```
call_command {"id": "pi.set", "params": {"net": "in", "sources": [{"pad": "V1.1", "volts": 5}], "loads": [{"pad": "R1.1", "amps": 0.1}]}}
call_command {"id": "pi.drop"}
call_command {"id": "si.report", "params": {"nets": ["out"]}}
```

## Order of work

1. ERC without errors, and every net in `net.list` has the pins you meant.
2. Simulation within the limits you wrote down.
3. `board.update_from_schematic` returns no `changes`.
4. `autoroute` returns no `failed` nets, pours are filled, DRC is empty.
5. After each fix, start again from 1.
