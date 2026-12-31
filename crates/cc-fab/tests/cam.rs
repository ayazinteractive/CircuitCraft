//! IPC-2581, ODB++ and IPC-D-356A read as a CAM program would: by what is published about the formats, with every copy
//! of a panel put in its place, and compared with the Gerber and drill files and with the model.
//!
//! ODB++: "ODB++ Design Format Specification", release 8.1 update 4, Siemens. IPC-2581: the schema of revision A, which
//! can be read freely; revision C moved some elements, and those places are marked below.
use cc_model::*;
mod reader;
use reader::*;
use std::collections::{BTreeMap, BTreeSet};

// --- The boards ---

fn board(p: &mut Project) -> &mut Board {
    p.board.as_mut().unwrap()
}
fn name(s: &str) -> Option<NetName> {
    Some(NetName(s.into()))
}
fn via(net: &str, x: f64, y: f64, from: u16, to: u16) -> Via {
    Via {
        net: name(net),
        at: Pt::mm(x, y),
        size: Nm(600_000),
        drill: Nm(300_000),
        from: LayerId(from),
        to: LayerId(to),
        locked: false,
        finish: Default::default(),
    }
}
/// Six copper layers with blind and buried vias, open, covered and filled ones, and a track on each layer.
fn six() -> Project {
    let mut p = bare();
    let b = board(&mut p);
    let i = b.layers.iter().position(|l| l.id == B_CU).unwrap();
    let layer = |id, kind, um: i64| Layer {
        id: LayerId(id),
        name: format!("L{id}"),
        kind,
        thickness: Nm(um * 1000),
        epsilon_r: (kind == LayerKind::Dielectric).then_some(4.1),
    };
    let more = [
        layer(3, LayerKind::Copper, 18),
        layer(103, LayerKind::Dielectric, 100),
        layer(4, LayerKind::Copper, 18),
        layer(104, LayerKind::Dielectric, 100),
    ];
    b.layers.splice(i..i, more);
    let spans = [(0, 1), (1, 2), (2, 3), (1, 4), (4, 31), (0, 31), (0, 31)];
    for (n, (from, to)) in spans.into_iter().enumerate() {
        let x = 3.0 + n as f64 * 1.5;
        let mut v = via("deep", x, 27.0, from, to);
        v.finish = ViaFinish {
            front: Some(if n == 6 { Cover::Covered } else { Cover::Open }),
            back: Some(Cover::Open),
            hole: Some([Hole::Capped, Hole::Empty, Hole::Filled][n % 3]),
        };
        b.vias.insert(ViaId(2000 + n as u128), v);
        let seg = Seg::Line {
            a: Pt::mm(x, 27.0),
            b: Pt::mm(x + 1.0, 28.3),
        };
        let t = Track {
            net: name("deep"),
            layer: LayerId(to),
            width: Nm(150_000),
            seg,
            locked: false,
        };
        b.tracks.insert(TrackId(2000 + n as u128), t);
    }
    p
}
/// Every part on the back, turned by an odd angle.
fn below() -> Project {
    let mut p = bare();
    for (i, f) in board(&mut p).footprints.values_mut().enumerate() {
        f.back = !f.back;
        f.rot = Angle((f.rot.0 + 37_000 * i as i32).rem_euclid(360_000));
    }
    p
}
/// The first part is not fitted in the active variant, another one has another value.
fn variant() -> Project {
    let mut p = samples::divider();
    let ids = p.sheets.values().flat_map(|s| s.symbols.keys());
    let ids: Vec<SymbolId> = ids.copied().collect();
    let value = ("value".to_string(), "4.7 k\u{2126} \u{b1}1%".to_string());
    let v = Variant {
        name: "Lite".into(),
        not_fitted: [ids[0]].into(),
        fields: [(ids[1], [value].into())].into(),
    };
    p.variants.insert(VariantId(1), v);
    p.active_variant = Some(VariantId(1));
    p.resolved().into_owned()
}
/// Slots at every angle, plated and not.
fn slots() -> Project {
    let mut p = bare();
    let b = board(&mut p);
    let f = b.footprints[&FootprintId(1001)].clone();
    let all = [(3.0, 1.0, true), (0.8, 2.4, true), (2.0, 0.7, false)];
    for (i, (w, h, plated)) in all.into_iter().enumerate() {
        let mut q = pad("1", 0.0, 0.0, 15_000, (w + 0.8, h + 0.8), PadShape::Oval);
        q.drill = Some(Drill {
            size: Pt::mm(w, h),
            plated,
        });
        q.layers = if plated {
            vec![F_CU, B_CU, F_MASK, B_MASK]
        } else {
            vec![]
        };
        let new = Placed {
            designator: format!("S{i}"),
            footprint: Footprint {
                name: format!("Slot{i}"),
                pads: vec![q],
                ..Default::default()
            },
            at: Pt::mm(6.0 + 5.0 * i as f64, 15.0),
            rot: Angle(50_000 * i as i32),
            back: i == 1,
            nets: [("1".to_string(), NetName("other".into()))].into(),
            ..f.clone()
        };
        b.footprints.insert(FootprintId(3000 + i as u128), new);
    }
    p
}
fn edge(kind: DrawingKind) -> Drawing {
    Drawing {
        layer: EDGE,
        width: Nm(0),
        kind,
    }
}
/// A round board with a round and a square cutout.
fn round() -> Project {
    let mut p = two();
    let b = board(&mut p);
    let c = Pt::mm(20.0, 15.0);
    let square = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let square = square.map(|(x, y)| Pt::mm(20.0 + x, 27.0 + y)).to_vec();
    b.outline = vec![
        edge(DrawingKind::Circle { c, r: Nm::mm(15.0) }),
        edge(DrawingKind::Circle {
            c: Pt::mm(20.0, 3.0),
            r: Nm::mm(1.0),
        }),
        edge(DrawingKind::Poly(Poly {
            outer: square,
            holes: vec![],
        })),
    ];
    // The pours reach over the new edge.
    b.zones.clear();
    let inside = |q: Pt, r: f64| cc_geom::dist(q, c) < r;
    b.tracks
        .retain(|_, t| flatten(&t.seg).iter().all(|q| inside(*q, 14e6)));
    b.vias.retain(|_, v| inside(v.at, 14e6));
    b.footprints.retain(|_, f| inside(f.at, 10e6));
    p
}
/// One copper layer.
fn single() -> Project {
    let mut p = two();
    let b = board(&mut p);
    b.layers.retain(|l| l.id != B_CU);
    b.zones.clear();
    b.vias.clear();
    b.tracks.retain(|_, t| t.layer == F_CU);
    p
}
/// Names that no format takes as they are, open vias, and a drawing on a layer of its own.
fn odd() -> Project {
    let mut p = bare();
    p.info
        .insert("title".into(), "-B\u{f6}\u{e7}ek <&> 'A'.".into());
    p.info.insert("company".into(), "A & \"B\"".into());
    let b = board(&mut p);
    b.finish.vias = ViaFinish {
        front: Some(Cover::Open),
        ..Default::default()
    };
    let line = Seg::Line {
        a: Pt::mm(2.0, 2.0),
        b: Pt::mm(9.0, 2.0),
    };
    for (i, l) in [(1, 50), (2, 49), (3, 36)] {
        let d = Drawing {
            layer: LayerId(l),
            width: Nm(200_000),
            kind: DrawingKind::Seg(line.clone()),
        };
        b.drawings.insert(ShapeId(4000 + i), d);
    }
    b.layers.push(Layer {
        id: LayerId(50),
        name: ".-notes+".into(),
        kind: LayerKind::User,
        thickness: Nm(0),
        epsilon_r: None,
    });
    let names = ["R 1", "r_1", "\u{d6}1", "", "U\"1"];
    for (f, d) in b.footprints.values_mut().zip(names) {
        f.designator = d.into();
    }
    p
}
fn boards() -> Vec<(&'static str, Project)> {
    vec![
        ("two layers", two()),
        ("four layers", four()),
        ("without pours", bare()),
        ("six layers", six()),
        ("parts below", below()),
        ("variant", variant()),
        ("slots", slots()),
        ("round", round()),
        ("one layer", single()),
        ("odd names", odd()),
    ]
}

// --- Gerber and drill files ---

