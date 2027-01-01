# CircuitCraft specification

Status: draft, 2026-12-31. The [Open decisions](#11-open-decisions) must be approved before implementation starts.

## 1. Request

The project owner's requests:

1. Rewrite CircuitAI in Rust.
2. Make it like SolidCraft: the same UI style, the same design language. The UI library is `egui` (decided on 2026-12-31).
3. An ACP and an MCP service inside the application.
4. Draw schematics and design PCBs as in Altium Designer.
5. Autorouting support.
6. A description detailed enough for an army of agents to implement in parallel.

The program is English only: UI, comments, docs and commit messages.

## 2. Product

An engineer or maker starts from a blank page, draws the schematic, simulates it with ngspice, transfers the same design to
a PCB, places the parts, routes by hand or automatically, passes DRC and gets the manufacturing files. An agent can do all
of this too, with the same commands.

**Target platform:** macOS first (Apple silicon). The code stays portable, but Windows and Linux packages are not in the v1 scope.

### Scope

"Like Altium" is not a measurable goal by itself. For v1 it means:

| Area | In v1 | Not in v1 |
|---|---|---|
| Schematic | Multiple sheets, hierarchical sheets, net labels, power ports, buses, ERC, automatic annotation | Variants, multi-channel design |
| Library | Symbol + footprint + SPICE model in one part, reading KiCad libraries, simple symbol/footprint editor | Cloud part search, live stock/price |
| Simulation | Operating point, transient, AC (Bode), DC sweep, current playback | Monte Carlo, signal integrity |
| PCB | 2–8 copper layers, class-based rules, interactive push routing, copper pour, vias, diff pairs, length tuning | Rigid-flex, embedded components, microvia stackups |
| Autorouting | Whole board, selected nets or selected area; cancellable, a single undo step | Automatic placement (only rough clustering) |
| Output | Gerber X2, Excellon, BOM, pick-and-place, PDF, `.kicad_pcb` | ODB++, IPC-2581 |
| 3D | Board, copper, mask, silkscreen and box bodies | STEP bodies; for those the board is opened in SolidCraft |
| Agent | MCP (stdio + loopback HTTP), ACP chat panel, services with the user's API key | Our own model service or account |

Out of scope, and not to be added unless someone asks: plugin system, web/wasm build, cloud sync, accounts,
usage statistics, theme editor, 3D mouse, scripting language.

## 3. UI foundation and SolidCraft

**Decision:** the UI is written with `egui`/`eframe` 0.38 from crates.io (MIT/Apache, minimum Rust 1.95, `wgpu` 30).
`solidcraft-ui-kit` and the other SolidCraft crates are not taken as dependencies and are not copied into the project.

SolidCraft also uses `egui`, so the same look is achievable, but we write the components ourselves:

| Need | Source |
|---|---|
| Window, input, layout, text | `egui`, `eframe` |
| Table, SVG icons | `egui_extras` |
| Ribbon, Browser, tool panel, form rows, command search, chat | `cc-ui` (ours) |
| Colors, sizes, icons, fonts, text | `cc-look` (ours) |
| PCB and 3D drawing | `egui-wgpu` callback, `cc-canvas` |
| MCP server | `rmcp` 3.x (Apache-2.0, official SDK) |
| UI and image tests | `egui_kittest` |

`cc-ui` contains only the components that the screens actually use; we are not writing a general-purpose kit. Panels that
detach into separate windows and user-defined layouts are not in v1: panels open, close and change width.

**SolidCraft reference:** `https://github.com/tangency-labs/solidcraft`, commit
`b40b280d4d2a145b52efa123570e8d51fcc45ace` (0.78.0). Its code is `MIT OR Apache-2.0` and may be read. Token values are
taken as in §4.2; if a piece of code is adapted, its source and license are written at the top of the file. The icons, logo
and name are covered by `LICENSE-BRAND` and are **not used**: section 3a makes using the UI icons in another product subject
to written permission.

IBM Plex Sans and Mono are distributed under SIL OFL 1.1; they are taken from IBM's own distribution, with their license files.

## 4. Design language

Criterion: with CircuitCraft and SolidCraft open side by side, they must look like two products of the same family. The
values below are written once, in `cc-look`; no number or color is repeated anywhere else.

> The window layout changed after this was written: one toolbar of 40 points replaced the ribbon, and panels no longer
> cover the canvas. [DESIGN.md](DESIGN.md) describes the layout in use; colours, spacing and components below still hold.

### 4.1 Window layout

```
┌ app bar: icon · home · File · save · undo/redo · document tabs · … · Assistant · settings · help ┐
├ workspace     ┬ ribbon tabs ──────────────────────────────────────────────── command search [S] ─┤
│  switcher     │ large icon + name buttons; drop-down section names below                         │
├───────────────┴──────────────────────────────────────────────────────────────────────────────────┤
│ ┌ Browser ┐                         canvas                                     ┌ tool panel ───┐ │
│ │ tree    │            (panels float ON TOP of the canvas)                     │ form          │ │
│ └─────────┘                 ┌ navigation bar ┐                                 │ Cancel  Done  │ │
│                             └────────────────┘                                 └───────────────┘ │
├ bottom strip ────────────────────────────────────────────────────────────────────────────────────┤
```

| SolidCraft element | Component (`cc-ui`) | CircuitCraft equivalent |
|---|---|---|
| Workspace switcher | `WorkspaceSwitch` | Schematic, PCB, Simulate, Library |
| Ribbon | `Ribbon` | §4.3 |
| Browser | `Tree` | Schematic: sheets, components, nets. PCB: layers, components, nets, net classes, rules. The eye icon toggles visibility |
| Tool panel | `ToolPanel` | Part placement, routing, copper pour, autorouter… Cancel / Apply / Done unchanged |
| On-canvas value box | `CanvasField` | Track width, length, angle, position |
| History strip | `BottomStrip` | Sheets in Schematic, **layer tabs** in PCB, playback bar in Simulate. There is no parametric history, there is undo |
| Navigation bar | `NavBar` | Pan, zoom, fit, flip board, grid, single layer |
| Compass | `Compass` | Only in the 3D board view |
| Status pills | `StatusPill` | ERC/DRC count, unrouted connection count, "simulation stale" |
| Command search | `CommandSearch` | All commands, shortcut `S` |
| Start page | `StartPage` | Recent projects, samples |
| Assistant panel | `Chat` | §8 |

### 4.2 Tokens

The `dark()` and `light()` values in SolidCraft's `crates/theme/src/palettes.rs`. From the dark theme:

| Token | RGB | | Token | RGB |
|---|---|---|---|---|
| `app_bar`, `control_fill` | 28 31 38 | | `text` | 222 226 232 |
| `toolbar`, `panel`, `dialog_body` | 39 43 52 | | `text_dim` | 148 155 168 |
| `panel_header` | 47 52 62 | | `accent` | 58 136 238 |
| `border` | 63 69 82 | | `accent_soft`, `selected_bg` | 42 70 110 |
| `viewport_top/bottom` | 46 52 64 | | `warning` | 236 170 70 |
| `grid` / `grid_major` | 59 65 76 / 73 79 90 | | `error` | 240 100 96 |

The font is IBM Plex Sans; numbers and expressions use IBM Plex Mono. Body 12, label 12.5, button 13, title 14.
Control height 28, panel header 40, bottom button bar 48, form label 70, corner radii 4/6/8/10,
spacing 2–24. The light and dark themes have equal priority.

SolidCraft has no EDA-specific colors (copper layers, mask, silkscreen, ratsnest, error marker, net color, potential
scale). These are defined in `cc-look`, in a single `EdaTokens { dark, light }` structure. Layer colors have a contrast of
at least 3:1 with the canvas, and no information is conveyed by color alone (there is also a layer name and pattern).

### 4.3 Ribbon

The items in bold are the default large buttons.

| Workspace | Tab → sections |
|---|---|
| Schematic | **Draw**: Place (**Part**, **Power Port**, **Net Label**, Bus, Sheet) · Wire (**Wire**, **Junction**, No Connect) · Arrange (**Move**, **Rotate**, **Mirror**, Align) · Annotate (**Annotate**, Text, Shape). **Check**: **Run ERC**, Netlist. **Transfer**: **Update PCB** |
| PCB | **Layout**: Place (**Footprint**, **Via**, Keepout, Hole) · Board (**Outline**, **Stackup**, **Rules**) · Arrange. **Route**: Interactive (**Route**, **Diff Pair**, **Tune Length**) · Auto (**Autoroute**, Route Net, Route Area, Unroute) · Copper (**Pour**, Repour, Stitching). **Check**: **Run DRC**, Measure, Unrouted. **Output**: **Gerber**, Drill, BOM, Pick and Place, PDF, **Open in SolidCraft**. **3D** |
| Simulate | **Run**: **Run**, Stop, analysis type · Probe (**Voltage**, **Current**) · Plot (Waveform, Bode, Table) |
| Library | **Symbol**, **Footprint**, **Part**, Import KiCad |

### 4.4 Interaction

- A tool stays active until it is finished or `Esc` is pressed. The first `Esc` cancels the operation, the second leaves the tool.
- Cross-selection between schematic and PCB: a component or net selected in one is also highlighted in the other.
- The preview is live while dragging; releasing the mouse creates a single undo step.
- Shortcuts are the same for the same job in schematic and PCB: `W` wire/track, `P` part, `R` rotate, `X` mirror, `M` move,
  `V` via, `F` fit, `S` command search. All of them can be changed in Preferences.
- The window works at 1280×720 without clipping. (In the old version the settings panel was cut off in a narrow window.)
- Keyboard focus is visible; the accessibility tree is published through `egui`'s AccessKit support.

## 5. Schematic

**Connectivity rule** (exactly as in `CircuitAILegacy/src/circuit/contact.ts`):

1. Two things that share the same point are one node. A point is a pin position or a corner/end of a wire.
2. A point strictly inside another wire segment is one node with it (T connection).
3. Two wires that only cross are **not connected**. The exception is a manually placed `Junction`; a junction only joins.

Connectivity between sheets is added to these: power ports with the same name are global in the project, net labels are
local to the sheet; hierarchical pins connect to the port with the same name on the child sheet.

Other requirements:

- The shape of a wire belongs to the user. When a component moves, the wire end follows; the path is not regenerated.
- A net name is stored on the wire, not on the derived net id. A name that cannot be honored is reported.
- ERC covers all the old validation codes (`FindingCode`, `src/circuit/model.ts`) and the pin type matrix:
  output–output conflict, undriven input, unpowered power pin.
- Automatic annotation is stable: it does not change existing designators, it only fills in those that are `R?`.

**Transfer to PCB (`board.update_from_schematic`)** is diff-based: it first lists what will be added, removed and changed,
then applies it in a single undo step. Matching uses the **persistent component id**, not the designator; re-annotation does
not break the placement. A component without a footprint is reported as an error.

## 6. PCB

- **Rules:** clearance, track width (min/preferred/max), via diameter and drill, annular width, board edge, hole-to-hole,
  mask bridge, diff pair gap, length matching. Priority: net pair > net > net class > area > default.
- **DRC is a single engine.** `cc-drc::check` answers for the whole board, `cc-drc::clearance` for a single item. The
  interactive tool, the copper pour and the autorouter use that same second function.
- **Interactive routing:** 45° and free angle; walk-around, push and "show violation" modes; layer change with `V`;
  the width that the rule allows.
- **Copper pour:** a polygon with an assigned net, priority, thermal connection, island removal. It goes stale when a track
  changes and is marked so; manufacturing output cannot be produced with a stale pour.
- **Ratsnest:** the shortest tree between the unconnected parts of each net, live while moving.
- **Layer stackup:** name, type, thickness, dielectric constant. Manufacturing output and the 3D view use it.

## 7. Autorouter

Input: board, rules, scope (all / nets / area), settings. Output: proposed tracks and vias **plus** the list of what could
not be routed, with reasons. The router does not change the board itself; the `route.auto` command applies the result as a
single undo step.

| Stage | Method |
|---|---|
| 1. Preparation | Net ordering: diff pairs and short nets first, power nets last if there is a pour |
| 2. Search | A* on a multi-layer grid; cost: length, turns, vias, layer direction, congestion |
| 3. Resolution | Negotiated-congestion rip-up and reroute (PathFinder approach) |
| 4. Cleanup | Smoothing corners to 45°, removing unnecessary vias and segments |
| 5. Verification | The result goes through `cc-drc`. A track with a violation is **not** put in the proposal; the net counts as "not routed" |

- The same input and seed give the same result. Progress is published, it can be cancelled within 100 ms, and on
  cancellation the valid result so far is offered. Locked tracks are not touched.
- **Topola** (Rust, MIT, 0.1.3) is promising for topological routing, but is a "work in progress" in its own words. It is not
  the v1 foundation; it is evaluated as a separate experiment behind the `Router` trait.
- **Freerouting** is GPL-3.0: it is not embedded and its code is not read. For users who want it, Specctra DSN export / SES
  import is provided.

## 8. MCP and ACP

These are two separate things, and they point in opposite directions:

- **We are the MCP server.** The agent calls CircuitCraft's tools.
- **We are also an ACP agent.** For a service with an API key the agent is our own, `circuitcraft-cli agent` (`cc-llm`), so it
  passes the same gate. It has the MCP tools and nothing else.
- **We are the ACP client.** The application starts an agent that the user has already installed, such as Claude Code, Codex
  or OpenCode, as a child process, shows the chat in the panel and gives the session its own MCP server.

```
CircuitCraft window ──ACP, stdio──> agent process (the user's own account)
        ▲                                   │ session/new → mcpServers
        └── loopback + token + permission gate ── circuitcraft-cli mcp --connect 127.0.0.1:PORT
```

### 8.1 MCP

Run modes: `circuitcraft-cli mcp` (connects to the open application, runs headless if there is none), `--connect ADDR`,
`--headless`, `--http 127.0.0.1:PORT`. HTTP binds only to loopback, a Bearer token is required, a foreign `Host`/`Origin` is
rejected.

| Tool | Job |
|---|---|
| `find_commands`, `describe_command` | Command search and JSON schema |
| `call_command`, `batch` | Running commands. `batch` is all-or-nothing by default and supports `dry_run` |
| `inspect_project` | Sheets, components, nets, board, rules; `limit`/`offset` and a summary mode |
| `check` | ERC, DRC and schematic–PCB diff; structured findings |
| `simulate` | Runs the analysis, returns measurements |
| `autoroute` | Starts it; progress, result, cancel |
| `screenshot` | Schematic, PCB or 3D image. Works without a window too |
| `search_parts` | Library search |
| `open`, `save`, `export` | File operations, limited to the allowed folders |

The function of the old version's 15 tools (`place_component`, `connect`, `set_value`, `name_net`…) is kept as commands.
Rule: **an agent can do everything a human can do.** A test verifies that every command is reachable from MCP.
`skills/circuitcraft-{schematic,pcb,checking}/SKILL.md` are written for agents and served through the `skill_reference` tool.

### 8.2 ACP

- `cc-agent` speaks the protocol itself, version 1, without a crate. File system and terminal capabilities are not advertised.
- Agent discovery: `claude-agent-acp`, `codex-acp`, `opencode acp`. If one is not installed, the install command is shown; it
  is not installed.
- We hold no credentials of an agent. If sign-in is needed, its own method is shown. The key of a service is in the system's
  keychain, and goes only to our agent and only to the address of that service.
- Before a change the assistant's pointer goes to its place (`cc-app/src/pointer.rs`), at most 1.8 s for one request.
- **The permission gate** is ours, not the agent's: *Ask first* / *Make edits* (default) / *Do everything*. In plan mode no
  change is made. Overwriting and discarding unsaved changes always ask, except in *Do everything*.
- Each user message is a single undo step.
- Each message says what is open and selected. Buttons attach findings and pictures.
- No process starts while the panel is closed.

## 9. Simulation

ngspice is a separate process (47 is installed locally). Without it the editor works and the absence is stated clearly.
Behaviors to port from the old version (`CircuitAILegacy/server/ngspice.mjs`, `rawfile.mjs`,
`src/circuit/{emission,probes,playback}.ts`):

- If the deck contains `.control`, `.shell`, `.exec` or `.system`, it is **rejected**, not silently stripped. User and agent
  model text goes through this check too.
- The result is read from the binary rawfile. Cancelling terminates the process group.
- The current of every pin is recorded. Sign convention: current into the pin is positive.
- Playback shares the same time cursor in the schematic and the plots. When the design changes, the result becomes "stale".
- The pin order in the netlist is the simulator order declared by the part, not the drawing order.

## 10. Quality targets

The numbers are measured in a release build on an Apple silicon Mac with 12 cores and 36 GB of memory.

| Criterion | Target |
|---|---|
| Schematic pan/zoom, 300 components | frame time p95 ≤ 16 ms |
| PCB pan/zoom, 20,000 track segments | frame time p95 ≤ 16 ms |
| Interactive routing step | ≤ 16 ms |
| Full DRC, 20,000 track segments | ≤ 2 s |
| Net extraction, 300 components | ≤ 5 ms |
| Autoroute, op-amp preamp sample, 2 layers | 100% routed, 0 DRC violations, ≤ 10 s |
| Save–open | byte-for-byte the same file |

Cross-validation: the exported `.kicad_pcb` is opened with `kicad-cli pcb drc` (10.0.9 is installed locally) and compared with
our DRC; the Gerber output is compared by area with what `kicad-cli` produces from the same board. Simulation is tested with
the old version's analytical cases (RC, RL, LC, divider) at the same tolerances.

## 11. Open decisions

If there is no answer, work proceeds with the "Proposal" column.

| # | Decision | Proposal | Why |
|---|---|---|---|
| K1 | License to use | MIT OR Apache-2.0 | Compatible with the dependencies |
| K2 | Should the KiCad libraries be distributed with the application? | No, read them from the user's installation; the common parts are drawn by our own code (2027-01) | CC-BY-SA; brings attribution and share-alike obligations |
| K3 | File format | Text JSON, project folder | Readable diffs in Git |
| K4 | Icons | About 60 SVGs from scratch, with SolidCraft's line widths and sizes | Brand license; the alternative is asking the developers for written permission |
| K5 | Should old CircuitAI documents open? | No | The documents are in the browser (IndexedDB); export was never built |
| K6 | The name "CircuitCraft" | Do a name search before the first release | Avoid confusion with other products |
