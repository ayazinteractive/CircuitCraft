# CircuitCraft: rules for agents

CircuitCraft is a pure Rust desktop EDA application for schematic capture, SPICE simulation and PCB design.
The UI is written with `egui` and follows SolidCraft's design language. Agents drive the application over MCP; inside
the application there is a chat panel that works over ACP.

## Read first

| File | When |
|---|---|
| `docs/SPEC.md` | Always: what we build, what we do not build, the design language |
| `docs/CONTRACTS.md` | Before writing code: crate boundaries, data model, command contract |
| `docs/PLAN.md` | Before taking a work package: the files you own, dependencies, acceptance criteria |
| `docs/STATUS.md` | For the current state: implemented commands, what is done, remaining work |

The old version (TypeScript) is in the `../CircuitAILegacy` folder. Port its **behavior**, not its architecture.

## Non-negotiable rules

1. **Everything is a command.** A button, a shortcut, an MCP tool and a test all run the same command. Code that changes
   the model outside a command is rejected. A programmatic call never opens a dialog.
2. **The UI is built with `egui` + `cc-ui`.** `cc-app` takes windows, panels, forms and buttons from `cc-ui`; a missing
   component is written in `cc-ui`, not in `cc-app`. Colors, spacing and font sizes come from `cc_look::Tokens` and are
   never hard-coded.
3. **Do not depend on SolidCraft crates; do not use its icons, logo or name.** Its look is the reference. The icon
   artwork is under a separate brand license (`LICENSE-BRAND`, section 3a). Our own icons are in `cc-look`.
4. **GPL/LGPL/AGPL code is not copied, translated or read**: KiCad, Freerouting, LibrePCB, gEDA/pcb, Horizon.
   Published file format documentation may be read. `kicad-cli` is run only in tests, as a separate process.
   ngspice goes into the packages as a program of its own, without its GPL parts (`packaging/ngspice.sh`).
5. **Length is `Nm(i64)`.** The model has no floating-point coordinates. Intersection and contact decisions are made with
   integers; cross products are `i128`.
6. **Single source of truth.** Connectivity is computed only in `cc-net`, the clearance rule only in `cc-drc`. The router,
   the canvas and MCP call these and do not write their own copy.
7. **Every electrical number comes from ngspice.** The result of an old run is never shown without being marked "stale".
8. **No panics.** `unwrap`, `expect`, `panic!` and `unsafe` are forbidden outside test code. File and agent input is hostile.
9. **English only.** The whole program is in English: UI, comments, docs and commit messages.
10. **Report bad news.** A missing engine, an unresolved net or an unrouted track is reported explicitly; a result that
    looks plausible but is wrong is never drawn.

## Parallel work

- Touch only the files in your work package. `docs/CONTRACTS.md` and the root `Cargo.toml` belong to the integrator;
  if they need a change, stop and ask for it with the reason.
- Work in your own worktree, on the branch `wp/<number>-<name>`.
- Done means: `cargo fmt --check`, `cargo clippy -p <crate> --all-targets -- -D warnings` and `cargo test -p <crate>`
  passed **and** the package's acceptance criteria were shown with their output. UI packages also attach screenshots.
- Do not build the whole workspace, build only your own crate (`-p`).

## Commit

Commits are made with the project owner's identity. No Claude attribution is added (no `Co-Authored-By`, no "Generated with").