type Plots = BTreeMap<String, Vec<u8>>;
/// Draws what our Gerber files use; `gerber.rs` reads the same files with a parser of others.
fn gerber(bytes: &[u8], ink: &mut Ink) {
    let text = std::str::from_utf8(bytes).unwrap();
    let mut pens: BTreeMap<u32, (char, Vec<f64>)> = BTreeMap::new();
    let (mut pen, mut at, mut dark, mut way) = (0, (0.0, 0.0), true, 1);
    let mut ring: Option<Vec<P>> = None;
    for l in text.lines() {
        if let Some(d) = l.strip_prefix("%ADD") {
            let (head, sizes) = d.trim_end_matches("*%").split_once(',').unwrap();
            let kind = head.chars().last().unwrap();
            let sizes = sizes.split('X').map(|v| v.parse().unwrap());
            let code = head[..head.len() - 1].parse().unwrap();
            pens.insert(code, (kind, sizes.collect()));
            continue;
        }
        let l = l.trim_end_matches('*');
        match l {
            "%LPD*%" => dark = true,
            "%LPC*%" => dark = false,
            "G01" | "G02" | "G03" => way = l[2..].parse().unwrap(),
            "G36" => ring = Some(Vec::new()),
            "G37" => ink.fill(&[ring.take().unwrap()], dark),
            _ if l.starts_with('D') => pen = l[1..].parse().unwrap(),
            _ if l.starts_with('X') => {
                let (place, op) = l.split_once('D').unwrap();
                let value = |k: char| {
                    let rest = &place[place.find(k)? + 1..];
                    let end = rest.find(char::is_alphabetic).unwrap_or(rest.len());
                    Some(rest[..end].parse::<f64>().unwrap() / 1e6)
                };
                let to = (value('X').unwrap(), value('Y').unwrap());
                if let (Some(r), "02" | "01") = (&mut ring, op) {
                    r.push(to);
                } else if op == "03" {
                    let (kind, v) = &pens[&pen];
                    let place = |p: P| add(p, to);
                    match kind {
                        'C' => ink.line(to, to, v[0] / 2.0, dark),
                        'R' => {
                            let ring = boxed(v[0], v[1]).into_iter().map(place).collect();
                            ink.fill(&[ring], dark);
                        }
                        'O' => {
                            let r = v[0].min(v[1]) / 2.0;
                            let (x, y) = (v[0] / 2.0 - r, v[1] / 2.0 - r);
                            ink.line(place((-x, -y)), place((x, y)), r, dark);
                        }
                        _ => panic!("{kind}"),
                    }
                } else if op == "01" {
                    let path = if way == 1 {
                        vec![at, to]
                    } else {
                        let c = add(at, (value('I').unwrap(), value('J').unwrap()));
                        arc(at, to, c, way == 2)
                    };
                    ink.path(&path, pens[&pen].1[0], dark);
                }
                at = to;
            }
            _ => {}
        }
    }
}
/// Diameter in um, both ends in units of 10 um, plated, first and last layer from 0.
type Bore = (i64, (i64, i64), (i64, i64), bool, usize, usize);
fn bore(d: f64, a: P, b: P, plated: bool, span: (usize, usize)) -> Bore {
    let ((a, b), d) = ((near(a), near(b)), (d * 1000.0).round() as i64);
    (d, a.min(b), a.max(b), plated, span.0, span.1)
}
fn drilled(files: &Plots, copper: usize) -> BTreeSet<Bore> {
    let mut out = BTreeSet::new();
    for (name, bytes) in files.iter().filter(|f| f.0.ends_with(".drl")) {
        let ends = name.trim_end_matches(".drl").split("-L").skip(1);
        let ends: Vec<usize> = ends.map(|n| n.parse::<usize>().unwrap() - 1).collect();
        let span = match ends[..] {
            [a, b] => (a, b),
            _ => (0, copper - 1),
        };
        let point = |s: &str| {
            let (x, y) = s.strip_prefix('X').unwrap().split_once('Y').unwrap();
            (x.parse().unwrap(), y.parse().unwrap())
        };
        let (mut tools, mut tool) = (BTreeMap::new(), 0.0);
        for l in std::str::from_utf8(bytes).unwrap().lines() {
            if let Some((t, d)) = l.split_once('C').filter(|_| l.starts_with('T')) {
                tools.insert(t, d.parse::<f64>().unwrap());
            } else if l.starts_with('T') {
                tool = tools[l];
            } else if l.starts_with('X') {
                let (a, b) = l.split_once("G85").unwrap_or((l, l));
                let plated = !name.contains("npth");
                out.insert(bore(tool, point(a), point(b), plated, span));
            }
        }
    }
    out
}

/// A layer of a board, whatever the format calls it; the sides are 0 for the top and 1 for the bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Sheet {
    Copper(usize),
    Mask(usize),
    Paste(usize),
    Silk(usize),
}
fn sheet(file: &str) -> Option<Sheet> {
    let n = file.strip_suffix(".gbr")?;
    if let Some(i) = n.strip_prefix("copper-L") {
        return Some(Sheet::Copper(i.parse::<usize>().unwrap() - 1));
    }
    let (kind, side) = n.split_once('-')?;
    let side = usize::from(side == "bottom");
    match kind {
        "mask" => Some(Sheet::Mask(side)),
        "paste" => Some(Sheet::Paste(side)),
        "silk" => Some(Sheet::Silk(side)),
        _ => None,
    }
}

/// What a CAM program knows after it has read a file.
struct Job {
    window: Ink,
    layers: BTreeMap<Sheet, Ink>,
    holes: BTreeSet<Bore>,
    /// The outer edge and the cutouts of what is made.
    edge: Ink,
    /// Part, place, on the back, fitted.
    parts: BTreeSet<(String, (i64, i64), bool, bool)>,
    /// Pads and vias on copper: layer, place, the copy they belong to, and the net.
    nets: BTreeSet<(usize, (i64, i64), usize, String)>,
    fiducials: usize,
    score: usize,
}
impl Job {
    fn new(window: &Ink) -> Self {
        Job {
            window: window.clone(),
            layers: BTreeMap::new(),
            holes: BTreeSet::new(),
            edge: window.clone(),
            parts: BTreeSet::new(),
            nets: BTreeSet::new(),
            fiducials: 0,
            score: 0,
        }
    }
    fn on(&mut self, s: Sheet) -> &mut Ink {
        let window = &self.window;
        self.layers.entry(s).or_insert_with(|| window.clone())
    }
}

// --- IPC-2581 ---

