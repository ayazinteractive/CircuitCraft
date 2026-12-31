<h1 align="center">CircuitCraft</h1>

<p align="center">
  <strong>Schematic capture, SPICE simulation and PCB layout in one native Rust app.</strong><br>
  Every action is a command, so an AI agent can do anything you can.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/status-early%20draft-orange" alt="Status: early draft">
  <img src="https://img.shields.io/badge/Rust-2024-b7410e?logo=rust" alt="Rust 2024">
  <img src="https://img.shields.io/badge/UI-egui-3a88ee" alt="UI: egui">
  <img src="https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-67ac09" alt="Licence: MIT OR Apache-2.0">
</p>

![PCB workspace with an autorouted board and a ground pour](docs/images/pcb.png)

> [!WARNING]
> CircuitCraft is an early draft. Do not send its Gerber files to a manufacturer without checking them in an
> independent viewer first.

## What it does

- **Schematic:** multi-sheet drawings with parts, wires, net names and electrical rule checks. Things that touch are
  connected; wires that only cross are not.
- **Simulation:** operating point, transient, AC and DC sweep on a real [ngspice](https://ngspice.sourceforge.io/) engine.
- **PCB:** live ratsnest, push routing, differential pairs, length tuning, copper pours with thermal reliefs, net classes
  and design rules, checked in the background as you work.
- **3D view:** the finished board with mask, silkscreen, holes and part bodies.
- **Library:** draw your own symbols and footprints, or import KiCad's.
- **Autorouter:** grid-based A* with rip-up and reroute. It runs in the background and can be cancelled. Nets it cannot
  route are reported with the reason.
- **Output:** Gerber X2, Excellon drill files, solder paste, BOM and `.kicad_pcb`.
- **AI agents:** a built-in MCP server, and an assistant panel that connects to a coding agent you already use.

| Schematic | Simulation |
|---|---|
| ![Schematic workspace](docs/images/schematic.png) | ![Transient simulation of a diode clipper](docs/images/simulate.png) |

![3D view of the board](docs/images/board3d.png)

## Getting started

You need [Rust](https://rustup.rs) and, for simulation, ngspice. CircuitCraft has only been tested on macOS with Apple
silicon so far.

```bash
brew install ngspice
```

```bash
git clone https://github.com/ayazinteractive/CircuitCraft.git && cd CircuitCraft
```

```bash
cargo run -p circuitcraft
```

The app opens with a small sample circuit. To take it all the way to a board:

1. In **Simulate**, press **Run** to see the waveforms.
2. In **PCB**, open **Route** and press **Autoroute**.
3. Press **Pour GND**, then **Fill**, and run the check under **Check**.
4. Export from **Output**.

| Key | Schematic | PCB |
|---|---|---|
| `W` | Wire | |
| `T` | | Track |
| `P` | Part picker | |
| `V` | | Via |
| `R` | Rotate | Rotate |
| `X` | Mirror | |
| `F` | Fit to view | Flip side |
| `Esc` | Select tool | Select tool |
| `S` | Search commands | Search commands |

## Use it from an AI agent

Build the command-line tool:

```bash
cargo build -p circuitcraft-cli
```

Then add it to any MCP client:

```json
{
  "mcpServers": {
    "circuitcraft": {
      "command": "/path/to/CircuitCraft/target/debug/circuitcraft-cli",
      "args": ["mcp", "--allow-path", "/path/to/your/projects"]
    }
  }
}
```

The agent gets ten tools for finding and running commands, inspecting the project, checking, simulating, autorouting and
reading short guides. It can only read and write files in its working folder and the folders you allow, and it must ask
explicitly to overwrite a file.

The **Assistant** panel in the app speaks the [Agent Client Protocol](https://agentclientprotocol.com). Its agent works
on the project you have open, and you choose whether it asks first, makes edits, or does everything. This panel has been
tested with a simulated agent, not yet with a real one.

## How it is built

One rule shapes the code: the project changes only through commands. Buttons, shortcuts, the CLI and MCP all run the
same ones.

| Layer | Crates |
|---|---|
| Foundation | `cc-geom` (integer nanometre geometry), `cc-model` (project and file format) |
| Rules | `cc-net` (connectivity, ERC), `cc-drc` (design rules) |
| Work | `cc-spice`, `cc-route`, `cc-pour`, `cc-kicad`, `cc-fab` |
| Commands | `cc-engine` (commands, undo, permissions), `cc-mcp`, `cc-agent` |
| Interface | `cc-look`, `cc-ui`, `cc-canvas`, `cc-app` |

Projects are saved as plain JSON files, so they work well with git. Run the tests with:

```bash
cargo test --workspace
```

Design documents: [specification](docs/SPEC.md), [contracts](docs/CONTRACTS.md) and [plan](docs/PLAN.md).

## Not there yet

- Keepout, stackup and area rule editing, copy and paste, and PDF output
- A trial of the assistant panel with a real agent
- Testing on Windows and Linux

The full list is in [`docs/STATUS.md`](docs/STATUS.md).

## Licence

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

The interface follows the design language of [SolidCraft](https://github.com/tangency-labs/solidcraft) and uses its
colour values (MIT OR Apache-2.0). The icons are original. CircuitCraft is an independent project and is not affiliated
with or endorsed by SolidCraft or KiCad.
