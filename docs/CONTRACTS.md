# Contracts

The boundaries are fixed here so that parallel agents can work without waiting for each other. WP-0 turns them into
compiling code; after that the code is authoritative and this file is updated together with it. Only the integrator changes it.

## 1. Crates and dependency direction

Each crate may depend only on rows **above** its own. No crate other than `cc-app` may depend on `eframe`, and no crate
other than `cc-look`, `cc-ui`, `cc-canvas` and `cc-app` may depend on `egui`. `tests/layers.rs` checks this with
`cargo metadata`.

| Layer | Crate | Responsibility |
|---|---|---|
| 1 | `cc-geom` | `Nm`, point, box, segment, arc, polygon, spatial index, polygon boolean and offset |
| 2 | `cc-model` | Project, schematic, board, library and rule types; file reading/writing |
| 3 | `cc-net` | Connectivity extraction, net names, ERC, ratsnest, schematic–board diff |
| 3 | `cc-drc` | Clearance query and full DRC |
| 4 | `cc-spice` | Netlist, ngspice process, rawfile, playback |
| 4 | `cc-route` | Interactive routing and autorouter |
| 4 | `cc-pour` | Copper pour |
| 4 | `cc-kicad` | Reading KiCad symbols/footprints, writing `.kicad_pcb`, DSN/SES |
| 4 | `cc-fab` | Gerber, Excellon, BOM, pick-and-place, PDF |
| 5 | `cc-engine` | Session, command registry, undo/redo, long jobs |
| 6 | `cc-mcp` | MCP tools, bridge to the application |
| 6 | `cc-agent` | ACP client, permission gate, chat state (no UI) |
| 6 | `cc-look` | `Tokens`, `EdaTokens`, icons, fonts, text catalog |
| 7 | `cc-ui` | Shared components on `egui`: ribbon, tree, panel, form, menu, command search, chat |
| 7 | `cc-canvas` | Schematic, PCB, plot and 3D drawing; hit testing |
| 8 | `cc-app` | Shell, workspaces, panels, dialogs |
| 9 | `apps/circuitcraft`, `apps/circuitcraft-cli` | Entry points |

## 2. Core types

All types in the model are `Clone + Debug + PartialEq + Serialize + Deserialize`. Ids are UUIDv7 and are never reused. Maps
are `BTreeMap`; this makes the file and the results deterministic.

