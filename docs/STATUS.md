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
- A child sheet can be used several times: `same_as` is another use of one drawing, `repeat` gives a box up to 64
  channels. `Project::resolved()` writes every use out; parts are called `U1_CH2`, nets `CH2/FB`. A port `Repeat(IN)` is
  the bus `IN[1..n]`. The rules are at the top of `crates/cc-model/src/channels.rs`.
- A port joins the wires of that name inside the child to whatever touches the port outside.
- Net classes and rules name board nets. When a drawing gets more channels, a class or rule that held in all of them
  reaches the new ones with the next board update; one given to some channels only stays that way.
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

The packages contain ngspice 47, built from its source without the parts under the GPL. With KiCad 10.0.9 and ngspice 47 on
macOS:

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
- A four-channel amplifier drawn once has the nets, the BOM and the operating point of the same circuit drawn flat.
- The Gerber and drill files of a panel are the single board, repeated and turned, by an independent reader.
- Design rules reach KiCad: with a looser area it reports no false clearance errors, with a stricter one it finds ours.
- Speed (release): 500 parts edit in milliseconds, 20,000 tracks draw in about 5 ms per frame, the 3D view of 2,000 parts
  in about 4 ms on the graphics card, a 32 MB KiCad board opens in 0.4 s.

## Limits of a simulation

One run may write 512 MB and use 2 GB of memory, all runs together 4 GB; a larger one stops and says what to change. When
CircuitCraft ends, however that happens, its ngspice processes and temporary folders go too (on Windows the folders go at the
next start if PowerShell is blocked). THD needs at least 5 periods for the Hanning, Hamming and Blackman windows and 10 for flat top.

## Where things are kept

| What | Where |
|---|---|
| Preferences, conversations with the assistant, recovery copies, earlier saves, logs | The preferences folder of the system, readable only by you |
| Your own part libraries (`.kicad_sym` and `.pretty`) | `~/Documents/CircuitCraft/Libraries`, or `CIRCUITCRAFT_LIBRARIES` |
| New projects | `~/Documents/CircuitCraft` |

A project is open in one window at a time. If another program, such as git or the CLI, changes its files meanwhile, the next
save says so and asks again before it replaces them. An assistant cannot replace a project with unsaved changes.

Nothing is sent anywhere, except by an assistant you connect: it talks to its own service. API keys are in the keychain of the
system under "CircuitCraft".

## First run with a real assistant

The assistant panel has only met a scripted agent and a scripted service so far. The addresses of the services were tried with a
wrong key. Look at these the first time:

1. Started from Finder, is the installed agent listed, and does it reach "Ready"? Signed out, does "Sign in" help?
2. Ask what is in the project. Does the agent use the CircuitCraft tools and not the files on disk?
3. With "Make edits", does the agent ask too many questions of its own?
4. Attach a picture of the board. Is it described correctly?
5. Press Stop during a long answer and during autorouting. Does it end within seconds?
6. Undo one answer, then ask again. Reopen the project. Does the agent know what happened?
7. Quit during an answer. Is an agent process left?

The file and terminal tools of the agent itself do not pass CircuitCraft's permission gate; its own settings rule them.

## Remaining work

1. The assistant panel has not been tried with a real ACP agent or a real key; see above. A service forgets the conversation
   when it is disconnected, and a conversation longer than the model can hold has to be started anew.
2. Windows, Linux and macOS packages are built and tried by GitHub: each starts, exports a board and shows its window.
   Nobody has used the Windows and Linux ones by hand.
3. On macOS a double click in Finder does not open a project: that needs `unsafe` code, which the project forbids so far.
   The macOS package is signed ad hoc, not notarized; the Windows package is not signed.
4. IPC-2581, ODB++ and panels are compared with the Gerbers by readers of our own, but no CAM program has opened them.
   The current schema of IPC-2581 could not be read. Distances to panel cuts are typical values: ask your manufacturer.
5. The footprint wizard follows IPC-7351 from memory and public summaries and matches KiCad's footprints closely. Its
   numbers have not been checked against the standard.
6. The built-in parts (`crates/cc-library/src/catalog`) carry no order numbers or datasheet links, and most ICs have no SPICE
   model. Pins and lands are compared with KiCad's by `cargo test -p cc-library compare -- --ignored --nocapture`; about 40
   parts have no counterpart there and are unchecked. The datasheets were not opened one by one.
7. Altium's own files (`.SchDoc`, `.PcbDoc`, `.SchLib`, `.PcbLib`) are not read; go through KiCad's importer.
8. No rigid-flex, embedded parts, or live stock and prices.
9. The last channel of a box cannot become a sheet of its own, and channels share one footprint and SPICE model.
10. LAPLACE sources with delays or roots, and FREQ tables, are refused with the reason, for ngspice cannot run them.
   Model cards with XSPICE parts are refused on purpose.
11. The current limits follow a published fit of the IPC-2152 chart, not the standard. Crosstalk is right to about a factor
    of 2. No eye diagram of a track, IBIS models or field solver.
12. The router does not know "match within x mm", only lengths from and to.
13. KiCad judges a whole track where we judge the part inside a stricter area; the note of the export names these areas.
13. Parts dragged very often leave some short track pieces behind.