/// Element, required attributes, and children in their order. `+` must be there, `|` is a choice in any order. `C` in
/// the first column: revision C has it so, by what KiCad writes, and no schema of it could be read.
const SCHEMA: &str = "
A IPC-2581: revision: Content+ LogisticHeader+ HistoryRecord+ Bom Ecad+ Avl
C Content: roleRef: FunctionMode+ StepRef+ LayerRef+ BomRef AvlRef DictionaryLineDesc DictionaryStandard
C FunctionMode: mode:
A StepRef: name:
A LayerRef: name:
A BomRef: name:
A AvlRef: name:
A DictionaryStandard: units: EntryStandard
A EntryStandard: id: Circle|RectCenter|RectRound|Oval|Contour
A DictionaryLineDesc: units: EntryLineDesc
A EntryLineDesc: id: LineDesc+
A LineDesc: lineEnd lineWidth:
A LogisticHeader:: Role+ Enterprise+ Person+
A Role: id roleFunction:
A Enterprise: id code:
A Person: name enterpriseRef roleRef:
A HistoryRecord: number origination software lastChange: FileRevision+
A FileRevision: fileRevisionId comment: SoftwarePackage+
A SoftwarePackage: name vendor revision: Certification+
A Certification: certificationStatus:
A Bom: name: BomHeader+ BomItem+
A BomHeader: assembly revision: StepRef+
C BomItem: OEMDesignNumberRef quantity pinCount category: RefDes Characteristics+
C RefDes: name packageRef populate layerRef:
A Characteristics: category: Textual
A Textual::
A Ecad: name: CadHeader+ CadData+
A CadHeader: units: Spec
C Spec: name: General+ Dielectric Conductor
C General: type: Property+
C Dielectric: type: Property+
C Conductor: type: Property+
C Property::
A CadData:: Layer+ Stackup Step+
A Layer: name layerFunction side polarity: Span
A Span: fromLayer toLayer:
A Stackup: overallThickness tolPlus tolMinus whereMeasured: StackupGroup
A StackupGroup: name thickness tolPlus tolMinus: StackupLayer
C StackupLayer: layerOrGroupRef thickness tolPlus tolMinus sequence: SpecRef
C SpecRef: id:
C Step: name type: PadStackDef Datum+ Profile+ StepRepeat Package Component LogicalNet PhyNetGroup LayerFeature
C PadStackDef: name: PadstackHoleDef PadstackPadDef
C PadstackHoleDef: name diameter platingStatus plusTol minusTol x y:
C PadstackPadDef: layerRef padUse: Location+ StandardPrimitiveRef+
A Datum: x y:
A Profile:: Polygon+ Cutout
A Contour:: Polygon+ Cutout
A Polygon:: PolyBegin+ PolyStepSegment|PolyStepCurve+
A Cutout:: PolyBegin+ PolyStepSegment|PolyStepCurve+
A PolyBegin: x y:
A PolyStepSegment: x y:
A PolyStepCurve: x y centerX centerY clockwise:
A StepRepeat: stepRef x y nx ny dx dy angle mirror:
A Xform::
A Location: x y:
C Package: name type: Outline+ PickupPoint SilkScreen AssemblyDrawing Pin
A Outline:: Polygon+ LineDescRef+
C PickupPoint: x y:
A SilkScreen:: Marking
C AssemblyDrawing:: Marking
A Marking:: UserSpecial+
A Pin: number type: Xform Location+ StandardPrimitiveRef+
A Component: refDes packageRef part layerRef mountType: Xform Location+
A LogicalNet: name: PinRef+
A PinRef: componentRef pin:
A PhyNetGroup: name: PhyNet+
A PhyNet: name: PhyNetPoint+
A PhyNetPoint: x y layerRef netNode exposure: StandardPrimitiveRef+
A LayerFeature: layerRef: Set+
C Set:: Pad|Hole|SlotCavity|Features|GlobalFiducial
C Pad: padstackDefRef: Xform Location+ StandardPrimitiveRef+ PinRef
A GlobalFiducial:: Xform Location+ StandardPrimitiveRef+
A Hole: name diameter platingStatus plusTol minusTol x y:
C SlotCavity: name platingStatus plusTol minusTol: Location+ Xform Oval+
A Features:: Xform Location StandardPrimitiveRef|UserSpecial+
A UserSpecial:: Line|Arc|Contour
A StandardPrimitiveRef: id:
A LineDescRef: id:
A Circle: diameter:
A RectCenter: width height:
A RectRound: width height radius:
A Oval: width height:
A Line: startX startY endX endY: LineDescRef+
A Arc: startX startY endX endY centerX centerY clockwise: LineDescRef+
A Avl: name: AvlHeader+ AvlItem+
A AvlHeader: title source author datetime version:
A AvlItem: OEMDesignNumber: AvlVmpn+
A AvlVmpn: qualified chosen: AvlMpn+ AvlVendor+
A AvlMpn: name:
A AvlVendor: enterpriseRef:
";
/// Words that an attribute may have, all from revision A.
const WORDS: &[(&str, &str)] = &[
    ("side", "TOP BOTTOM BOTH INTERNAL ALL NONE"),
    ("polarity", "POSITIVE NEGATIVE"),
    ("platingStatus", "PLATED NONPLATED VIA"),
    ("padUsage", "TERMINATION VIA PLANE MASK TOOLING_HOLE NONE"),
    ("mountType", "SMT THMT OTHER"),
    (
        "exposure",
        "EXPOSED COVERED_PRIMARY COVERED_SECONDARY COVERED",
    ),
    ("netNode", "END MIDDLE"),
    (
        "layerFunction",
        "ASSEMBLY BOARD_OUTLINE CONDUCTOR COURTYARD DIELCORE DIELPREG DOCUMENT DRILL SILKSCREEN SOLDERMASK SOLDERPASTE",
    ),
];
const SIZES: [&str; 5] = ["width", "height", "radius", "diameter", "thickness"];
fn follows_the_schema(root: &Node) {
    let mut rules = BTreeMap::new();
    for l in SCHEMA.lines().filter(|l| !l.is_empty()) {
        let mut parts = l[2..].splitn(3, ':');
        let mut part = || parts.next().unwrap_or("").trim();
        rules.insert(part(), (part(), part()));
    }
    let mut open = vec![root];
    while let Some(n) = open.pop() {
        open.extend(&n.kids);
        let what = n.name.as_str();
        let (needed, order) = rules.get(what).unwrap_or_else(|| panic!("unknown: {what}"));
        for a in needed.split_whitespace() {
            assert!(n.attributes.contains_key(a), "{what} without {a}");
        }
        for (key, value) in &n.attributes {
            if let Some((_, words)) = WORDS.iter().find(|w| w.0 == key) {
                assert!(words.split(' ').any(|w| w == value), "{what} {key}={value}");
            }
            let size = SIZES.contains(&key.as_str());
            if size
                || ["x", "y", "rotation", "angle"].contains(&key.as_str())
                || key.ends_with(['X', 'Y'])
            {
                let v = value.parse::<f64>().ok().filter(|v| v.is_finite());
                assert!(v.is_some_and(|v| v >= 0.0 || !size), "{what} {key}={value}");
                assert!(!value.contains(['e', 'E']), "{what} {key}={value}");
            }
        }
        let mut kids = n.kids.iter().map(|k| k.name.as_str()).peekable();
        for slot in order.split_whitespace() {
            let names = slot.trim_end_matches('+');
            let mut found = false;
            while kids
                .next_if(|k| names.split('|').any(|n| n == *k))
                .is_some()
            {
                found = true;
            }
            assert!(found || !slot.ends_with('+'), "{what} without {names}");
        }
        assert_eq!(kids.next(), None, "out of place in {what}");
    }
}
/// Every name in the file that points somewhere, and what it points at, which is there once.
fn follows_the_names(root: &Node) {
    let mut names: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (element, key) in [
        ("Step", "name"),
        ("Layer", "name"),
        ("Package", "name"),
        ("PadStackDef", "name"),
        ("BomItem", "OEMDesignNumberRef"),
        ("Spec", "name"),
        ("Component", "refDes"),
        ("EntryStandard", "id"),
        ("EntryLineDesc", "id"),
        ("Enterprise", "id"),
        ("Role", "id"),
    ] {
        for n in root.all(element) {
            let name = n.get(key);
            let new = names.entry(element).or_default().insert(name);
            assert!(new && !name.is_empty(), "{element} {name:?} twice");
        }
    }
    let mut open = vec![root];
    while let Some(n) = open.pop() {
        open.extend(&n.kids);
        for (key, v) in &n.attributes {
            let to = match (n.name.as_str(), key.as_str()) {
                (_, "layerRef" | "layerOrGroupRef" | "fromLayer" | "toLayer") => "Layer",
                (_, "packageRef") => "Package",
                (_, "stepRef") | ("StepRef", "name") => "Step",
                (_, "padstackDefRef" | "geometry") => "PadStackDef",
                ("Component", "part") | (_, "OEMDesignNumber") => "BomItem",
                (_, "componentRef") | ("RefDes", "name") => "Component",
                (_, "enterpriseRef") => "Enterprise",
                (_, "roleRef") => "Role",
                ("SpecRef", "id") => "Spec",
                ("StandardPrimitiveRef", "id") => "EntryStandard",
                ("LineDescRef", "id") => "EntryLineDesc",
                ("LayerRef", "name") => "Layer",
                _ => continue,
            };
            let there = names.get(to).is_some_and(|s| s.contains(v.as_str()));
            assert!(there, "{} {key}={v}", n.name);
        }
    }
    // Rings end where they began.
    for tag in ["Polygon", "Cutout"] {
        for n in root.all(tag) {
            let (a, b) = (n.kids[0].at(), n.kids[n.kids.len() - 1].at());
            assert!((a.0 - b.0).hypot(a.1 - b.1) < 1e-9, "an open {tag}");
        }
    }
}
fn read_2581(text: &str, window: &Ink) -> Job {
    let root = xml(text);
    follows_the_schema(&root);
    follows_the_names(&root);
    let mut out = Job::new(window);
    let shapes = shapes(&root);
    let mut copper = Vec::new();
    let mut layers: BTreeMap<&str, &Node> = BTreeMap::new();
    for l in root.all("Layer") {
        layers.insert(l.get("name"), l);
        if l.get("layerFunction") == "CONDUCTOR" {
            copper.push(l.get("name"));
        }
    }
    let rank = |n: &str| copper.iter().position(|c| *c == n);
    let steps = root.all("Step");
    let used = root.all("StepRepeat");
    let used: BTreeSet<&str> = used.iter().map(|r| r.get("stepRef")).collect();
    let mut tops = steps.iter().filter(|s| !used.contains(s.get("name")));
    let top = tops.next().unwrap();
    assert!(tops.next().is_none(), "one step holds the others");
    // Every step with its angle and place; the copies first, the rails after them.
    let mut placed: Vec<(&Node, f64, P)> = Vec::new();
    for r in top.kids.iter().filter(|k| k.name == "StepRepeat") {
        let how = (r.get("nx"), r.get("ny"), r.get("mirror"));
        assert_eq!(how, ("1", "1", "false"));
        let step = root.named("Step", "name", r.get("stepRef"));
        placed.push((step, r.num("angle"), r.at()));
    }
    placed.push((top, 0.0, (0.0, 0.0)));
    for (copy, (step, angle, by)) in placed.iter().enumerate() {
        let to = |p: P| add(turn(p, *angle), *by);
        for f in step.kids.iter().filter(|k| k.name == "LayerFeature") {
            let layer = layers[f.get("layerRef")];
            let side = usize::from(layer.get("side") == "BOTTOM");
            let index = rank(f.get("layerRef"));
            let inside = || f.kids.iter().flat_map(|s| &s.kids);
            let sheet = match layer.get("layerFunction") {
                "CONDUCTOR" => Sheet::Copper(index.unwrap()),
                "SOLDERMASK" => Sheet::Mask(side),
                "SOLDERPASTE" => Sheet::Paste(side),
                "SILKSCREEN" => Sheet::Silk(side),
                "DRILL" => {
                    let span = layer.kid("Span").unwrap();
                    let span = ["fromLayer", "toLayer"].map(|k| rank(span.get(k)).unwrap());
                    for h in inside() {
                        let plated = h.get("platingStatus") != "NONPLATED";
                        let (d, a, b) = match h.kid("Oval") {
                            None => (h.num("diameter"), h.at(), h.at()),
                            Some(o) => {
                                let (w, d) = (o.num("width"), o.num("height"));
                                let c = h.kid("Location").unwrap().at();
                                let angle = h.kid("Xform").map_or(0.0, |x| x.num("rotation"));
                                let half = turn(((w - d) / 2.0, 0.0), angle);
                                (d, add(c, half), add(c, (-half.0, -half.1)))
                            }
                        };
                        let new = bore(d, to(a), to(b), plated, span.into());
                        out.holes.insert(new);
                    }
                    continue;
                }
                "BOARD_OUTLINE" => {
                    inside().for_each(|k| shapes.draw(&mut out.edge, k, &to, true));
                    continue;
                }
                _ => {
                    if f.get("layerRef") == "V-score" {
                        out.score += f.all("Line").len();
                    }
                    continue;
                }
            };
            for set in &f.kids {
                let dark = set.get("polarity") != "NEGATIVE";
                for k in &set.kids {
                    shapes.draw(out.on(sheet), k, &to, dark);
                    out.fiducials += usize::from(k.name == "GlobalFiducial");
                    if let (Some(i), "Pad") = (index, k.name.as_str()) {
                        let at = near(to(k.kid("Location").unwrap().at()));
                        out.nets.insert((i, at, copy, set.get("net").to_owned()));
                    }
                }
            }
        }
        for c in step.kids.iter().filter(|k| k.name == "Component") {
            let name = c.get("refDes");
            let back = copper.len() > 1 && c.get("layerRef") == copper[copper.len() - 1];
            let fitted = root.named("RefDes", "name", name).get("populate") == "true";
            let at = near(to(c.kid("Location").unwrap().at()));
            let mirrored = c.kid("Xform").is_some_and(|x| x.get("mirror") == "true");
            assert_eq!(mirrored, back);
            out.parts.insert((name.into(), at, back, fitted));
        }
    }
    let rings: Vec<Vec<P>> = top.kid("Profile").unwrap().kids.iter().map(ring).collect();
    let mut whole = window.clone();
    whole.fill(&rings, true);
    outline_fits(&whole, &out.edge);
    out
}
/// The edge as it is drawn lies along the profile, so both describe the same board.
fn outline_fits(profile: &Ink, drawn: &Ink) {
    let (w, h) = (profile.w, profile.h);
    let mut n = 0;
    for (y, x) in (2..h - 2).flat_map(|y| (2..w - 2).map(move |x| (y, x))) {
        let here = profile.on[y * w + x];
        let next = [
            y * w + x + 1,
            y * w + x - 1,
            (y + 1) * w + x,
            (y - 1) * w + x,
        ];
        if next.iter().any(|i| profile.on[*i] != here) {
            n += 1;
            let close = (y - 1..=y + 1).any(|y| (x - 1..=x + 1).any(|x| drawn.on[y * w + x]));
            assert!(close, "no edge is drawn at pixel {x}, {y}");
        }
    }
    assert!(n > 500);
}

