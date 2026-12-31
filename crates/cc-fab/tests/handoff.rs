//! IPC-D-356A, IPC-2581 and ODB++, compared with the model and with what KiCad writes for the same board.
use cc_model::*;
mod reader;
use reader::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

const KICAD: &str = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli";
/// Runs kicad-cli on the board; `None` when it is not installed.
fn kicad(p: &Project, tag: &str, args: &[&str]) -> Option<PathBuf> {
    if !Path::new(KICAD).exists() {
        println!("SKIPPED: {KICAD} is missing, the comparison with KiCad did not run");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("cc-handoff-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("b.kicad_pcb"), cc_kicad::write_pcb(p).unwrap()).unwrap();
    let out = Command::new(KICAD)
        .args(["pcb", "export"])
        .args(args)
        .arg("b.kicad_pcb")
        .current_dir(&dir)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    Some(dir)
}
#[track_caller]
fn same<T: Ord + std::fmt::Debug>(what: &str, ours: BTreeSet<T>, theirs: BTreeSet<T>) {
    let (a, b): (Vec<_>, Vec<_>) = (
        ours.difference(&theirs).collect(),
        theirs.difference(&ours).collect(),
    );
    assert!(!ours.is_empty(), "{what}: nothing to compare");
    assert!(
        a.is_empty() && b.is_empty(),
        "{what}\nonly ours: {a:#?}\nonly KiCad: {b:#?}"
    );
}

// --- IPC-D-356A ---

#[test]
fn the_test_netlist_holds_what_kicad_writes() {
    for (tag, p) in [("two", two()), ("four", four())] {
        let ours = cc_fab::ipc356(&p).unwrap();
        assert!(ours.ends_with("\n999\n") && ours.contains("P  VER   IPC-D-356A"));
        let ours = test_points(&ours);
        let b = p.board.as_ref().unwrap();
        let pads = b.footprints.values().flat_map(|f| &f.footprint.pads);
        assert_eq!(ours.len(), pads.count() + b.vias.len());
        let Some(dir) = kicad(&p, &format!("356{tag}"), &["ipcd356", "-o", "t.d356"]) else {
            continue;
        };
        let text = std::fs::read_to_string(dir.join("t.d356")).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        let mut found = 0;
        for t in test_points(&text) {
            // KiCad gives a via between two layers a second line, for its pad.
            if t.kind == "027" {
                continue;
            }
            found += 1;
            let close =
                |a: (i64, i64), b: (i64, i64)| (a.0 - b.0).abs() < 2 && (a.1 - b.1).abs() < 2;
            let hit = ours.iter().find(|o| {
                (&o.part, &o.pin, &o.kind) == (&t.part, &t.pin, &t.kind) && close(o.at, t.at)
            });
            let o = hit.unwrap_or_else(|| panic!("missing: {t:?}\n{ours:#?}"));
            assert_eq!(
                (&o.net, o.access, &o.mask),
                (&t.net, t.access, &t.mask),
                "{t:?}"
            );
            match (o.drill, t.drill) {
                (Some(a), Some(b)) => assert!((a.0 - b.0).abs() < 2 && a.1 == b.1, "{t:?}"),
                (a, b) => assert_eq!(a, b, "{t:?}"),
            }
            // KiCad gives a polygon pad (number 4) the size of its anchor, and leaves the size out where the span is.
            if t.size.0 > 10 && t.pin != "4" {
                assert!(close(o.size, t.size), "{o:?} {t:?}");
            }
        }
        // It has no line for holes without copper.
        let bare = ours.iter().filter(|o| o.kind == "367").count();
        println!("{tag}: {found} test points in both, {bare} bare holes only in ours");
        assert_eq!(found + bare, ours.len());
    }
}
#[test]
fn the_test_netlist_keeps_its_columns() {
    let mut p = four();
    let b = p.board.as_mut().unwrap();
    let f = b.footprints.get_mut(&FootprintId(1001)).unwrap();
    f.designator = "CONNECTOR1".into();
    f.footprint.pads[1].number = "A1234567".into();
    f.footprint.pads[2].size = Pt::mm(12.0, 0.7);
    f.nets.insert("A1234567".into(), LONG.into_net());
    f.nets.insert("3".into(), "NNAME1".into_net());
    let text = cc_fab::ipc356(&p).unwrap();
    assert!(text.contains("UNITS CUST 0"), "12 mm need the coarser unit");
    assert!(text.contains("P  NNAME1 NNAME1"), "{text}");
    assert!(text.contains("C  CONNEC is CONNECTOR1"), "{text}");
    assert!(
        text.contains("C  CONNEC-A123 is CONNECTOR1-A1234567"),
        "{text}"
    );
    let t = test_points(&text);
    assert!(
        t.iter()
            .any(|t| t.part == "CONNEC" && t.pin == "A123" && t.net == plain(LONG))
    );
    assert!(t.iter().any(|t| t.size.0 == 1200));
    b_far(&mut p);
    assert!(cc_fab::ipc356(&p).unwrap_err().contains("too far"));
}
fn b_far(p: &mut Project) {
    let v = p.board.as_mut().unwrap().vias.values_mut().next().unwrap();
    v.at = Pt::mm(9e6, 0.0);
}
trait IntoNet {
    fn into_net(self) -> NetName;
}
impl IntoNet for &str {
    fn into_net(self) -> NetName {
        NetName(self.into())
    }
}

// --- IPC-2581 ---

/// Layers as (function, side, number of the layer among those).
fn layers(root: &Node) -> Vec<((String, String, usize), String)> {
    let mut seen: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut out = Vec::new();
    for l in root.all("Layer") {
        let key = (l.get("layerFunction").to_owned(), l.get("side").to_owned());
        let n = seen.entry(key.clone()).or_default();
        out.push(((key.0, key.1, *n), l.get("name").to_owned()));
        *n += 1;
    }
    out
}
type Holes = BTreeSet<(i64, (i64, i64), String, String, usize, usize)>;
fn holes(root: &Node) -> Holes {
    let copper = root.all("Layer").into_iter();
    let copper: Vec<&str> = copper
        .filter(|l| l.get("layerFunction") == "CONDUCTOR")
        .map(|l| l.get("name"))
        .collect();
    let mut out = BTreeSet::new();
    for f in root.all("LayerFeature") {
        let layer = root.named("Layer", "name", f.get("layerRef"));
        let Some(span) = layer.kid("Span") else {
            continue;
        };
        let rank = |k: &str| copper.iter().position(|c| *c == span.get(k)).unwrap();
        for set in &f.kids {
            for h in &set.kids {
                let (d, at) = match h.kid("Oval") {
                    None => (h.num("diameter"), h.at()),
                    Some(o) => (o.num("height"), h.kid("Location").unwrap().at()),
                };
                let mut net = plain(set.get("net"));
                if h.get("platingStatus") == "NONPLATED" {
                    net.clear();
                }
                out.insert((
                    (d * 1000.0).round() as i64,
                    near(at),
                    h.get("platingStatus").into(),
                    net,
                    rank("fromLayer"),
                    rank("toLayer"),
                ));
            }
        }
    }
    out
}
#[test]
fn ipc_2581_is_the_board_kicad_writes() {
    for (tag, p) in [("two", two()), ("four", four()), ("bare", bare())] {
        let ours = xml(&cc_fab::ipc2581(&p).unwrap());
        references(&ours);
        let args = ["ipc2581", "--version", "C", "-o", "t.xml"];
        let Some(dir) = kicad(&p, &format!("2581{tag}"), &args) else {
            continue;
        };
        let theirs = xml(&std::fs::read_to_string(dir.join("t.xml")).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
        vocabulary(&ours, &theirs);
        same("holes", holes(&ours), holes(&theirs));
        same("placed pins", placed(&ours), placed(&theirs));
        let count = |n: &Node, name| n.all(name).len();
        for name in ["Component", "Cutout"] {
            // Our fills keep their holes; KiCad cuts them open.
            if name != "Cutout" {
                assert_eq!(count(&ours, name), count(&theirs, name), "{name}");
            }
        }
        let own: Vec<_> = layers(&ours);
        let (a, b) = (shapes(&ours), shapes(&theirs));
        let mut compared = 0;
        for (key, other) in layers(&theirs) {
            let what = ["CONDUCTOR", "SOLDERMASK", "SOLDERPASTE"];
            if !what.contains(&key.0.as_str()) {
                continue;
            }
            let name = &own.iter().find(|l| l.0 == key).unwrap().1;
            let draw = |root: &Node, s: &Shapes, name: &str| {
                let mut ink = Ink::new();
                let mut pads = BTreeSet::new();
                for f in root.all("LayerFeature") {
                    for set in f.kids.iter().filter(|_| f.get("layerRef") == name) {
                        let dark = set.get("polarity") != "NEGATIVE";
                        for k in &set.kids {
                            s.draw(&mut ink, k, &|p| p, dark);
                            if k.name == "Pad" {
                                let pin = k.kid("PinRef");
                                let pin = pin.map(|r| {
                                    (r.get("componentRef").to_owned(), pin_name(r.get("pin")))
                                });
                                // Nets matter on copper only, and KiCad leaves them out elsewhere.
                                let net = match key.0.as_str() {
                                    "CONDUCTOR" => plain(set.get("net")),
                                    _ => String::new(),
                                };
                                pads.insert((near(k.kid("Location").unwrap().at()), net, pin));
                            }
                        }
                    }
                }
                (ink, pads)
            };
            let ((x, p), (y, q)) = (draw(&ours, &a, name), draw(&theirs, &b, &other));
            if !q.is_empty() {
                same(&format!("{tag} pads on {name}"), p, q);
            }
            x.check(&y, &format!("{tag} IPC-2581 {name}"));
            compared += 1;
        }
        assert!(compared >= 6);
    }
}
fn pin_name(s: &str) -> String {
    // A bare hole of a part has no number; every writer makes up its own.
    if s.starts_with("NPTH") {
        "NPTH".into()
    } else {
        s.into()
    }
}
/// Pins where the component puts them, from the package: turned first, then mirrored, then moved.
fn placed(root: &Node) -> BTreeSet<(String, String, (i64, i64))> {
    let mut out = BTreeSet::new();
    for c in root.all("Component") {
        let x = c.kid("Xform");
        let angle = x.map_or("0", |x| x.get("rotation"));
        let angle: f64 = angle.parse().unwrap_or(0.0);
        let mirror = x.is_some_and(|x| x.get("mirror") == "true");
        let package = root.named("Package", "name", c.get("packageRef"));
        for pin in package.kids.iter().filter(|k| k.name == "Pin") {
            let (x, y) = turn(pin.kid("Location").unwrap().at(), angle);
            let p = add(
                (if mirror { -x } else { x }, y),
                c.kid("Location").unwrap().at(),
            );
            out.insert((c.get("refDes").into(), pin_name(pin.get("number")), near(p)));
        }
    }
    out
}
/// Everything that is named exists, once.
fn references(root: &Node) {
    let mut names: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (set, element, key) in [
        ("layer", "Layer", "name"),
        ("package", "Package", "name"),
        ("stack", "PadStackDef", "name"),
        ("part", "BomItem", "OEMDesignNumberRef"),
        ("spec", "Spec", "name"),
        ("component", "Component", "refDes"),
        ("shape", "EntryStandard", "id"),
        ("pen", "EntryLineDesc", "id"),
        ("company", "Enterprise", "id"),
    ] {
        for n in root.all(element) {
            let new = names.entry(set).or_default().insert(n.get(key).into());
            assert!(new, "{element} {} twice", n.get(key));
        }
    }
    let mut open = vec![root];
    while let Some(n) = open.pop() {
        open.extend(&n.kids);
        for (key, v) in &n.attributes {
            let set = match (n.name.as_str(), key.as_str()) {
                (_, "layerRef" | "layerOrGroupRef" | "fromLayer" | "toLayer") => "layer",
                (_, "packageRef") => "package",
                (_, "padstackDefRef" | "geometry") => "stack",
                ("Component", "part") => "part",
                (_, "OEMDesignNumber") => "part",
                (_, "componentRef") => "component",
                (_, "enterpriseRef") => "company",
                ("SpecRef", "id") => "spec",
                ("StandardPrimitiveRef", "id") => "shape",
                ("LineDescRef", "id") => "pen",
                ("LayerRef", "name") => "layer",
                _ => continue,
            };
            assert!(names[set].contains(v), "{} {key}={v}", n.name);
        }
    }
    // Every pin of a net exists in the package of its component.
    for r in root.all("PinRef") {
        let c = root.named("Component", "refDes", r.get("componentRef"));
        let package = root.named("Package", "name", c.get("packageRef"));
        let pins = || package.kids.iter().filter(|k| k.name == "Pin");
        assert_eq!(
            pins().filter(|q| q.get("number") == r.get("pin")).count(),
            1
        );
    }
}
/// Elements, their order, and attributes that KiCad uses too, plus those only we need.
fn vocabulary(ours: &Node, theirs: &Node) {
    let pairs = |root: &Node| {
        let mut out = BTreeSet::new();
        let mut open = vec![root];
        while let Some(n) = open.pop() {
            open.extend(&n.kids);
            out.extend(n.kids.iter().map(|k| format!("{}/{}", n.name, k.name)));
            out.extend(n.attributes.keys().map(|k| format!("{}@{k}", n.name)));
        }
        out
    };
    let known = pairs(theirs);
    let extra: Vec<String> = pairs(ours).difference(&known).cloned().collect();
    let allowed = [
        // Fills with holes, silkscreen cleared at the pads.
        "Contour/Cutout",
        "Cutout/PolyBegin",
        "Cutout/PolyStepSegment",
        "Cutout/PolyStepCurve",
        "PolyStepCurve@x",
        "PolyStepCurve@y",
        "PolyStepCurve@centerX",
        "PolyStepCurve@centerY",
        "PolyStepCurve@clockwise",
        "Set@polarity",
        "Polygon/PolyStepCurve",
        "Outline/LineDescRef",
        "Line/LineDescRef",
        "Arc/LineDescRef",
        "Enterprise@name",
        "BomItem@description",
        "Package@height",
        "Features/StandardPrimitiveRef",
        "Features/UserSpecial",
        "SlotCavity/Xform",
        // KiCad writes no logical nets, only the pins of the pads.
        "Step/LogicalNet",
        "LogicalNet@name",
        "LogicalNet/PinRef",
        // Physical nets.
        "Step/PhyNetGroup",
        "PhyNetGroup/PhyNet",
        "PhyNetGroup@name",
        "PhyNetGroup@optimized",
        "PhyNet/PhyNetPoint",
        "PhyNet@name",
        "PhyNetPoint/StandardPrimitiveRef",
        "PhyNetPoint@x",
        "PhyNetPoint@y",
        "PhyNetPoint@layerRef",
        "PhyNetPoint@netNode",
        "PhyNetPoint@exposure",
        "PhyNetPoint@via",
    ];
    let odd: Vec<&String> = extra
        .iter()
        .filter(|e| !allowed.contains(&e.as_str()))
        .collect();
    assert!(odd.is_empty(), "{odd:#?}");
    // The schema is a sequence; the order of the parts of a step and of the file is fixed.
    let order = |n: &Node| {
        let mut v: Vec<String> = n.kids.iter().map(|k| k.name.clone()).collect();
        v.dedup();
        v
    };
    assert_eq!(
        order(ours),
        ["Content", "LogisticHeader", "HistoryRecord", "Bom", "Ecad"]
    );
    let step = &ours.all("Step")[0];
    let mut wanted = vec!["PadStackDef", "Datum", "Profile", "Package", "Component"];
    wanted.extend(["LogicalNet", "PhyNetGroup", "LayerFeature"]);
    assert_eq!(order(step), wanted);
}
#[test]
fn ipc_2581_nets_and_stack_follow_the_model() {
    let mut p = four();
    p.info
        .insert("title".into(), "Board <1> & \"more\"\u{1}".into());
    let root = xml(&cc_fab::ipc2581(&p).unwrap());
    let b = p.board.as_ref().unwrap();
    let mut want: BTreeMap<&str, BTreeSet<(&str, &str)>> = BTreeMap::new();
    for f in b.footprints.values() {
        for (pin, net) in &f.nets {
            want.entry(&net.0).or_default().insert((&f.designator, pin));
        }
    }
    let nets = root.all("LogicalNet").into_iter();
    let got: BTreeMap<&str, BTreeSet<(&str, &str)>> = nets
        .map(|n| {
            let pins = n.kids.iter();
            let pins = pins.map(|r| (r.get("componentRef"), r.get("pin")));
            (n.get("name"), pins.collect())
        })
        .collect();
    assert_eq!(got, want);
    let stack: Vec<&str> = root
        .all("StackupLayer")
        .iter()
        .map(|l| l.get("layerOrGroupRef"))
        .collect();
    assert_eq!(
        stack,
        [
            "F.Mask",
            "F.Cu",
            "FR4",
            "GND_plane",
            "Core",
            "gnd_plane_2",
            "Prepreg",
            "B.Cu",
            "B.Mask"
        ]
    );
    let functions = |n: &str| {
        root.named("Layer", "name", n)
            .get("layerFunction")
            .to_owned()
    };
    assert_eq!(
        (functions("Core"), functions("Prepreg")),
        ("DIELCORE".into(), "DIELPREG".into())
    );
    // 10 + 35 + 1510 + 18 + 1000 + 18 + 200 + 35 + 10 um
    assert_eq!(root.all("Stackup")[0].num("overallThickness"), 2.836);
}

// --- ODB++ ---

type OdbNet = (String, usize, char, (i64, i64), String);
/// Net, owner and place of every copper feature, found through the numbers in the `eda` file.
fn odb_nets(files: &Files) -> BTreeSet<OdbNet> {
    let matrix = odb_matrix(files);
    let copper: Vec<&String> = matrix
        .iter()
        .filter(|l| l.0 == "signal")
        .map(|l| &l.1)
        .collect();
    let mut known: BTreeMap<String, Features> = BTreeMap::new();
    let (mut lyr, mut net, mut toe) = (Vec::new(), String::new(), String::new());
    let mut out = BTreeSet::new();
    for l in files["steps/pcb/eda/data"].lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w.first() {
            Some(&"LYR") => lyr = w[1..].iter().map(|s| s.to_lowercase()).collect(),
            Some(&"NET") => net = w[1].split(';').next().unwrap().to_owned(),
            Some(&"SNT") => toe = w[1].into(),
            Some(&"FID") => {
                let name: &String = &lyr[w[2].parse::<usize>().unwrap()];
                let Some(i) = copper.iter().position(|c| *c == name) else {
                    // KiCad lists mask and paste as well.
                    if w[1] == "H" {
                        let f = known
                            .entry(name.clone())
                            .or_insert_with(|| odb_features(files, name));
                        assert!(f.all.len() > w[3].parse().unwrap());
                    }
                    continue;
                };
                let f = known
                    .entry(name.clone())
                    .or_insert_with(|| odb_features(files, name));
                let (kind, at, ..) = f.all[w[3].parse::<usize>().unwrap()].clone();
                let name = if net == "$NONE$" {
                    String::new()
                } else {
                    plain(&net)
                };
                out.insert((name, i, kind, near(at), toe.clone()));
            }
            _ => {}
        }
    }
    out
}
/// Part, its angle, pin, its angle, place and net.
type OdbPin = (String, i64, String, i64, (i64, i64), String);
/// Pins as the `components` files place them. `whole` also checks them against the package: mirrored first, then turned
/// clockwise. KiCad cannot pass that: it writes the packages of the bottom side already mirrored, and top to bottom, so
/// its angles there are half a turn further.
fn odb_pins(files: &Files, whole: bool) -> BTreeSet<OdbPin> {
    let mut packages: Vec<Vec<(String, P)>> = Vec::new();
    for l in files["steps/pcb/eda/data"].lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w.first() {
            Some(&"PKG") => packages.push(Vec::new()),
            Some(&"PIN") => {
                let at = (w[3].parse().unwrap(), w[4].parse().unwrap());
                packages.last_mut().unwrap().push((w[1].into(), at));
            }
            _ => {}
        }
    }
    // The numbers count the nets of the `eda` file.
    let nets: Vec<String> = files["steps/pcb/eda/data"]
        .lines()
        .filter_map(|l| l.strip_prefix("NET "))
        .map(|l| l.split(';').next().unwrap().trim().to_owned())
        .collect();
    let mut out = BTreeSet::new();
    for side in ["top", "bot"] {
        // KiCad leaves out a side without parts.
        let name = format!("steps/pcb/layers/comp_+_{side}/components");
        let Some(text) = files.get(&name) else {
            continue;
        };
        let mut part = (0, (0.0, 0.0), 0.0, false, String::new());
        for l in text.lines() {
            let w: Vec<&str> = l.split_whitespace().collect();
            let n = |i: usize| w[i].parse::<f64>().unwrap();
            match w.first() {
                Some(&"CMP") => {
                    assert_eq!(w[5] == "M", side == "bot");
                    part = (n(1) as usize, (n(2), n(3)), n(4), w[5] == "M", w[6].into());
                }
                Some(&"TOP") => {
                    let (name, (x, y)) = &packages[part.0][n(1) as usize];
                    let p = turn((if part.3 { -x } else { *x }, *y), -part.2);
                    let (got, at) = ((n(2), n(3)), add(p, part.1));
                    let off = (got.0 - at.0).hypot(got.1 - at.1);
                    assert!(!whole || off < 0.002, "{} {l} {at:?}", part.4);
                    let net = &nets[n(6) as usize];
                    let net = if net == "$NONE$" {
                        String::new()
                    } else {
                        plain(net)
                    };
                    let half = if part.3 && !whole { 180.0 } else { 0.0 };
                    let angle = |a: f64| (a + half).round() as i64 % 360;
                    let (part, turned) = (part.4.clone(), angle(part.2));
                    out.insert((part, turned, pin_name(name), angle(n(4)), near(got), net));
                }
                _ => {}
            }
        }
    }
    out
}
#[test]
fn odb_is_the_board_kicad_writes() {
    for (tag, p) in [("two", two()), ("four", four()), ("bare", bare())] {
        let files: Files = cc_fab::odb(&p)
            .unwrap()
            .into_iter()
            .map(|(n, b)| (n, String::from_utf8(b).unwrap()))
            .collect();
        let matrix = odb_matrix(&files);
        for (_, name, start, end) in &matrix {
            assert!(
                files.contains_key(&format!("steps/pcb/layers/{name}/features")),
                "{name}"
            );
            assert!(start.is_empty() || matrix.iter().any(|l| l.1 == *start));
            assert!(end.is_empty() || matrix.iter().any(|l| l.1 == *end));
        }
        for name in files.keys() {
            assert_eq!(*name, name.to_lowercase());
        }
        let nets = odb_nets(&files);
        let pins = odb_pins(&files, true);
        let args = [
            "odb",
            "--precision",
            "6",
            "--compression",
            "none",
            "-o",
            "odb",
        ];
        let Some(dir) = kicad(&p, &format!("odb{tag}"), &args) else {
            continue;
        };
        let mut theirs = Files::new();
        read(&dir.join("odb"), "", &mut theirs);
        std::fs::remove_dir_all(dir).unwrap();
        same("pins", pins, odb_pins(&theirs, false));
        // KiCad starts fills and turned lines elsewhere, so only pads are compared by place.
        let pads = |n: BTreeSet<OdbNet>| -> BTreeSet<_> {
            // Its polygon pads, alone on this net, are areas too; `pins` and the ink cover them.
            let polygon = plain(&format!("{LONG} 2"));
            let all = n.into_iter();
            all.filter(|f| f.2 == 'P' && f.0 != polygon).collect()
        };
        same("nets", pads(nets), pads(odb_nets(&theirs)));
        let of = |files: &Files, kind: &str| -> Vec<(String, String, String, String)> {
            odb_matrix(files)
                .into_iter()
                .filter(|l| l.0 == kind)
                .collect()
        };
        for kind in ["signal", "solder_mask", "solder_paste"] {
            let (a, b) = (of(&files, kind), of(&theirs, kind));
            assert_eq!(a.len(), b.len(), "{kind}");
            for (a, b) in a.iter().zip(&b) {
                let (x, y) = (odb_features(&files, &a.1), odb_features(&theirs, &b.1));
                x.ink.check(&y.ink, &format!("{tag} ODB++ {}", a.1));
            }
        }
        let drills = |files: &Files| {
            let copper = of(files, "signal");
            let rank = |n: &str| copper.iter().position(|l| l.1 == n);
            let mut round = BTreeSet::new();
            let mut slots = Ink::new();
            for (_, name, a, b) in of(files, "drill") {
                for (kind, at, symbol, use_) in odb_features(files, &name).all {
                    if kind == 'P' && !symbol.starts_with("oval") {
                        let use_ = use_.chars().nth(2).unwrap();
                        let d: f64 = symbol[1..].parse().unwrap();
                        round.insert((rank(&a), rank(&b), near(at), d as i64, use_));
                    }
                }
                let ink = odb_features(files, &name).ink;
                slots.on.iter_mut().zip(ink.on).for_each(|(a, b)| *a |= b);
            }
            (round, slots)
        };
        let ((a, x), (b, y)) = (drills(&files), drills(&theirs));
        same("round holes", a, b);
        x.check(&y, &format!("{tag} ODB++ holes with slots"));
        let profile = |f: &Files| {
            let mut ink = Ink::new();
            surfaces(&f["steps/pcb/profile"], &mut ink, &|p| p, true);
            ink
        };
        profile(&files).check(&profile(&theirs), &format!("{tag} ODB++ profile"));
    }
}
#[test]
fn the_archive_unpacks_to_the_folder() {
    let p = four();
    let dir = std::env::temp_dir().join(format!("cc-handoff-tgz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.tgz"), cc_fab::odb_tgz(&p).unwrap()).unwrap();
    let Ok(out) = Command::new("tar")
        .args(["-xzf", "a.tgz"])
        .current_dir(&dir)
        .output()
    else {
        println!("SKIPPED: there is no tar");
        return;
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut got = Files::new();
    read(&dir.join("divider"), "", &mut got);
    std::fs::remove_dir_all(&dir).unwrap();
    let want = cc_fab::odb(&p).unwrap();
    assert_eq!(got.len(), want.len());
    for (name, bytes) in want.iter().filter(|f| f.0 != "misc/info") {
        assert_eq!(got[name].as_bytes(), bytes, "{name}");
    }
}
#[test]
fn boards_that_cannot_be_made_are_refused() {
    let mut p = four();
    p.board.as_mut().unwrap().outline.pop();
    assert!(cc_fab::ipc2581(&p).unwrap_err().contains("not closed"));
    assert!(cc_fab::odb(&p).unwrap_err().contains("not closed"));
    assert!(cc_fab::ipc356(&p).is_ok(), "the netlist has no edge");
    let mut p = four();
    for z in p.board.as_mut().unwrap().zones.values_mut() {
        z.filled_at = None;
    }
    assert!(cc_fab::ipc2581(&p).unwrap_err().contains("pour.fill"));
    assert!(cc_fab::odb(&p).unwrap_err().contains("pour.fill"));
}
/// 5,000 pads and 2,500 tracks. The time limit only holds in release builds.
#[test]
fn a_large_board_is_quick() {
    let mut p = two();
    let b = p.board.as_mut().unwrap();
    let part = b.footprints.values().nth(1).unwrap().clone();
    let line = |a, b| Drawing {
        layer: EDGE,
        width: Nm(0),
        kind: DrawingKind::Seg(Seg::Line { a, b }),
    };
    let c = [(-5.0, -5.0), (205.0, -5.0), (205.0, 155.0), (-5.0, 155.0)].map(|(x, y)| Pt::mm(x, y));
    b.outline = (0..4).map(|i| line(c[i], c[(i + 1) % 4])).collect();
    b.footprints.clear();
    b.zones.clear();
    for i in 0..2500u32 {
        let at = Pt::mm(f64::from(i % 50) * 4.0, f64::from(i / 50) * 3.0);
        let mut f = part.clone();
        (f.at, f.symbol, f.designator) = (at, None, format!("R{i}"));
        f.nets = [("1", i), ("2", i + 1)]
            .map(|(pin, n)| (pin.into(), NetName(format!("N{n}"))))
            .into();
        b.footprints.insert(FootprintId(5000 + u128::from(i)), f);
        let seg = Seg::Line {
            a: at,
            b: at + Pt::mm(1.0, 1.0),
        };
        let t = Track {
            net: Some(NetName(format!("N{i}"))),
            layer: F_CU,
            width: Nm(200_000),
            seg,
            locked: false,
        };
        b.tracks.insert(TrackId(5000 + u128::from(i)), t);
    }
    let clock = std::time::Instant::now();
    let mut lap = std::time::Duration::ZERO;
    let mut step = |name: &str| {
        let now = clock.elapsed();
        println!("{name}: {:?}", now - lap);
        if !cfg!(debug_assertions) {
            assert!((now - lap).as_secs_f64() < 2.0, "{name}");
        }
        lap = now;
    };
    cc_fab::ipc356(&p).unwrap();
    step("IPC-D-356A");
    cc_fab::ipc2581(&p).unwrap();
    step("IPC-2581");
    cc_fab::odb_tgz(&p).unwrap();
    step("ODB++");
    cc_fab::gerbers(&p).unwrap();
    step("Gerber");
}
