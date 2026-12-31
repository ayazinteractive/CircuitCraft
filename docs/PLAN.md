# Parallel implementation plan

## Army rules

- **One agent first, then the army.** Nobody starts before WP-0 is finished and in `main`; parallel work without the
  contracts as compiling code produces pieces that do not fit together.
- **File ownership is strict.** Each package writes only to its own directory. The root `Cargo.toml` and `docs/` belong to
  the integrator. WP-0 creates all crate skeletons, so nobody touches the root file.
- **Integration at the end of each wave.** The integrator merges the branches in order, runs all tests and verifies the gate
  personally. An agent saying "done" does not count as evidence.
- **At most 5 agents at a time.** The `cargo check` output
  alone of a tree containing `egui` + `wgpu` was measured at 725 MB; a test build is larger, and every worktree needs its own
  `target` directory. **Before each wave, check that at least 60 GB is free.** When a wave ends, the worktrees and `target`s
  are deleted.
- `[profile.dev] debug = "line-tables-only"`, `debug = false` for dependencies.

## Waves

```
Wave 0   WP-0 skeleton ───────────────────────────────────────────┐ (one agent)
Wave 1   WP-1 geom+model │ WP-2 look │ WP-3 agent │ WP-4 spice │ WP-18 ui
Wave 2   WP-5 net+drc │ WP-6 kicad │ WP-7 engine │ WP-9 canvas    │
Wave 3   WP-8 mcp+cli │ WP-10 shell+schematic UI │ WP-11 route │ WP-12 pour+fab
Wave 4   WP-13 PCB UI │ WP-14 simulation UI │ WP-15 chat UI │ WP-16 3D
Wave 5   WP-17 end to end, performance, packaging ────────────────┘ (one agent)
```

Gate: a wave does not close until the gate criterion below has been demonstrated.

| Wave | Gate |
|---|---|
| 0 | The empty application opens: a shell with the SolidCraft look, two themes, one sample command runs from MCP |
| 1 | The sample project is saved and opens byte-for-byte the same; ngspice passes the old analytical cases |
| 2 | The netlists of the old sample circuits are equivalent to the old version's; a KiCad footprint is read and drawn |
| 3 | An agent, using only MCP, draws the divider circuit, simulates it, transfers it to the PCB, autoroutes it and gets Gerbers |
| 4 | A human does the same job using only the UI |
| 5 | Every target in the SPEC §10 table has been measured and reported |

## Work packages

### WP-0 · Skeleton (one agent)

**Owns:** root files, all crate skeletons, `tests/layers.rs`

- Git repository, `rust-toolchain.toml` (1.99.1, installed locally), workspace, lints (`unsafe_code = "forbid"`, clippy
  `unwrap_used`, `expect_used`, `panic` forbidden; allowed in tests).
- `cc_look::Tokens` is defined here with its dark and light values; WP-2 and WP-18 both build on it.
- The types in CONTRACTS §2–4 become compiling code; the bodies are empty skeletons.
- The smallest window: app bar, ribbon, Browser, bottom strip, temporary icons.

**Acceptance:** `cargo test --workspace` passes; dark and light screenshots of the window are placed side by side with
SolidCraft's.

### WP-1 · Geometry and model

**Owns:** `crates/cc-geom`, `crates/cc-model` · **Depends on:** WP-0

- Integer predicates (the equivalents of those in `segment.ts` and `contact.ts`), spatial index with `rstar`, polygon boolean
  and offset with `i_overlay`. An arc is split into segments with an error of at most 1 µm.
- Unit parsing: `10k`, `4k7`, `1mm`, `50mil`, `0.1"`. The old `units.test.ts` cases are ported.
- CONTRACTS §5 file format, atomic save, hostile input tests.

**Acceptance:** a round trip gives the same bytes; corrupt and truncated files give an error instead of a panic; no overflow at
the ±1 m limit.

### WP-2 · Look

**Owns:** `crates/cc-look` · **Depends on:** WP-0

- About 60 original SVGs: `viewBox 0 0 64 64`, strokes 2.55 / 4.25 / 5.6, round caps. SolidCraft SVGs are not copied or
  traced. They are tinted with the theme color and loaded with `egui_extras`.
- IBM Plex Sans/Mono (with the OFL files), `EdaTokens` dark/light, English text catalog, application icon.

**Acceptance:** an icon gallery image in both themes; the contrast test passes the SPEC §4.2 thresholds.

