<h1 align="center">CircuitCraft</h1>

<p align="center">
  <strong>Schematic capture, SPICE simulation and PCB layout in one native Rust app.</strong><br>
  Every action is a command, so an AI agent can do anything you can.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/status-early%20version-orange" alt="Status: early version">
  <img src="https://img.shields.io/badge/Rust-2024-b7410e?logo=rust" alt="Rust 2024">
  <img src="https://img.shields.io/badge/UI-egui-3a88ee" alt="UI: egui">
  <img src="https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-67ac09" alt="Licence: MIT OR Apache-2.0">
</p>

![A four-layer USB microcontroller board in the PCB workspace](docs/images/pcb.png)

> [!WARNING]
> CircuitCraft is an early version. Before you order a board, open its output files in an independent viewer and check
> them.

## What it does

- **Libraries:** more than 400 common parts are built in: transistors, capacitors, regulators, op-amps, logic, sensors,
  microcontrollers, USB and screw terminals. With KiCad installed, its libraries are there too. A part is placed with its
  footprint, its 3D model and, where there is one, its SPICE model. Draw your own symbols, let the wizard make a
  footprint from the datasheet's dimensions, and keep both in libraries of your own.
- **Schematic:** sheets inside sheets, one sheet drawn once and used for many channels, buses, parts in several units, design
  variants, signal harnesses, electrical rule checks, and a parts table that copies to and from a spreadsheet.
