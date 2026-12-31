# Status

What works today and what remains, as of 2026-12-31. The target is in [SPEC.md](SPEC.md) and the comparison with Altium
Designer in [ALTIUM.md](ALTIUM.md); where names differ from [CONTRACTS.md](CONTRACTS.md), the code is right.

## World and connectivity

- Units are nm, y points down. The schematic grid is 1_270_000 nm (50 mil).
- Connectivity: a shared point, or a point strictly inside a wire segment. Crossing does not connect; `junctions` do.
- A wire whose name is a bus, such as `D[0..7]` or `{SDA SCL}`, groups its members: a wire that touches it and is
  named `D3` joins that member. The full rule is at the top of `crates/cc-net/src/bus.rs`.
- Units of one component share a designator. `Symbol.unit` 0 is the whole part, 1 is unit A.
- A hidden supply pin joins the net of its name on every sheet, and ERC says so.
- Ground: a single-pin part with `spice.nodes == ["0"]`; its net name is "0".
- Power port (VCC): single pin, prefix "#PWR"; its net name is the part name.
- Child sheets are used once. A port joins the wires of that name inside the child to whatever touches the port outside.
- Net labels are local to their sheet; ground and power ports are global. A net named only inside a child is called
  `<sheet>/<label>`; otherwise the parent's name wins.
- Net name priority: `wire.net_name` > power port > "N001"… (deterministic).

## Commands

The program is the list: `circuitcraft-cli commands` prints every id with its name, and `circuitcraft-cli commands <id>`
its parameters. Ids of things are 32-digit hex text; lengths are whole nm; a point is `{"x":..,"y":..}`; angles are in
thousandths of a degree.

An unknown parameter name is an error. Every command that makes a change is a single undo step; an error does not change
the project. Without `overwrite: true`, writing over an existing file fails with `exists`.

## Checked

With KiCad 10.0.9 and ngspice 47 on macOS:

- A board of 11 parts from KiCad's libraries, built only over MCP from an empty project to the output folder: ERC and DRC
  are clean, and `kicad-cli pcb drc` finds 0 unconnected items and no violations except unknown library names.
- 19 KiCad templates open with the same nets as `kicad-cli` gives, pin by pin (668 nets).
- Gerber, IPC-2581 and ODB++ copper, mask and paste differ from KiCad's own output by less than 0.02 mm² per layer.
- 7,253 of the 7,258 STEP files in KiCad's library load completely; 5 load partly.
- 146 random circuits simulate to the values of an independent solver.
- About 1,200 random editing sessions: undo, redo and the connectivity always agree. Random clicks, keys and drags over
  the whole app leave a valid project that saves, undoes and redoes.
- 24,000 random part moves and 2,300 random track and via drags cut no connection without saying so.
- Six boards with fine-pitch parts, among them an LQFP-64 and a BGA-100 at 0.8 mm, autoroute completely.
- A simulation deck passes an allow-list; about 40 ways to load code or read files through a model were refused.
- Speed (release): 500 parts edit in milliseconds, 20,000 tracks draw in about 5 ms per frame, a 32 MB KiCad board opens
  in 0.4 s.

## Remaining work

1. The assistant panel has not been tried with a real ACP agent.
2. Windows and Linux have not been tried by hand. CI builds and tests on macOS and Linux.
3. IPC-2581 and ODB++ have been compared with KiCad's files, but not opened in a CAM program.
4. Altium's own files (`.SchDoc`, `.PcbDoc`, `.SchLib`, `.PcbLib`) are not read; go through KiCad's importer.
5. No multi-channel design, rigid-flex, embedded parts, panels, live stock and prices, or signal integrity.
6. LAPLACE and FREQ sources fail in ngspice itself; model cards with XSPICE parts are refused on purpose.
7. A solder mask sliver check is missing.
8. Edits made by the assistant leave zones to be filled again by hand or by `pour.fill`.
9. Area rules and rules for one net are not written to `.kicad_pcb`, so KiCad checks those places with the board's limits.
10. The exposed pad of a QFN gets no thermal vias by itself; place them with `route.via`.
11. The autorouter leaves a net out completely if one of its pins cannot be reached, and it does not route differential
    pairs.
12. A part marked as not fitted in a `.kicad_pcb` that has no schematic counts as fitted, with a warning.