### WP-18 · Shared components

**Owns:** `crates/cc-ui` · **Depends on:** WP-0

- The components in the SPEC §4.1 table; also form rows (expression, choice, checkbox, color), menu, confirmation dialog,
  notification and data table. A component takes plain data and returns the user's choice; it knows nothing about the model or
  commands.
- `cargo run -p cc-ui --example gallery`, which shows all components.

**Acceptance:** `egui_kittest` image tests of the gallery in both themes; every component can be used with the keyboard alone;
no clipping at 1280×720; no non-token color in any component, including `Compass` and `Chat` (tested by scanning the source).

### WP-3 · Agent client

**Owns:** `crates/cc-agent` · **Depends on:** WP-0

- SPEC §8.2: ACP client, agent discovery, process group management, chat state, permission gate. No UI.
- The permission gate is written as an `Effect` × permission mode × plan mode table, and every cell is tested.
- Test agent: a scripted fake ACP process (streaming, tool call, permission request, crash, sign-in required).

**Acceptance:** a full round with the fake agent; no leftover process after cancellation or when the window closes; in plan mode
`Edit` is always rejected.

### WP-4 · Simulation

**Owns:** `crates/cc-spice` · **Depends on:** WP-0 (takes the net list as a type, does not wait for `cc-net`)

- All of SPEC §9. Source: `emission.ts`, `spiceElement.ts`, `probes.ts`, `playback.ts`, `ngspice.mjs`, `rawfile.mjs`.
- `.include` and `.lib` can read files only from the allowed folders.

**Acceptance:** the analytical and device cases in `tests/solver` pass at the same tolerance; a deck containing `.control` is
rejected; a 300-component rawfile is read in ≤ 20 ms; cancelling ends the ngspice process.

### WP-5 · Connectivity and DRC

**Owns:** `crates/cc-net`, `crates/cc-drc` · **Depends on:** WP-1

- SPEC §5 connectivity rule, hierarchy, net names, ERC; ratsnest; schematic–board diff.
- SPEC §6 rules. Clearance query at interactive speed, using the spatial index.

**Acceptance:** the old `contact`, `nets`, `netNames` and `junction` tests are ported and pass; every DRC rule has a "passes
exactly at the limit, fails 1 nm short" test; the SPEC §10 times are met.

### WP-6 · KiCad

**Owns:** `crates/cc-kicad` · **Depends on:** WP-1

- Reading `.kicad_sym` and `.kicad_mod`, writing `.kicad_pcb`, writing Specctra DSN, reading SES. Only from published format
  documentation (rule 4).
- Local installation: `/Applications/KiCad/KiCad.app/Contents/SharedSupport/{symbols,footprints}`. If it is missing, the user
  chooses a folder.

**Acceptance:** the entire local footprint library is read without a panic, and those that cannot be read are counted with their
reasons; the written board opens with `kicad-cli pcb drc`.

### WP-7 · Engine

**Owns:** `crates/cc-engine` · **Depends on:** WP-1; calls the other crates through CONTRACTS §3

- Session, undo, grouping, job manager and all commands except `view.*`.
- Commands of the crates that arrive in Wave 3 (`route`, `pour`, `fab`) are first registered with their schemas and return a
  "not available yet" error; the integrator connects the bodies at the Wave 3 gate.

**Acceptance:** a schema, success and error test for every command; after an error the project is byte-for-byte the same; random
command sequence → undo all → initial state.

### WP-8 · MCP and command line

**Owns:** `crates/cc-mcp`, `apps/circuitcraft-cli`, `skills/` · **Depends on:** WP-7

- The SPEC §8.1 tools and modes, the application bridge, three skill documents.

**Acceptance:** every registered command can be called from MCP (automated test); requests without a token, with a foreign
`Origin` or from outside loopback are rejected; the scenario in the Wave 3 gate runs as an automated test.

### WP-9 · Canvas

**Owns:** `crates/cc-canvas` · **Depends on:** WP-1, WP-2

- Schematic drawing (`epaint`), PCB drawing (instanced drawing with `wgpu`), shared pan/zoom, hit testing, snapping,
  plot and Bode drawing. It takes the model as input and returns "what was clicked"; it does not change the model.
- Windowless drawing: the `screenshot` tool uses the same code.

**Acceptance:** golden image tests in both themes; the SPEC §10 frame times; the old `snap`, `axis` and `decimate` behaviors.

