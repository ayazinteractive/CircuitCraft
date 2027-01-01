# CircuitCraft guide

For people who know electronics and are new to this program. Words in bold are written exactly as in the program.
`Cmd` is `Ctrl` on Windows and Linux.

> [!WARNING]
> CircuitCraft is an early version. Before you order a board, open its files in an independent viewer and check them.
> [Before you order](outputs.md#before-you-order) says what to look at.

| Page | What it is about |
|---|---|
| [Getting started](getting-started.md) | Install, KiCad libraries, ngspice, and the way from an example to a folder of manufacturing files |
| [Schematic](schematic.md) | Place parts, connect them, check the drawing |
| [Parts and libraries](libraries.md) | Find a part, make your own, the footprint wizard |
| [Simulation](simulation.md) | Analyses, sweeps, Monte Carlo, measurements |
| [Board](board.md) | Placement, routing, rules, zones, vias, checks, currents |
| [3D and mechanics](mechanical.md) | Look at the finished board, measure it, hand it to mechanical design |
| [Outputs and panels](outputs.md) | Files for the manufacturer, and what to check first |
| [Channels and variants](channels-variants.md) | One drawing used many times, one board in several versions |
| [KiCad projects](kicad.md) | Open a KiCad project, and go back to KiCad |
| [AI agents](ai-agents.md) | The assistant panel with a subscription or an API key, its pointer, permissions, agents over MCP |
| [Keyboard shortcuts](shortcuts.md) | Every key |
| [Your files](files.md) | Where things are stored, and how to get work back |
| [Questions and problems](problems.md) | What to do when something does not work |

## The window

The five workspaces are in the middle of the top bar: **Schematic**, **PCB**, **Simulate**, **3D** and **Library**. They
show one project, so a change in one is there for the others.

- The bar below has the tools of the workspace. Rest the pointer on an icon to read its name and its key.
- The colored button at the right of that bar is the usual next step, such as **Update PCB** or **Run**.
- The panel on the right shows the properties of what you have selected.
- **Search** (`Cmd+K`) finds tools, commands, sheets, parts and nets by name. It is the quickest way to anything.
- **More**, the three dots at the top right, holds **Earlier saves**, **Messages** and **Keyboard shortcuts**.
- `Cmd+Z` takes back any change to the project. `Esc` leaves a tool.