// --- ODB++ ---

type Fields = BTreeMap<String, String>;
/// Arrays and single lines of a structured text file.
fn structured(text: &str) -> (Vec<(String, Fields)>, Fields) {
    let (mut blocks, mut single) = (Vec::new(), Fields::new());
    let mut open: Option<(String, Fields)> = None;
    let lines = text.lines().map(str::trim);
    for l in lines.filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some(n) = l.strip_suffix('{') {
            assert!(open.is_none());
            open = Some((n.trim().into(), Fields::new()));
        } else if l == "}" {
            blocks.push(open.take().unwrap());
        } else {
            let (k, v) = l.split_once('=').unwrap_or_else(|| panic!("{l}"));
            let to = open.as_mut().map_or(&mut single, |o| &mut o.1);
            let old = to.insert(k.trim().into(), v.trim().into());
            assert!(old.is_none(), "{k} twice");
        }
    }
    assert!(open.is_none());
    (blocks, single)
}
/// "Legal Entity Names".
fn legal(n: &str) {
    let ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.+".contains(c);
    assert!((1..=64).contains(&n.len()) && n.chars().all(ok), "{n:?}");
    let ends = n.starts_with(['.', '-', '+']) || n.ends_with('.');
    assert!(!ends, "{n:?}");
}
/// A `features` or `profile` file: the records as the specification writes them.
fn records(files: &Files, file: &str) {
    let text = &files[file];
    let (mut symbols, mut names, mut count, mut said) = (0u32, 0, 0, None);
    let mut texts = 0;
    let (mut path, mut island): (Vec<P>, bool) = (Vec::new(), false);
    let number = |w: &str| -> f64 {
        assert!(!w.contains(['e', 'E']), "{file}: {w}");
        w.parse().unwrap_or_else(|_| panic!("{file}: {w}"))
    };
    let place = |x: &str, y: &str| -> P {
        let p = (number(x), number(y));
        assert!(p.0.abs() <= 2450.0 && p.1.abs() <= 2450.0, "{file}: {p:?}");
        p
    };
    for l in text.lines().skip(1).filter(|l| !l.starts_with('#')) {
        let (line, attributes) = l.split_once(';').unwrap_or((l, ""));
        let w: Vec<&str> = line.split_whitespace().collect();
        let drawn = |symbol: &str, polarity: &str| {
            assert!(symbol.parse::<u32>().unwrap() < symbols, "{file}: {l}");
            assert!(["P", "N"].contains(&polarity), "{file}: {l}");
        };
        match w[0] {
            "F" => said = Some(w[1].parse::<usize>().unwrap()),
            s if s.starts_with('$') => {
                assert_eq!(s, format!("${symbols}"));
                symbols += 1;
                legal(w[1]);
                let standard = ["rect", "oval", "r", "s"].iter().any(|p| {
                    let rest = w[1].strip_prefix(p);
                    rest.is_some_and(|r| r.chars().all(|c| "0123456789x.r".contains(c)))
                });
                let own = files.contains_key(&format!("symbols/{}/features", w[1]));
                assert!(standard != own, "{l}");
            }
            s if s.starts_with('@') => {
                assert_eq!(s, format!("@{names}"));
                names += 1;
            }
            s if s.starts_with('&') => {
                assert_eq!(s, format!("&{texts}"));
                texts += 1;
            }
            "P" => {
                place(w[1], w[2]);
                drawn(w[3], w[4]);
                let turned = w[6] == "8" && w.len() == 8 && (0.0..360.0).contains(&number(w[7]));
                assert!(turned || w[6] == "0" && w.len() == 7, "{l}");
            }
            "L" => {
                assert_eq!(w.len(), 8, "{l}");
                place(w[1], w[2]);
                place(w[3], w[4]);
                drawn(w[5], w[6]);
            }
            "A" => {
                assert!(w.len() == 11 && ["Y", "N"].contains(&w[10]), "{l}");
                let (a, b, c) = (place(w[1], w[2]), place(w[3], w[4]), place(w[5], w[6]));
                let r = |p: P| (p.0 - c.0).hypot(p.1 - c.1);
                assert!((r(a) - r(b)).abs() < 0.001, "an arc of no circle: {l}");
                drawn(w[7], w[8]);
            }
            "S" => assert!(w.len() == 3 && ["P", "N"].contains(&w[1]), "{l}"),
            "OB" => {
                island = w[3] == "I";
                assert!(island || w[3] == "H", "{l}");
                path = vec![place(w[1], w[2])];
            }
            "OS" => path.push(place(w[1], w[2])),
            "OC" => {
                assert!(["Y", "N"].contains(&w[5]), "{l}");
                let from = path[path.len() - 1];
                path.extend(arc(from, place(w[1], w[2]), place(w[3], w[4]), w[5] == "Y"));
            }
            "OE" => {
                let twice = |w: &[P]| w[0].0 * w[1].1 - w[1].0 * w[0].1;
                let area: f64 = path.windows(2).map(twice).sum();
                // Islands run clockwise, holes the other way.
                let right = path.len() > 3 && (area < 0.0) == island;
                assert!(right, "{file}: a wrong direction");
                let (a, b) = (path[0], path[path.len() - 1]);
                assert!((a.0 - b.0).hypot(a.1 - b.1) < 1e-6, "{file}: open");
            }
            "SE" => {}
            other => panic!("{file}: {other}"),
        }
        count += usize::from(["P", "L", "A", "S"].contains(&w[0]));
        for a in attributes.split(',').filter(|a| !a.is_empty()) {
            let index: usize = a.split('=').next().unwrap().parse().unwrap();
            assert!(index < names, "{file}: {l}");
        }
    }
    assert_eq!(said, Some(count), "{file}");
}
/// What holds for every file, and the tables that tie the files together.
fn odb_syntax(files: &Files) {
    for (n, text) in files {
        assert!(text.is_ascii(), "{n}");
        assert!(text.lines().all(|l| l.len() <= 1400), "{n}: a long line");
        n.split('/').for_each(legal);
        let last = n.rsplit('/').next().unwrap();
        let units = text.lines().filter(|l| l.starts_with("UNITS=")).count();
        let without = ["matrix", "standard", "metadata.xml"].contains(&last);
        assert_eq!(units, usize::from(!without), "{n}: UNITS");
        if ["features", "profile"].contains(&last) {
            records(files, n);
        }
    }
    let (matrix, _) = structured(&files["matrix/matrix"]);
    let of = |kind: &str| -> Vec<&Fields> {
        let all = matrix.iter().filter(|b| b.0 == kind);
        all.map(|b| &b.1).collect()
    };
    let (steps, layers) = (of("STEP"), of("LAYER"));
    assert_eq!(steps.len() + layers.len(), matrix.len());
    let low = |b: &Fields, k: &str| b[k].to_lowercase();
    let steps: Vec<String> = steps.iter().map(|s| low(s, "NAME")).collect();
    let rows: BTreeSet<_> = layers.iter().map(|l| &l["ROW"]).collect();
    let names: BTreeSet<_> = layers.iter().map(|l| low(l, "NAME")).collect();
    assert!(rows.len() == layers.len() && names.len() == layers.len());
    // "Recommended Buildup": from the top to the bottom, then the drills, then the rest.
    let mut order: Vec<&str> = layers.iter().map(|l| l["TYPE"].as_str()).collect();
    order.dedup();
    let ends = ["COMPONENT", "SOLDER_PASTE", "SILK_SCREEN", "SOLDER_MASK"];
    let from = |v: &[&str]| v.iter().zip(ends).all(|(a, b)| *a == b);
    let last = order.iter().rposition(|k| *k == "COMPONENT").unwrap();
    let mut back = order[..=last].to_vec();
    back.reverse();
    assert!(from(&order) && from(&back), "{order:?}");
    let rest: Vec<&str> = order[last + 1..].to_vec();
    let mut wanted = ["DRILL", "ROUT", "DOCUMENT"].iter().peekable();
    for k in rest {
        while wanted.next_if(|w| **w != k).is_some() {}
        assert_eq!(wanted.next(), Some(&k), "{order:?}");
    }
    for l in &layers {
        let kind = l["TYPE"].as_str();
        assert_eq!(l["POLARITY"], "POSITIVE");
        let context = if kind == "DOCUMENT" { "MISC" } else { "BOARD" };
        assert_eq!(l["CONTEXT"], context);
        for to in ["START_NAME", "END_NAME"].iter().filter_map(|k| l.get(*k)) {
            let spans = ["DRILL", "ROUT"].contains(&kind);
            assert!(spans && (to.is_empty() || names.contains(&to.to_lowercase())));
        }
        // Every layer is a folder in every step.
        for s in &steps {
            let folder = format!("steps/{s}/layers/{}", low(l, "NAME"));
            let has = |f: &str| files.contains_key(&format!("{folder}/{f}"));
            assert!(has("features") && has("attrlist"), "{folder}");
            assert_eq!(has("components"), kind == "COMPONENT");
            assert_eq!(has("tools"), kind == "DRILL");
            if kind == "DRILL" {
                let (tools, _) = structured(&files[&format!("{folder}/tools")]);
                for (i, (_, t)) in (1..).zip(&tools) {
                    assert_eq!(t["NUM"], i.to_string());
                    assert!(["PLATED", "NON_PLATED", "VIA"].contains(&t["TYPE"].as_str()));
                    assert!(t["FINISH_SIZE"].parse::<f64>().unwrap() > 0.0);
                }
            }
        }
    }
    let folder = |f: &str| {
        let (_, rest) = f.split_once("/layers/")?;
        Some(rest.split_once('/')?.0.to_owned())
    };
    let folders: BTreeSet<String> = files.keys().filter_map(|f| folder(f)).collect();
    assert_eq!(folders, names, "the matrix and the folders");
    let (_, info) = structured(&files["misc/info"]);
    for k in [
        "ODB_VERSION_MAJOR",
        "ODB_VERSION_MINOR",
        "ODB_SOURCE",
        "CREATION_DATE",
        "SAVE_DATE",
        "SAVE_APP",
    ] {
        assert!(!info[k].is_empty(), "{k}");
    }
    legal(&info["PRODUCT_MODEL_NAME"]);
    // "Metadata Example": three parts, and the finish of the pads in each step.
    let told = xml(&files["misc/metadata.xml"]);
    let parts: Vec<&str> = told.kids.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(
        (&*told.name, &parts[..]),
        ("metadata", &["Header", "Requirements", "Steps"][..])
    );
    let named = told
        .all("Step")
        .iter()
        .map(|s| s.get("name").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(named, steps);
    let day: Vec<usize> = info["SAVE_DATE"].split('.').map(str::len).collect();
    assert_eq!(day, [8, 6]);
    for s in &steps {
        let (all, single) = structured(&files[&format!("steps/{s}/stephdr")]);
        assert!(single.contains_key("X_DATUM") && single.contains_key("Y_DATUM"));
        for (kind, b) in &all {
            let to = low(b, "NAME");
            assert!(kind == "STEP-REPEAT" && to != *s && steps.contains(&to));
        }
        let profile = &files[&format!("steps/{s}/profile")];
        let islands = profile.lines().filter(|l| l.ends_with(" I")).count();
        assert_eq!(islands, 1, "a profile has one island");
    }
}
/// The `LYR` list, and the net of every feature by its place in that list and its number, with every link in the file
/// checked in both directions.
fn eda(files: &Files, step: &str) -> (Vec<String>, BTreeMap<(usize, usize), String>) {
    let lines = files[&format!("steps/{step}/eda/data")].lines();
    let lines = lines.filter(|l| !l.starts_with('#'));
    let mut words = lines.map(|l| l.split_whitespace().collect::<Vec<_>>());
    assert_eq!(words.next().unwrap()[0], "HDR");
    assert_eq!(words.next().unwrap(), ["UNITS=MM"]);
    let head = words.next().unwrap();
    assert_eq!(head[0], "LYR");
    let layers: Vec<String> = head[1..].iter().map(|s| s.to_string()).collect();
    let (mut nets, mut subnets) = (Vec::<String>::new(), Vec::<Vec<String>>::new());
    let (mut out, mut last) = (BTreeMap::new(), "");
    let mut pins: Vec<Vec<String>> = Vec::new();
    for w in words {
        // A package and a pin have their outline right after them.
        if ["PKG", "PIN"].contains(&last) {
            assert!(["RC", "CR", "CT"].contains(&w[0]), "{last} then {w:?}");
        }
        match w[0] {
            "NET" => {
                assert!(w.len() == 2 && nets.iter().all(|n| n != w[1]), "{w:?}");
                nets.push(w[1].into());
                subnets.push(vec![]);
            }
            "SNT" => {
                match w[1] {
                    "TOP" => assert!(w.len() == 5 && ["T", "B"].contains(&w[2])),
                    "VIA" | "TRC" => assert_eq!(w.len(), 2),
                    "PLN" => assert_eq!(w[2..], ["S", "E", "0"]),
                    other => panic!("{other}"),
                }
                subnets.last_mut().unwrap().push(w[1..].join(" "));
            }
            "FID" => {
                assert!(["C", "L", "H"].contains(&w[1]));
                let to: (usize, usize) = (w[2].parse().unwrap(), w[3].parse().unwrap());
                assert!(to.0 < layers.len());
                let old = out.insert(to, nets[nets.len() - 1].clone());
                assert!(old.is_none(), "a feature in two nets: {w:?}");
            }
            "PKG" => {
                assert_eq!(w.len(), 7);
                pins.push(vec![]);
            }
            "PIN" => {
                assert!(w.len() == 8 && ["T", "B", "S"].contains(&w[2]));
                assert!(["E", "M", "N", "U"].contains(&w[6]));
                assert!(["S", "D", "T", "R", "P", "N", "H", "U"].contains(&w[7]));
                pins.last_mut().unwrap().push(w[1].into());
            }
            "RC" | "CR" | "CT" | "OB" | "OS" | "OC" | "OE" | "CE" => {}
            other => panic!("{other}"),
        }
        last = w[0];
    }
    // The pins on the board name their net and their place in it.
    for (side, letter, mirror) in [("top", "T", "N"), ("bot", "B", "M")] {
        let text = &files[&format!("steps/{step}/layers/comp_+_{side}/components")];
        let (mut part, mut n, mut package) = (None, 0, 0);
        for l in text.lines().filter(|l| !l.starts_with('#')) {
            let w: Vec<&str> = l.split_whitespace().collect();
            match w[0] {
                "CMP" => {
                    assert!(part.is_none() || n == pins[package].len());
                    part = Some(part.map_or(0, |p: usize| p + 1));
                    (n, package) = (0, w[1].parse().unwrap());
                    assert_eq!(w[5], mirror);
                    let angle: f64 = w[4].parse().unwrap();
                    assert!((0.0..360.0).contains(&angle), "{l}");
                }
                "TOP" => {
                    assert_eq!((w[1], w[8]), (&*n.to_string(), &*pins[package][n]));
                    let (net, sub): (usize, usize) = (w[6].parse().unwrap(), w[7].parse().unwrap());
                    let back = format!("TOP {letter} {} {n}", part.unwrap());
                    assert_eq!(subnets[net][sub], back);
                    n += 1;
                }
                "PRP" => assert!(l.matches('\'').count() == 2 && l.ends_with('\''), "{l}"),
                _ => assert!(l == "UNITS=MM" || l.starts_with('@'), "{l}"),
            }
        }
    }
    (layers, out)
}
fn net_name(n: &str) -> &str {
    if n == "$NONE$" { "" } else { n }
}
/// The points of the netlist: the same nets, on copper that has them.
fn netlist(files: &Files, step: &str, job: &Job, copper: usize) {
    let text = &files[&format!("steps/{step}/netlists/cadnet/netlist")];
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    assert_eq!(lines.next(), Some("UNITS=MM"));
    assert_eq!(lines.next(), Some("H optimize n staggered n"));
    let mut nets = Vec::new();
    for l in lines {
        if let Some(n) = l.strip_prefix('$') {
            let (i, n) = n.split_once(' ').unwrap();
            assert_eq!(i, nets.len().to_string());
            nets.push(n);
            continue;
        }
        let w: Vec<&str> = l.split(' ').collect();
        let net = net_name(nets[w[0].parse::<usize>().unwrap()]);
        // A pad without a hole has its size next.
        let rest = if w[1].parse::<f64>().unwrap() == 0.0 {
            &w[7..]
        } else {
            &w[5..]
        };
        let known = ["e", "m"].contains(&rest[0]) && ["e", "c", "p", "s"].contains(&rest[1]);
        assert!(known, "{l}");
        let at = near((w[2].parse().unwrap(), w[3].parse().unwrap()));
        let on = match w[4] {
            "T" => vec![0],
            "D" => vec![copper - 1],
            "B" => vec![0, copper - 1],
            other => panic!("{other}"),
        };
        for i in on {
            assert!(job.nets.contains(&(i, at, 0, net.into())), "{l}");
        }
    }
}
fn read_odb(files: &Files, window: &Ink) -> Job {
    odb_syntax(files);
    let mut out = Job::new(window);
    let matrix = odb_matrix(files);
    let copper = matrix.iter().filter(|l| l.0 == "signal");
    let copper: Vec<&String> = copper.map(|l| &l.1).collect();
    let rank = |n: &String| copper.iter().position(|c| *c == n);
    let top = if files.contains_key("steps/panel/stephdr") {
        "panel"
    } else {
        "pcb"
    };
    let (repeats, header) = structured(&files[&format!("steps/{top}/stephdr")]);
    assert_eq!((&*header["X_DATUM"], &*header["Y_DATUM"]), ("0", "0"));
    let mut placed: Vec<(String, f64, P)> = Vec::new();
    for (_, r) in &repeats {
        let n = |k: &str| r[k].parse::<f64>().unwrap();
        assert!(r["FLIP"] == "NO" && r["MIRROR"] == "NO");
        for y in 0..n("NY") as u32 {
            for x in 0..n("NX") as u32 {
                let by = (f64::from(x) * n("DX"), f64::from(y) * n("DY"));
                let by = add(by, (n("X"), n("Y")));
                placed.push((r["NAME"].to_lowercase(), n("ANGLE"), by));
            }
        }
    }
    placed.push((top.into(), 0.0, (0.0, 0.0)));
    let (order, nets) = eda(files, "pcb");
    let split = matrix.iter().position(|l| l.0 == "signal").unwrap();
    for (row, (kind, layer, start, end)) in matrix.iter().enumerate() {
        let side = usize::from(row > split);
        let sheet = match kind.as_str() {
            "signal" => rank(layer).map(Sheet::Copper),
            "solder_mask" => Some(Sheet::Mask(side)),
            "solder_paste" => Some(Sheet::Paste(side)),
            "silk_screen" => Some(Sheet::Silk(side)),
            _ => None,
        };
        for (copy, (step, angle, by)) in placed.iter().enumerate() {
            // Angles run clockwise.
            let to = |p: P| add(turn(p, -angle), *by);
            let text = &files[&format!("steps/{step}/layers/{layer}/features")];
            let small = || Ink::over((0.0, 0.0), (0.1, 0.1), 0.1);
            if let Some(s) = sheet {
                let so_far = std::mem::replace(out.on(s), small());
                let f = odb_step(files, step, layer, so_far, &to);
                *out.on(s) = f.ink;
                let Some(i) = rank(layer) else { continue };
                let place = order.iter().position(|l| l == layer).unwrap();
                for (n, (kind, at, _, usage)) in f.all.iter().enumerate() {
                    if step == "panel" {
                        out.fiducials += usize::from(usage == "0=2");
                    } else if let ('P', Some(net)) = (kind, nets.get(&(place, n))) {
                        // What is in no net is a drawing.
                        let net = net_name(net).to_owned();
                        out.nets.insert((i, near(to(*at)), copy, net));
                    }
                }
            } else if kind == "drill" {
                let span = (rank(start).unwrap(), rank(end).unwrap());
                let mut sizes: Vec<f64> = Vec::new();
                for l in text.lines() {
                    let (l, a) = l.split_once(';').unwrap_or((l, ""));
                    let w: Vec<&str> = l.split_whitespace().collect();
                    let n = |i: usize| w[i].parse::<f64>().unwrap();
                    if l.starts_with('$') {
                        sizes.push(w[1][1..].parse::<f64>().unwrap() / 1000.0);
                    }
                    let (from, end, tool) = match w.first() {
                        Some(&"P") => ((n(1), n(2)), (n(1), n(2)), w[3]),
                        Some(&"L") => ((n(1), n(2)), (n(3), n(4)), w[5]),
                        _ => continue,
                    };
                    let d = sizes[tool.parse::<usize>().unwrap()];
                    let plated = !a.split(',').any(|a| a == "0=1");
                    out.holes.insert(bore(d, to(from), to(end), plated, span));
                }
            } else if kind == "rout" {
                assert!(text.contains("@0 .vcut"));
                let cut = |l: &&str| l.starts_with("L ") && l.ends_with(";0");
                out.score += text.lines().filter(cut).count();
            } else if layer.starts_with("edge") {
                let so_far = std::mem::replace(&mut out.edge, small());
                out.edge = odb_step(files, step, layer, so_far, &to).ink;
            }
        }
    }
    for (step, angle, by) in &placed {
        for (file, back) in [("comp_+_top", false), ("comp_+_bot", true)] {
            for l in files[&format!("steps/{step}/layers/{file}/components")].lines() {
                let (l, a) = l.split_once(';').unwrap_or((l, ""));
                let w: Vec<&str> = l.split_whitespace().collect();
                if w.first() == Some(&"CMP") {
                    let at = (w[2].parse().unwrap(), w[3].parse().unwrap());
                    let at = near(add(turn(at, -angle), *by));
                    let fitted = !a.split(',').any(|a| a == "1");
                    out.parts.insert((w[6].into(), at, back, fitted));
                }
            }
        }
    }
    let mut whole = window.clone();
    surfaces(
        &files[&format!("steps/{top}/profile")],
        &mut whole,
        &|p| p,
        true,
    );
    outline_fits(&whole, &out.edge);
    if top == "pcb" {
        netlist(files, top, &out, copper.len());
    }
    out
}

// --- What both must say ---

/// Pads and vias on copper: layer, place and net of the model.
fn expected(p: &Project, copper: &[LayerId]) -> BTreeSet<(usize, (i64, i64), String)> {
    let b = p.board.as_ref().unwrap();
    let mut out = BTreeSet::new();
    let spot = |q: Pt| near((q.x.to_mm(), -q.y.to_mm()));
    let last = copper.len() - 1;
    for f in b.footprints.values() {
        for q in &f.footprint.pads {
            let at = spot(cc_geom::place(q.at, f.at, f.rot, f.back));
            let net = f.nets.get(&q.number).map_or("", |n| &n.0);
            let through = q.drill.is_some() && q.layers.iter().any(|l| copper.contains(l));
            for i in 0..=last {
                let own = copper[if f.back { last - i } else { i }];
                if through || q.layers.contains(&own) {
                    out.insert((i, at, net.to_owned()));
                }
            }
        }
    }
    for v in b.vias.values() {
        let rank = |l| copper.iter().position(|c| *c == l).unwrap();
        for i in rank(v.from)..=rank(v.to) {
            let net = v.net.as_ref().map_or("", |n| &n.0);
            out.insert((i, spot(v.at), net.to_owned()));
        }
    }
    out
}
fn copper(p: &Project) -> Vec<LayerId> {
    let all = p.board.as_ref().unwrap().layers.iter();
    let all = all.filter(|l| l.kind == LayerKind::Copper);
    let mut all: Vec<LayerId> = all.map(|l| l.id).collect();
    all.sort();
    all
}
/// The pictures of the Gerber files, once for all formats.
struct Truth {
    layers: BTreeMap<Sheet, Ink>,
    edge: Ink,
    holes: BTreeSet<Bore>,
}
fn truth(files: &Plots, window: &Ink, copper: usize) -> Truth {
    let draw = |b: &Vec<u8>| {
        let mut ink = window.clone();
        gerber(b, &mut ink);
        ink
    };
    let layers = files.iter().filter_map(|(n, b)| Some((sheet(n)?, draw(b))));
    Truth {
        layers: layers.collect(),
        edge: draw(&files["edge.gbr"]),
        holes: drilled(files, copper),
    }
}
fn compare(what: &str, job: &Job, truth: &Truth) {
    let mut worst: f64 = 0.0;
    let edges = [(None, &job.edge, &truth.edge)].into_iter();
    let layers = truth.layers.iter();
    let layers = layers.map(|(s, ink)| (Some(s), job.layers.get(s).unwrap_or(&job.window), ink));
    for (s, got, ink) in edges.chain(layers) {
        assert_eq!(got.apart(ink), 0, "{what} {s:?}: more than one pixel apart");
        // A thin line would be lost in the rule above.
        let (a, b) = (got.area(), ink.area());
        assert!((a - b).abs() <= 0.01 * b, "{what} {s:?}: {a} and {b} mm2");
        worst = worst.max(got.differ(ink));
    }
    assert!(truth.layers[&Sheet::Copper(0)].area() > 1.0);
    assert_eq!(job.holes, truth.holes, "{what}");
    let (layers, holes) = (truth.layers.len(), truth.holes.len());
    println!(
        "{what}: {layers} layers, {holes} holes, at most {worst:.4} mm2 differ, none by more than a pixel"
    );
}
fn one_board(tag: &str, p: &Project) {
    let layers = copper(p);
    let files: Plots = cc_fab::gerbers(p).unwrap().into_iter().collect();
    let window = Ink::over((-6.0, -36.0), (46.0, 6.0), 0.025);
    let truth = truth(&files, &window, layers.len());
    let x = read_2581(&cc_fab::ipc2581(p).unwrap(), &window);
    let files = cc_fab::odb(p).unwrap().into_iter();
    let files: Files = files
        .map(|(n, b)| (n, String::from_utf8(b).unwrap()))
        .collect();
    let o = read_odb(&files, &window);
    compare(&format!("{tag}, IPC-2581"), &x, &truth);
    compare(&format!("{tag}, ODB++"), &o, &truth);
    // The nets of the model; ODB++ writes some of their letters differently.
    let want = expected(p, &layers);
    let got = x.nets.iter().map(|(i, at, _, n)| (*i, *at, n.clone()));
    assert_eq!(got.collect::<BTreeSet<_>>(), want, "{tag}");
    let letters = |j: &Job| -> BTreeSet<_> {
        let all = j.nets.iter();
        all.map(|(i, at, _, n)| (*i, *at, plain(n))).collect()
    };
    assert_eq!(letters(&x), letters(&o), "{tag}");
    // The parts of the pick and place file are the ones that are fitted, at the same places.
    let list = cc_fab::pick_place_csv(p);
    let want = list.lines().skip(1).map(|l| {
        let w: Vec<&str> = l.rsplit(',').collect();
        let at = near((w[3].parse().unwrap(), w[2].parse().unwrap()));
        (at, w[0] == "bottom")
    });
    let want: BTreeSet<_> = want.collect();
    for j in [&x, &o] {
        let fitted = j.parts.iter().filter(|q| q.3).map(|q| (q.1, q.2));
        assert_eq!(fitted.collect::<BTreeSet<_>>(), want, "{tag}");
        assert_eq!((j.fiducials, j.score), (0, 0));
    }
    // The netlist for the test of the bare board names the same pads.
    for t in test_points(&cc_fab::ipc356(p).unwrap()) {
        let on: Vec<usize> = match t.access {
            0 => vec![0, layers.len() - 1],
            n => vec![n as usize - 1],
        };
        let net = if t.net == "nc" { "" } else { &t.net };
        let hit = |i: &usize| {
            x.nets.iter().any(|(j, at, _, n)| {
                let close = (at.0 - t.at.0).abs() < 2 && (at.1 - t.at.1).abs() < 2;
                j == i && close && plain(n) == net
            })
        };
        assert!(t.kind == "367" || on.iter().all(hit), "{tag}: {t:?}");
    }
}
#[test]
fn ten_boards_are_what_their_gerbers_are() {
    std::thread::scope(|s| {
        for (tag, p) in boards() {
            s.spawn(move || one_board(tag, &p));
        }
    });
}
fn one_panel(tag: &str, mut p: Project, panel: Panel) {
    let layers = copper(&p);
    let pads = expected(&p, &layers).len();
    p.panel = Some(panel);
    let (plan, files) = cc_fab::panel_files(&p).unwrap();
    let files: Plots = files.into_iter().collect();
    let made = files.contains_key("fab/ipc-2581-panel.xml");
    assert!(made, "{:?}", plan.findings);
    let plots = files.iter();
    let plots = plots.filter_map(|(n, b)| Some((n.strip_prefix("gerber/")?.into(), b.clone())));
    let plots: Plots = plots.collect();
    let (w, h) = (plan.size.x.to_mm(), plan.size.y.to_mm());
    // Off the grid that the pads are on: a pixel that an edge halves may fall on either side.
    let window = Ink::over((-1.012, -1.007), ((w + 1.0).ceil(), (h + 1.0).ceil()), 0.05);
    let truth = truth(&plots, &window, layers.len());
    let text = std::str::from_utf8(&files["fab/ipc-2581-panel.xml"]).unwrap();
    let x = read_2581(text, &window);
    let o = read_odb(&untar(tag, &files["fab/odb-panel.tgz"]), &window);
    let list = std::str::from_utf8(&files["assembly/pick-and-place-panel.csv"]).unwrap();
    for (format, j) in [("IPC-2581", &x), ("ODB++", &o)] {
        compare(&format!("{tag}, {format}"), j, &truth);
        assert_eq!(j.fiducials, 2 * plan.fiducials.len(), "{tag}");
        assert_eq!(j.score, plan.score.len(), "{tag}");
        // Every copy has all pads, each in the net of its own copy.
        let mut copies = vec![0; plan.boards.len()];
        j.nets.iter().for_each(|x| copies[x.2] += 1);
        assert!(copies.iter().all(|c| *c == pads), "{tag}: {copies:?}");
        let fitted = j.parts.iter().filter(|q| q.3).count();
        assert_eq!(fitted, list.lines().count() - 1, "{tag}");
    }
}
#[test]
fn panels_are_what_their_gerbers_are() {
    let tabs = |columns, rows, turn| Panel {
        columns,
        rows,
        turn,
        ..Default::default()
    };
    let score = Panel {
        separation: Separation::VScore,
        gap: Nm(0),
        ..Default::default()
    };
    std::thread::scope(|s| {
        s.spawn(|| one_panel("tabs, turned", two(), tabs(3, 2, true)));
        s.spawn(|| one_panel("V-score", two(), score));
        s.spawn(|| one_panel("round boards", round(), tabs(2, 2, false)));
        s.spawn(|| one_panel("variant", variant(), tabs(1, 2, false)));
    });
}
/// What is open, covered and filled is the same in every file.
#[test]
fn vias_are_finished_as_the_model_says() {
    let mut p = six();
    p.fabrication = Fabrication {
        surface: Some(Surface::Enig),
        silk: Some(SilkColor::Black),
        class: Some(3),
        notes: "Panel \u{b1}0.1 mm\nNo <X-outs>".into(),
        ..Default::default()
    };
    board(&mut p).finish.mask = Some(MaskColor::Blue);
    let class = NetClass {
        name: "Clock".into(),
        nets: vec![NetName("deep".into())],
        limits: Limits::default(),
        soft_width: false,
        soft_via: false,
        vias: Default::default(),
    };
    p.classes.insert(ClassId(1), class);
    let target = Impedance {
        ohms: 50.0,
        tolerance: 10.0,
        pair: false,
    };
    p.fabrication.impedance.insert(ClassId(1), target);
    let words = [
        "Surface finish : ENIG (immersion gold)",
        "Solder mask : Blue",
        "Silkscreen : Black",
        "Quality : IPC-6012 class 3",
        "Impedance : Clock: 50 Ohm +/-10 %, single-ended; tracks of 0.15 mm on",
        "Note : No <X-outs>",
        "Vias : 3 x Filled and capped with copper (IPC-4761 type VII)",
    ];
    let b = p.board.as_ref().unwrap();
    let root = xml(&cc_fab::ipc2581(&p).unwrap());
    let odb: BTreeMap<_, _> = cc_fab::odb(&p).unwrap().into_iter().collect();
    let text = |n: &str| std::str::from_utf8(&odb[n]).unwrap();
    let said = root.named("Spec", "name", "Fabrication");
    let said: Vec<&str> = said.kids[0].kids.iter().map(|k| k.get("text")).collect();
    let told = xml(text("misc/metadata.xml"));
    let told = |n: &str| told.named("node", "name", n).get("value").to_owned();
    for w in words {
        assert!(said.iter().any(|s| s.starts_with(w)), "{w}: {said:#?}");
        let w = w.replacen(" : ", ": ", 1);
        assert!(told("additional_requirements").contains(&w), "{w}");
    }
    assert_eq!(told("top_soldermask_color"), "blue");
    assert_eq!(told("bottom_legend_color"), "black");
    assert_eq!(told("surface_finish_pads"), "ENIG");
    assert!(text("misc/attrlist").contains(".ipc_class=class3\n"));
    // Filled and capped, on both sides, is type 7 of IPC-4761; filled and open is type 5.
    let drill = text("steps/pcb/layers/drill_pth_1-6/features");
    assert!(drill.contains(";0=2,1=5,2=5\n"), "{drill}");
    assert!(text("steps/pcb/layers/drill_pth_1-2/features").contains(";0=2,1=7,2=7\n"));
    let odb = text("steps/pcb/netlists/cadnet/netlist");
    let tests = test_points(&cc_fab::ipc356(&p).unwrap());
    let mut seen = BTreeSet::new();
    for v in b.vias.values() {
        let open = b.via(v).open;
        seen.insert(open);
        let at = (v.at.x.to_mm(), -v.at.y.to_mm());
        let points = root.all("PhyNetPoint").into_iter();
        let points = points.filter(|n| n.get("via") == "true" && near(n.at()) == near(at));
        for n in points {
            let side = usize::from(n.get("layerRef") != "F.Cu");
            let outer = ["F.Cu", "B.Cu"].contains(&n.get("layerRef"));
            let want = if outer && open[side] {
                "EXPOSED"
            } else {
                "COVERED"
            };
            assert_eq!(n.get("exposure"), want, "{v:?}");
        }
        let t = tests.iter().find(|t| t.part == "VIA" && t.at == near(at));
        let mask = u8::from(!open[0]) + 2 * u8::from(!open[1]);
        assert_eq!(
            t.unwrap().mask.chars().nth(1),
            char::from_digit(mask.into(), 10)
        );
        let line = format!(" {} {} ", at.0, at.1);
        let line = odb.lines().find(|l| l.contains(&line) && l.ends_with(" v"));
        // A buried via has no point there.
        if let Some(l) = line {
            let word = match (open, l.split(' ').nth(4).unwrap()) {
                ([true, _], "T") | ([_, true], "D") | ([true, true], _) => "e",
                ([false, true], "B") => "p",
                ([true, false], "B") => "s",
                _ => "c",
            };
            assert_eq!(l.split(' ').nth(6), Some(word), "{v:?} {l}");
        }
    }
    assert!(seen.len() == 4, "{seen:?}");
}
/// The files of a .tgz, with the `tar` of the system.
fn untar(tag: &str, bytes: &[u8]) -> Files {
    let name = format!("cc-cam-{}-{}", std::process::id(), plain(tag));
    let dir = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.tgz"), bytes).unwrap();
    let mut tar = std::process::Command::new("tar");
    let out = tar.args(["-xzf", "a.tgz"]).current_dir(&dir).output();
    assert!(out.unwrap().status.success());
    std::fs::remove_file(dir.join("a.tgz")).unwrap();
    let root = std::fs::read_dir(&dir).unwrap().flatten().next().unwrap();
    let mut files = Files::new();
    read(&root.path(), "", &mut files);
    std::fs::remove_dir_all(&dir).unwrap();
    files
}