### WP-10 · Shell and schematic UI

**Owns:** `crates/cc-app/src/{shell,schematic,library,prefs}`, `apps/circuitcraft` · **Depends on:** WP-7, WP-9, WP-18

- SPEC §4.1, §4.3 and §4.4: window, ribbon, Browser, command search, Preferences, start page; the Schematic and
  Library workspaces. Empty connection points for the Wave 4 modules `pcb`, `simulate`, `chat` and `board3d`.

**Acceptance:** the divider circuit is drawn with the keyboard and with the mouse; no control is clipped at 1280×720; screenshots
in both themes.

### WP-11 · Routing

**Owns:** `crates/cc-route` · **Depends on:** WP-5

- Interactive routing (walk-around, push, 45°, via), diff pair, length tuning and the SPEC §7 autorouter.

**Acceptance:** the result contains no DRC violation in any test; same seed, same result; cancels within 100 ms; the op-amp preamp
criterion; on an unsolvable board, a list of failures with reasons instead of wrong tracks.

### WP-12 · Copper pour and manufacturing

**Owns:** `crates/cc-pour`, `crates/cc-fab` · **Depends on:** WP-5

- Thermals, island removal, priority; Gerber X2, Excellon, BOM, pick-and-place, PDF.

**Acceptance:** the fill passes DRC; the Gerber area deviates from the `kicad-cli` output by at most 0.1%; exporting with a stale
fill is rejected.

### WP-13 · PCB UI

**Owns:** `crates/cc-app/src/pcb` · **Depends on:** WP-10, WP-11, WP-12

- PCB workspace, layer strip, routing tools, rules and layer stackup, autoroute panel, DRC list,
  cross-selection.

**Acceptance:** the 2-layer sample board is completed using only the UI; autoroute progress, cancellation and the single undo step
are demonstrated.

### WP-14 · Simulation UI

**Owns:** `crates/cc-app/src/simulate` · **Depends on:** WP-10, WP-4

- Analysis form, waveform, Bode, table, probe, current playback on the schematic, "stale result" state.

**Acceptance:** playback shows the same moment in the schematic and the plot; when the design changes, the old result is marked; a
clear message when ngspice is missing.

### WP-15 · Chat UI

**Owns:** `crates/cc-app/src/chat` · **Depends on:** WP-10, WP-3, WP-8

- Panel with `cc_ui::Chat`; agent selection, sign-in, permission prompts, attaching the selection and images.

**Acceptance:** with the fake agent, one request changes the circuit and is reverted with a single undo. A trial with a real agent
uses the project owner's account, so it is done only with the owner's approval.

### WP-16 · 3D view

**Owns:** `crates/cc-app/src/board3d` · **Depends on:** WP-10, WP-12

- Board, copper, mask, silkscreen, box bodies; with `egui-wgpu` and `cc_ui::Compass`. "Open in SolidCraft" opens the written
  `.kicad_pcb` in SolidCraft (SolidCraft imports this format).

**Acceptance:** images of both sides of the sample board; holes and board cutouts are correct; the file opens in SolidCraft.

### WP-17 · Integration (one agent)

- Human and agent scenarios end to end, SPEC §10 measurements, macOS package, third-party license list.

**Acceptance:** the Wave 5 gate.

## Agent task template

> Read `CircuitCraft/CLAUDE.md`, `docs/SPEC.md`, `docs/CONTRACTS.md` and the **WP-N** section of `docs/PLAN.md`.
> Implement WP-N on the branch `wp/N-name`. Write only to the paths in the "Owns" line. Run each acceptance criterion and
> report its output; if any fails or was not tried, say so explicitly. If a contract change is needed, do not make it, report it.

## Risks

| Risk | Mitigation |
|---|---|
| Writing the components from scratch delays the UI | WP-18 starts in the first wave; only the components in use are written |
| Plain `egui` does not look like SolidCraft | Side-by-side image comparison at the WP-0 and WP-18 gates |
| Autorouter quality | The criterion is real sample boards; a failed net is reported honestly; DSN/SES is the escape route |
| Interactive push routing is harder than expected | Walk-around mode is delivered first, push is a separate commit |
| Disk and build time | 5-agent limit, building with `-p`, cleanup at the end of each wave |
| Breaking changes between `egui` versions | The version is pinned; an upgrade is a separate job |