```rust
use std::collections::BTreeMap;

/// Nanometer. The same unit as KiCad; 50 mil = 1_270_000, an integer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Nm(pub i64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pt { pub x: Nm, pub y: Nm }
/// Thousandths of a degree, [0, 360_000).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Angle(pub i32);

macro_rules! ids { ($($n:ident),*) => { $(
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct $n(pub u128);
)* } }
ids!(SheetId, SymbolId, WireId, PartId, FootprintId, TrackId, ViaId, ZoneId, ShapeId, ClassId, RuleId, AnalysisId);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LayerId(pub u16);
/// On the board a net is identified by its name: a derived id changes with edits, the name does not.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NetName(pub String);

pub struct Project {
    pub format: u32,
    pub name: String,
    pub root: SheetId,
    pub sheets: BTreeMap<SheetId, Sheet>,
    pub board: Option<Board>,
    /// Copies of the parts in use: the project opens without the library too.
    pub parts: BTreeMap<PartId, Part>,
    pub classes: BTreeMap<ClassId, NetClass>,
    pub rules: BTreeMap<RuleId, Rule>,
    pub analyses: BTreeMap<AnalysisId, Analysis>,
}

// --- Schematic ---
pub struct Sheet {
    pub name: String,
    pub symbols: BTreeMap<SymbolId, Symbol>,
    pub wires: BTreeMap<WireId, Wire>,
    pub junctions: Vec<Pt>,
    pub no_connects: Vec<Pt>,
    pub children: Vec<SheetRef>,
    pub shapes: BTreeMap<ShapeId, Drawing>,
}
pub struct SheetRef { pub sheet: SheetId, pub at: Pt, pub size: Pt, pub ports: Vec<(String, Pt)> }
pub struct Symbol {
    pub part: PartId,
    pub designator: String,
    pub at: Pt,
    pub rot: Angle,
    pub mirror: bool,
    pub fields: BTreeMap<String, String>,
    pub spice_override: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PinRef { pub symbol: SymbolId, pub pin: String }
pub struct Wire {
    pub path: Vec<Pt>,
    /// Which pin to follow when it moves. This is NOT connectivity; connectivity comes from geometry.
    pub from: Option<PinRef>,
    pub to: Option<PinRef>,
    pub net_name: Option<String>,
}

// --- Library ---
pub struct Part {
    pub name: String,
    pub prefix: String,
    pub pins: Vec<Pin>,
    pub drawings: Vec<Drawing>,
    pub footprint: Option<Footprint>,
    pub spice: Option<SpiceModel>,
    pub fields: BTreeMap<String, String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinKind { Input, Output, Bidirectional, Passive, PowerIn, PowerOut, OpenCollector, NoConnect }
/// `dir`: points from the connection point away from the body.
pub struct Pin { pub number: String, pub name: String, pub at: Pt, pub dir: Angle, pub kind: PinKind }
pub struct SpiceModel {
    pub element: char,
    /// The simulator's pin order. "0" is fixed ground, "@S" means the net of pin S.
    pub nodes: Vec<String>,
    pub card: Option<String>,
}
pub struct Footprint { pub name: String, pub pads: Vec<Pad>, pub drawings: Vec<Drawing>, pub height: Nm }
pub enum PadShape { Round, Rect, Oval, RoundRect { radius: Nm }, Polygon(Vec<Pt>) }
pub struct Pad {
    pub number: String, pub at: Pt, pub rot: Angle, pub size: Pt,
    pub shape: PadShape, pub drill: Option<Drill>, pub layers: Vec<LayerId>,
}
pub struct Drill { pub size: Pt, pub plated: bool }

// --- Board ---
pub struct Board {
    pub layers: Vec<Layer>,
    pub outline: Vec<Drawing>,
    pub footprints: BTreeMap<FootprintId, Placed>,
    pub tracks: BTreeMap<TrackId, Track>,
    pub vias: BTreeMap<ViaId, Via>,
    pub zones: BTreeMap<ZoneId, Zone>,
    pub drawings: BTreeMap<ShapeId, Drawing>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind { Copper, Dielectric, Mask, Paste, Silk, Fab, Courtyard, Edge, User }
pub struct Layer { pub id: LayerId, pub name: String, pub kind: LayerKind, pub thickness: Nm, pub epsilon_r: Option<f64> }
pub struct Placed {
    /// Its counterpart in the schematic: the persistent id, not the designator.
    pub symbol: Option<SymbolId>,
    pub designator: String,
    pub footprint: Footprint,
    pub at: Pt, pub rot: Angle, pub back: bool, pub locked: bool,
    pub nets: BTreeMap<String, NetName>,
}
pub struct Track { pub net: Option<NetName>, pub layer: LayerId, pub width: Nm, pub seg: Seg, pub locked: bool }
pub enum Seg { Line { a: Pt, b: Pt }, Arc { a: Pt, mid: Pt, b: Pt } }
pub struct Via { pub net: Option<NetName>, pub at: Pt, pub size: Nm, pub drill: Nm, pub from: LayerId, pub to: LayerId, pub locked: bool }
pub struct Zone {
    pub net: Option<NetName>, pub layers: Vec<LayerId>, pub outline: Vec<Pt>, pub priority: u32, pub keepout: bool,
    /// Derived, per layer. `filled_at == None`: no fill or a stale one; the engine clears it when the board changes.
    pub fill: BTreeMap<LayerId, Vec<Poly>>, pub filled_at: Option<u64>,
}
pub struct Poly { pub outer: Vec<Pt>, pub holes: Vec<Vec<Pt>> }
pub struct Drawing { pub layer: LayerId, pub width: Nm, pub kind: DrawingKind }
pub enum DrawingKind { Seg(Seg), Circle { c: Pt, r: Nm }, Poly(Poly), Text { at: Pt, text: String, height: Nm, rot: Angle } }

// --- Rules and analysis ---
pub struct NetClass { pub name: String, pub nets: Vec<NetName>, pub limits: Limits }
#[derive(Clone, Default)]
pub struct Limits {
    pub clearance: Option<Nm>, pub width: Option<(Nm, Nm, Nm)>,
    pub via: Option<(Nm, Nm)>, pub annular: Option<Nm>, pub pair_gap: Option<Nm>, pub length: Option<(Nm, Nm)>,
}
pub enum Scope { All, Area(Vec<Pt>), Net(NetName), Pair(NetName, NetName) }
pub struct Rule { pub name: String, pub scope: Scope, pub limits: Limits }
pub enum Analysis {
    Op,
    Transient { step: f64, stop: f64, start: f64 },
    Ac { points_per_decade: u32, from_hz: f64, to_hz: f64 },
    DcSweep { source: String, from: f64, to: f64, step: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity { Info, Warning, Error }
/// ERC, DRC, netlist and routing return the same finding type.
pub struct Finding { pub code: &'static str, pub severity: Severity, pub message: String, pub at: Option<Pt>, pub subjects: Vec<Item> }
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Item {
    Symbol(SheetId, SymbolId), Wire(SheetId, WireId), Net(NetName), Footprint(FootprintId),
    Pad(FootprintId, String), Track(TrackId), Via(ViaId), Zone(ZoneId),
}
```

Geometry limit: coordinates are limited to ±1 m, and this is checked when a file is read.

## 3. Calls between crates

