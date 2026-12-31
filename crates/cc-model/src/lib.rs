//! Project data model. The types match docs/CONTRACTS.md.
mod arc;
pub use arc::{Circle, arc_of, flatten};
pub mod io;
pub mod samples;
mod unit;
pub use cc_geom::{Angle, Nm, Poly, Pt, Seg};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
pub use unit::{PartUnit, unit_letter};

macro_rules! ids { ($($n:ident),*) => { $(
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    #[derive(Serialize, Deserialize)]
    #[serde(into = "String", try_from = "String")]
    pub struct $n(pub u128);
    impl $n { pub fn new() -> Self { $n(uuid::Uuid::now_v7().as_u128()) } }
    impl Default for $n { fn default() -> Self { $n(0) } }
    impl From<$n> for String { fn from(v: $n) -> String { format!("{:032x}", v.0) } }
    impl TryFrom<String> for $n { type Error = String; fn try_from(s: String) -> Result<Self, String> { u128::from_str_radix(&s, 16).map($n).map_err(|e| e.to_string()) } }
)* } }
ids!(
    SheetId,
    SymbolId,
    WireId,
    PartId,
    FootprintId,
    TrackId,
    ViaId,
    ZoneId,
    ShapeId,
    ClassId,
    RuleId,
    AnalysisId,
    VariantId
);

#[derive(
    Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Default,
)]
pub struct LayerId(pub u16);
/// On the board a net is identified by its name: a derived id changes with edits, the name does not.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct NetName(pub String);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Project {
    pub format: u32,
    pub name: String,
    pub root: SheetId,
    pub sheets: BTreeMap<SheetId, Sheet>,
    pub board: Option<Board>,
    /// Copies of the parts in use: the project opens without the library.
    pub parts: BTreeMap<PartId, Part>,
    pub classes: BTreeMap<ClassId, NetClass>,
    pub rules: BTreeMap<RuleId, Rule>,
    pub analyses: BTreeMap<AnalysisId, Analysis>,
    /// Title block fields: company, revision, author, date and any others.
    #[serde(default)]
    pub info: BTreeMap<String, String>,
    #[serde(default)]
    pub variants: BTreeMap<VariantId, Variant>,
    /// The variant that outputs and simulation use; `None` is the base design.
    #[serde(default)]
    pub active_variant: Option<VariantId>,
}
/// What one assembly of the same board does differently from the base design.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Variant {
    pub name: String,
    #[serde(default)]
    pub not_fitted: BTreeSet<SymbolId>,
    /// Fields that differ, per symbol; an empty value removes the field.
    #[serde(default)]
    pub fields: BTreeMap<SymbolId, BTreeMap<String, String>>,
}
impl Project {
    /// The design with the active variant applied: its fields, and `dnp` = "yes" on what it does not fit.
    pub fn resolved(&self) -> Cow<'_, Project> {
        let Some(v) = self.active_variant.and_then(|id| self.variants.get(&id)) else {
            return Cow::Borrowed(self);
        };
        let mut p = self.clone();
        for (id, s) in p.sheets.values_mut().flat_map(|s| &mut s.symbols) {
            for (k, x) in v.fields.get(id).into_iter().flatten() {
                if x.is_empty() {
                    s.fields.remove(k);
                } else {
                    s.fields.insert(k.clone(), x.clone());
                }
            }
            if v.not_fitted.contains(id) {
                s.fields.insert("dnp".into(), "yes".into());
            }
        }
        Cow::Owned(p)
    }
}