- **Simulation:** operating point, transient, AC, DC sweep, noise and FFT on a real
  [ngspice](https://ngspice.sourceforge.io/) engine, with sweeps over one or two values, Monte Carlo runs, saved measurements, and a search for the value that
  reaches a goal.
- **PCB:** push routing, differential pairs, length tuning, zones, via stitching, teardrops, stackup with impedance, net
  classes and area rules, checked in the background as you work. Move a part and its tracks follow.
- **Power and signals:** voltage drop and current in tracks, vias and zones, solved on the real copper, and estimates of
  impedance, skew and crosstalk.
- **Placement:** new parts arrive in groups that follow the schematic, and automatic placement gives you a starting point.
- **Autorouter:** routes boards with fine-pitch parts such as an LQFP-64 or a BGA-256 completely. It can be cancelled, and nets it
  cannot route are reported with the reason.
- **3D view:** the finished board with the real bodies of its parts, drawn on the graphics card. Measure, and check heights and
  collisions.
- **Output:** one button writes a folder with Gerber X2, drill, paste, IPC-2581, ODB++, IPC-D-356, STEP, pick and place,
  BOM, PDF drawings and `.kicad_pcb` with its design rules, for one board or for a panel.
- **Your work is safe:** unsaved work is copied every two minutes and offered after a crash, and earlier saves can be opened
  again.
- **KiCad projects:** open one directly. What cannot be carried over is listed.
- **AI agents:** a built-in MCP server, and an assistant panel for Claude, ChatGPT and other models. You
  see its pointer work on the sheet and the board.

| Schematic | Simulation |
|---|---|
| ![A selected resistor in the schematic and its properties](docs/images/schematic.png) | ![DC sweep of a diode circuit with cursors](docs/images/simulate.png) |

![3D view of the same board with the real bodies of its parts](docs/images/board3d.png)

## Getting started

The [user guide](docs/guide/README.md) explains everything step by step.

**[Download it](https://github.com/ayazinteractive/CircuitCraft/releases/latest)** for macOS, Windows or Linux. The simulator
is included. The packages are not signed, so your system warns at the first start.

To build it yourself you need [Rust](https://rustup.rs), and an installed [ngspice](https://ngspice.sourceforge.io/) for
simulation. The libraries of an installed [KiCad](https://www.kicad.org) give you thousands of parts. CircuitCraft is developed on
macOS with Apple silicon; the tests also run on Linux and Windows.

```bash
brew install ngspice
```

```bash
git clone https://github.com/ayazinteractive/CircuitCraft.git && cd CircuitCraft
```

```bash
cargo run --release -p circuitcraft
```

The start page opens three examples, your projects and KiCad projects:

1. Open **LED blinker**, go to **Simulate** and press **Run**: the two transistors switch each other.
2. Open **Blinker board**, the same circuit as a finished board, and look at it in **PCB** and **3D**.
3. In **PCB**, open the **Output** tab and press **Export for manufacturing**. You get one folder with everything a
   manufacturer needs.

| Key | Schematic | PCB |
|---|---|---|
| `Cmd+K` | Search commands, parts and nets | Search commands, parts and nets |
| `P` | Place a part | |
| `W` | Wire | |
| `T` | | Track |
| `V` | | Via |
| `R` | Rotate | Rotate |
| `X` | Mirror | |
| `F` | Fit to view | Flip to the other side |
| `B` | | Fill zones |
| `Esc` | Back to the select tool | Back to the select tool |

These are the defaults; you can change them under **Preferences**.

## Use it from an AI agent

Build the command-line tool:

```bash
cargo build --release -p circuitcraft-cli
```

Then add it to any MCP client:

```json
{
  "mcpServers": {
    "circuitcraft": {
      "command": "/path/to/CircuitCraft/target/release/circuitcraft-cli",
      "args": ["mcp", "--allow-path", "/path/to/your/projects"]
    }
  }
}
```

The agent searches for parts, runs commands, checks, simulates and routes. It can look at a picture of the schematic or the
board, and it reads short guides on how to do things well. It can only read and write files in its working folder and the
folders you allow, and it must say so explicitly to overwrite a file.

`circuitcraft-cli commands` lists every command, and `circuitcraft-cli commands <id>` shows its parameters.

The **Assistant** panel in the app works on the project you have open. It takes a Claude or ChatGPT subscription through the
agent of its maker ([Agent Client Protocol](https://agentclientprotocol.com)), an API key of Claude, OpenAI, Gemini, OpenRouter
and others, or a local model. It knows what you have selected, its own pointer shows each change, and you choose whether it
asks first, makes edits, or does everything. See the [guide](docs/guide/ai-agents.md). The panel has been tested with a simulated
agent and service, not yet with real ones.

![The assistant places a part on the sheet](docs/guide/images/assistant-pointer.png)

## How it is built

One rule shapes the code: the project changes only through commands. Buttons, shortcuts, the CLI and MCP all run the
same ones.

| Layer | Crates |
|---|---|
| Foundation | `cc-geom` (integer nanometre geometry), `cc-model` (project and file format) |
| Rules | `cc-net` (connectivity, ERC), `cc-drc` (design rules) |
| Work | `cc-spice`, `cc-route`, `cc-pour`, `cc-kicad`, `cc-library`, `cc-step`, `cc-fab`, `cc-si` |
| Commands | `cc-engine` (commands, undo, permissions), `cc-mcp`, `cc-agent`, `cc-llm` |
| Interface | `cc-look`, `cc-ui`, `cc-canvas`, `cc-app` |

Projects are saved as plain JSON files, so they work well with git. Run the tests with:

```bash
cargo test --workspace
```

Design documents: [specification](docs/SPEC.md), [interface](docs/DESIGN.md), [contracts](docs/CONTRACTS.md) and
[comparison with Altium Designer](docs/ALTIUM.md).

## Not there yet

- A trial of the assistant panel with a real agent or service
- Testing by hand on Windows and Linux
- Altium's own file formats, rigid-flex, live stock and prices
- Signed packages

The full list is in [`docs/STATUS.md`](docs/STATUS.md).

## Licence

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

The interface follows the design language of [SolidCraft](https://github.com/tangency-labs/solidcraft) and uses its
colour values (MIT OR Apache-2.0). The icons are original. CircuitCraft is an independent project and is not affiliated
with or endorsed by SolidCraft or KiCad.