```rust
// cc-net
pub struct Net { pub name: NetName, pub pins: Vec<(SheetId, PinRef)>, pub is_ground: bool }
pub trait NetApi {
    fn extract(project: &Project) -> (Vec<Net>, Vec<Finding>);
    fn erc(project: &Project) -> Vec<Finding>;
    fn ratsnest(board: &Board) -> Vec<(NetName, Pt, Pt)>;
}

// cc-drc: the only owner of the clearance rule
pub enum Copper<'a> { Track(&'a Track), Via(&'a Via), Pad(FootprintId, &'a Pad) }
pub trait DrcApi: Sized {
    fn new(project: &Project) -> Self;
    /// If the item were on the board, what would it conflict with, and under which rule?
    fn clearance(&self, item: &Copper) -> Vec<Finding>;
    fn limits_for(&self, net: Option<&NetName>, layer: LayerId, at: Pt) -> Limits;
    fn check(&self, cancel: &Cancel) -> Vec<Finding>;
}

// cc-route
pub enum RouteScope { All, Nets(Vec<NetName>), Area(Vec<Pt>) }
pub struct RouteRequest { pub scope: RouteScope, pub seed: u64, pub via_cost: u32, pub max_passes: u32 }
pub struct RouteResult { pub tracks: Vec<Track>, pub vias: Vec<Via>, pub failed: Vec<(NetName, String)> }
pub trait Router {
    fn route(&self, project: &Project, req: &RouteRequest, progress: &mut dyn FnMut(f32), cancel: &Cancel) -> RouteResult;
}

/// Long jobs poll this at least every 100 ms.
#[derive(Clone, Default)]
pub struct Cancel(pub std::sync::Arc<std::sync::atomic::AtomicBool>);
```

`cc-pour::fill(&Project, ZoneId, &DrcApi) -> Vec<Poly>`, `cc-spice::run(deck, on_event, &Cancel)` and
`cc-fab::export(&Project, &FabOptions) -> Vec<(name, bytes)>` have the same form: they do not change the input, they return a value.

## 4. Commands

```rust
pub struct CommandSpec {
    /// "namespace.verb", e.g. "schematic.place". Does not change once published.
    pub id: &'static str,
    pub label_key: &'static str,
    pub icon: &'static str,
    pub shortcut: Option<&'static str>,
    pub effect: Effect,
    /// JSON Schema 2020-12; generated from the parameter type with `schemars`.
    pub input: fn() -> String,
}
/// The ACP permission gate checks this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect { Read, Edit, File, Destructive }
```

- Session: `Session::execute(id, params) -> Result<Reply, CommandError>`. On error the project is unchanged.
- `CommandError { code, message, field }`. The message states the cause and the remedy; agents read it too.
- Everything inside `Session::group(label, |s| …)` is a single undo step. `batch` and an agent message use this.
- Undo is a project snapshot with `Arc` sharing. No inverse operations are written.
- `Session::revision()` increases on every change; the canvas cache, "stale" simulations and pours check it.
- Long jobs (`sim.run`, `route.auto`, `drc.run`, `pour.fill`) run on a thread with a snapshot and return a `JobId`. If the
  project has changed by the time a job finishes, the result is not applied and the user is told.

### Access and permission

- `Session::execute_with(id, params, &Access)`: `Access.roots` limits file commands to folders, `Access.cancel` stops the
  job. `execute` is unrestricted and is only for the user's own actions.
- `project.save`, `export.gerber` and `export.kicad_pcb` do not write to an existing file without `overwrite: true` (`exists`).
- `effect(id, params)`: `overwrite: true` makes the command `Destructive`. The permission gate checks this.
- Headless MCP can access only the working folder and the `--allow-path` folders.
- The agent in the application connects to the open project with `circuitcraft-cli mcp --connect ADDRESS`. The key is in the
  `CIRCUITCRAFT_TOKEN` environment variable; every call goes through the application's permission gate.

### Command namespaces

| Namespace | Commands | Implemented by |
|---|---|---|
| `project` | `new open save save_as inspect` | WP-7 |
| `edit` | `undo redo delete copy paste move rotate mirror align select` | WP-7 |
| `schematic` | `place wire junction no_connect label power_port bus sheet set_field annotate shape text` | WP-7 |
| `net` | `rename class_create class_assign list` | WP-7 |
| `erc` | `run` | WP-7 |
| `board` | `update_from_schematic outline stackup place via keepout hole track_add rule_set flip lock` | WP-7 |
| `route` | `interactive_commit pair_commit tune auto unroute import_ses` | WP-7 |
| `pour` | `create fill clear` | WP-7 |
| `drc` | `run measure` | WP-7 |
| `sim` | `analysis_set run cancel probe results` | WP-7 |
| `library` | `search import_kicad part_save` | WP-7 |
| `export` | `gerber drill bom pick_place pdf kicad_pcb dsn netlist` | WP-7 |
| `view` | `fit zoom pan layer_show layer_active highlight workspace` | WP-10 (UI state only) |

## 5. Files

```
amplifier/
  project.ccraft        name, format version, sheet list, classes, rules, analyses
  sheets/<uuid>.json
  board.json
  parts/<uuid>.json
```

- JSON; sorted keys, two-space indent, trailing newline. Each item is on its own lines, so diffs stay readable.
- Saving is atomic: each file is written to a temporary file, synced and renamed; `project.ccraft` is written last.
- A newer `format` is rejected. An unknown field is an error, it is not silently dropped.
- Pour fills and simulation results are not stored; they are derived.
