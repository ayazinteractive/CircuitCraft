---
name: circuitcraft-checking
description: Prove that a CircuitCraft project is right over MCP - ERC, DRC, simulation, and reading large projects.
---
# Checking the work

Each line in a code block is one tool call: the tool, then its arguments. Write down what you expect, with numbers, before you
run a check. Report what still fails; a check you did not run is not a pass.

## Look first

`summary` replaces every list with its length. `limit` and `offset` page through the lists (symbols and wires of each sheet,
nets, footprints, tracks, vias, zones); `page.totals` has the full lengths and `page.more` says whether anything is left.

```
call_command {"id": "project.sample"}
inspect_project {"summary": true}
inspect_project {"limit": 2}
inspect_project {"limit": 2, "offset": 2}
call_command {"id": "net.list"}
```

## Rules

`check` runs ERC and DRC. Each finding has `code`, `severity`, `message`, `at` and `subjects`.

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

**An empty DRC does not mean the board is routed**: missing connections are not reported. Look at `failed` in the reply of
`autoroute`.

```
autoroute {}
check {}
```

## Simulation

Every electrical number comes from ngspice. Voltages are `v(<net>)`, pin currents `i(<designator>.<pin>)` into the pin, all in
lower case. `x` is the `axis` (time, frequency or the swept source). A result belongs to the circuit it ran on: run it again
after an edit.

```
simulate {"analysis": "Op"}
simulate {"analysis": {"Transient": {"step": 0.00001, "stop": 0.001, "start": 0}}}
simulate {"analysis": {"DcSweep": {"source": "V1", "from": 0, "to": 5, "step": 0.5}}}
simulate {"analysis": {"Ac": {"points_per_decade": 10, "from_hz": 10, "to_hz": 100000}}}
call_command {"id": "sim.deck", "params": {"analysis": "Op"}}
```

If ngspice is missing the call fails. Say so; do not estimate the result.

## Order of work

1. ERC without errors, and every net in `net.list` has the pins you meant.
2. Simulation within the limits you wrote down.
3. `board.update_from_schematic` returns no `changes`.
4. `autoroute` returns no `failed` nets, pours are filled, DRC is empty.
5. After each fix, start again from 1.