// --- Schematic ---
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Sheet {
    pub name: String,
    pub symbols: BTreeMap<SymbolId, Symbol>,
    pub wires: BTreeMap<WireId, Wire>,
    pub junctions: Vec<Pt>,
    pub no_connects: Vec<Pt>,
    pub children: Vec<SheetRef>,
    pub shapes: BTreeMap<ShapeId, Drawing>,
    /// Paper size of the drawing frame, such as "A4"; empty for no frame.
    #[serde(default)]
    pub paper: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetRef {
    pub sheet: SheetId,
    pub at: Pt,
    pub size: Pt,
    pub ports: Vec<(String, Pt)>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Symbol {
    pub part: PartId,
    pub designator: String,
    pub at: Pt,
    pub rot: Angle,
    pub mirror: bool,
    pub fields: BTreeMap<String, String>,
    pub spice_override: Option<String>,
    /// Which unit of the part it is, from 1; 0 is the whole part. Units with one designator are one component.
    #[serde(default)]
    pub unit: u8,
}
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct PinRef {
    pub symbol: SymbolId,
    pub pin: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    pub path: Vec<Pt>,
    /// Which pin to follow when it moves. This is NOT the connection; connections come from geometry.
    pub from: Option<PinRef>,
    pub to: Option<PinRef>,
    pub net_name: Option<String>,
}

// --- Library ---
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub name: String,
    pub prefix: String,
    pub pins: Vec<Pin>,
    pub drawings: Vec<Drawing>,
    pub footprint: Option<Footprint>,
    pub spice: Option<SpiceModel>,
    pub fields: BTreeMap<String, String>,
    /// The pieces it can be placed in; `pins` and `drawings` are then relative to the unit's own origin, and
    /// `drawings` holds what all units share.
    #[serde(default)]
    pub units: Vec<PartUnit>,
    /// The symbol does not print the names or the numbers of its pins.
    #[serde(default)]
    pub hide_names: bool,
    #[serde(default)]
    pub hide_numbers: bool,
}
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum PinKind {
    Input,
    Output,
    Bidirectional,
    Passive,
    PowerIn,
    PowerOut,
    OpenCollector,
    NoConnect,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub number: String,
    pub name: String,
    pub at: Pt,
    pub dir: Angle,
    pub kind: PinKind,
    /// The unit it belongs to, from 1; 0 is on every unit.
    #[serde(default)]
    pub unit: u8,
    /// Not drawn. A hidden supply input joins the net of its name, on all sheets.
    #[serde(default)]
    pub hidden: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpiceModel {
    pub element: char,
    /// Pin order of the simulator. "0" is fixed ground, "@S" means the net of pin S.
    pub nodes: Vec<String>,
    pub card: Option<String>,
}
/// A 3D body as KiCad places it: millimetres and degrees.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Model3d {
    pub path: String,
    pub offset: [f64; 3],
    pub scale: [f64; 3],
    pub rotate: [f64; 3],
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Footprint {
    pub name: String,
    pub pads: Vec<Pad>,
    pub drawings: Vec<Drawing>,
    pub height: Nm,
    /// 3D bodies by reference; the files are not copied into the project.
    #[serde(default)]
    pub models: Vec<Model3d>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PadShape {
    Round,
    Rect,
    Oval,
    RoundRect { radius: Nm },
    Polygon(Vec<Pt>),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pad {
    pub number: String,
    pub at: Pt,
    pub rot: Angle,
    pub size: Pt,
    pub shape: PadShape,
    pub drill: Option<Drill>,
    pub layers: Vec<LayerId>,
    #[serde(default)]
    pub margin: PadMargin,
}
/// How much larger than the copper the openings of a pad are, on every side; negative is smaller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PadMargin {
    pub mask: Nm,
    pub paste: Nm,
    /// Added to `paste`: this share of the pad's width and height, such as -0.1.
    pub paste_ratio: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drill {
    pub size: Pt,
    pub plated: bool,
}

// --- Board ---
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Board {
    pub layers: Vec<Layer>,
    pub outline: Vec<Drawing>,
    pub footprints: BTreeMap<FootprintId, Placed>,
    pub tracks: BTreeMap<TrackId, Track>,
    pub vias: BTreeMap<ViaId, Via>,
    pub zones: BTreeMap<ZoneId, Zone>,
    pub drawings: BTreeMap<ShapeId, Drawing>,
}
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum LayerKind {
    Copper,
    Dielectric,
    Mask,
    Paste,
    Silk,
    Fab,
    Courtyard,
    Edge,
    User,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub kind: LayerKind,
    pub thickness: Nm,
    pub epsilon_r: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    /// Its schematic symbol: a permanent id, not the designator.
    pub symbol: Option<SymbolId>,
    pub designator: String,
    pub footprint: Footprint,
    pub at: Pt,
    pub rot: Angle,
    pub back: bool,
    pub locked: bool,
    pub nets: BTreeMap<String, NetName>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub net: Option<NetName>,
    pub layer: LayerId,
    pub width: Nm,
    pub seg: Seg,
    pub locked: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Via {
    pub net: Option<NetName>,
    pub at: Pt,
    pub size: Nm,
    pub drill: Nm,
    pub from: LayerId,
    pub to: LayerId,
    pub locked: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    pub net: Option<NetName>,
    pub layers: Vec<LayerId>,
    pub outline: Vec<Pt>,
    pub priority: u32,
    pub keepout: bool,
    /// Derived, per layer. Not read from the file.
    #[serde(default, skip_deserializing)]
    pub fill: BTreeMap<LayerId, Vec<Poly>>,
    /// `None`: the fill is missing or stale. The engine clears it when the board changes.
    pub filled_at: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    pub layer: LayerId,
    pub width: Nm,
    pub kind: DrawingKind,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum DrawingKind {
    Seg(Seg),
    Circle {
        c: Pt,
        r: Nm,
    },
    Poly(Poly),
    Text {
        at: Pt,
        text: String,
        height: Nm,
        rot: Angle,
    },
}

// --- Rules and analysis ---
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetClass {
    pub name: String,
    pub nets: Vec<NetName>,
    pub limits: Limits,
}
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub clearance: Option<Nm>,
    pub width: Option<(Nm, Nm, Nm)>,
    pub via: Option<(Nm, Nm)>,
    pub annular: Option<Nm>,
    pub pair_gap: Option<Nm>,
    pub length: Option<(Nm, Nm)>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Scope {
    All,
    Area(Vec<Pt>),
    Net(NetName),
    Pair(NetName, NetName),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    pub scope: Scope,
    pub limits: Limits,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Analysis {
    Op,
    Transient {
        step: f64,
        stop: f64,
        start: f64,
    },
    Ac {
        points_per_decade: u32,
        from_hz: f64,
        to_hz: f64,
    },
    DcSweep {
        source: String,
        from: f64,
        to: f64,
        step: f64,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Severity {
    Info,
    Warning,
    Error,
}
/// ERC, DRC, netlist and routing all return the same finding type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub code: String,
    pub severity: Severity,
    pub message: String,
    pub at: Option<Pt>,
    pub subjects: Vec<Item>,
}
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Item {
    /// A child sheet's box: the parent, then the child.
    Sheet(SheetId, SheetId),
    /// A drawing on a sheet.
    Shape(SheetId, ShapeId),
    /// A drawing on the board, outside any footprint.
    BoardShape(ShapeId),
    Symbol(SheetId, SymbolId),
    Wire(SheetId, WireId),
    Net(NetName),
    Footprint(FootprintId),
    Pad(FootprintId, String),
    Track(TrackId),
    Via(ViaId),
    Zone(ZoneId),
}

/// Long jobs poll this at least every 100 ms.
#[derive(Clone, Debug, Default)]
pub struct Cancel(pub std::sync::Arc<std::sync::atomic::AtomicBool>);
impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed)
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}
pub const F_CU: LayerId = LayerId(0);
pub const B_CU: LayerId = LayerId(31);
pub const EDGE: LayerId = LayerId(44);
pub const F_SILK: LayerId = LayerId(37);
pub const B_SILK: LayerId = LayerId(36);
pub const F_MASK: LayerId = LayerId(39);
pub const B_MASK: LayerId = LayerId(38);
pub const F_PASTE: LayerId = LayerId(35);
pub const B_PASTE: LayerId = LayerId(34);
/// Drawing size of a paper, landscape; `None` for no frame. The frame's top left corner is the sheet's origin.
pub fn paper_size(name: &str) -> Option<Pt> {
    let (w, h) = match name.to_ascii_lowercase().as_str() {
        "a4" => (297.0, 210.0),
        "a3" => (420.0, 297.0),
        "a2" => (594.0, 420.0),
        "a1" => (841.0, 594.0),
        "a0" => (1189.0, 841.0),
        "letter" => (279.4, 215.9),
        "ansi_b" => (431.8, 279.4),
        _ => return None,
    };
    Some(Pt::mm(w, h))
}

/// Everything that is milled: the outline, cut-outs drawn on the board, and the edge lines of placed footprints such as
/// the slot of a jack.
pub fn board_edge(b: &Board) -> Vec<Cow<'_, Drawing>> {
    let own = b.outline.iter().chain(b.drawings.values());
    let own = own.filter(|d| d.layer == EDGE).map(Cow::Borrowed);
    let placed = b.footprints.values().flat_map(|f| {
        let lines = f.footprint.drawings.iter().filter(|d| d.layer == EDGE);
        lines.map(|d| {
            let mut d = d.clone();
            for q in points(&mut d.kind) {
                *q = cc_geom::place(*q, f.at, f.rot, f.back);
            }
            Cow::Owned(d)
        })
    });
    own.chain(placed).collect()
}
/// The points that move with a drawing.
fn points(k: &mut DrawingKind) -> Vec<&mut Pt> {
    match k {
        DrawingKind::Seg(Seg::Line { a, b }) => vec![a, b],
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => vec![a, mid, b],
        DrawingKind::Circle { c, .. } => vec![c],
        DrawingKind::Poly(p) => p
            .outer
            .iter_mut()
            .chain(p.holes.iter_mut().flatten())
            .collect(),
        DrawingKind::Text { at, .. } => vec![at],
    }
}
