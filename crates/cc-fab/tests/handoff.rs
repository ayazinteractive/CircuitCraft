//! IPC-D-356A, IPC-2581 and ODB++, compared with the model and with what KiCad writes for the same board.
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

const KICAD: &str = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli";
const IN1: LayerId = LayerId(1);
const IN2: LayerId = LayerId(2);
const LONG: &str = "a net name <that> is \"far\" too long & odd";

/// Two layers, routed and poured.
fn two() -> Project {
    let v: serde_json::Value = serde_json::from_str(include_str!("routed_board.json")).unwrap();
    let mut p: Project = serde_json::from_value(v.clone()).unwrap();
    // The model does not read fills from a file, so they are put back here.
    for (id, z) in &mut p.board.as_mut().unwrap().zones {
        let fill = &v["board"]["zones"][String::from(*id)]["fill"];
        z.fill = serde_json::from_value(fill.clone()).unwrap();
        assert!(!z.fill.is_empty());
    }
    p
}
fn pad(n: &str, x: f64, y: f64, rot: i32, size: (f64, f64), shape: PadShape) -> Pad {
    Pad {
        margin: Default::default(),
        number: n.into(),
        at: Pt::mm(x, y),
        rot: Angle(rot),
        size: Pt::mm(size.0, size.1),
        shape,
        drill: None,
        layers: vec![F_CU, F_MASK, F_PASTE],
    }
}
/// Four layers with every pad shape at odd angles on both sides, a slot, a bare hole, a blind via, arcs and a cutout.
fn four() -> Project {
    let mut p = two();
    let b = p.board.as_mut().unwrap();
    let i = b.layers.iter().position(|l| l.id == B_CU).unwrap();
    let layer = |id: u16, name: &str, kind, um: i64| Layer {
        id: LayerId(id),
        name: name.into(),
        kind,
        thickness: Nm(um * 1000),
        epsilon_r: (kind == LayerKind::Dielectric).then_some(4.2),
    };
    b.layers.splice(
        i..i,
        [
            layer(1, "GND/plane", LayerKind::Copper, 18),
            layer(101, "Core", LayerKind::Dielectric, 1000),
            layer(2, "gnd plane", LayerKind::Copper, 18),
            layer(102, "Prepreg", LayerKind::Dielectric, 200),
        ],
    );
    let ell = [
        (-0.5, -0.5),
        (0.7, -0.5),
        (0.7, 0.1),
        (0.0, 0.8),
        (-0.5, 0.8),
    ];
    let round = PadShape::RoundRect {
        radius: Nm(250_000),
    };
    let mut pads = vec![
        pad("1", -3.0, 0.0, 0, (1.4, 1.0), round),
        pad("2", -1.0, 0.0, 0, (1.0, 1.8), PadShape::Oval),
        pad("3", 1.0, 0.0, 30_000, (1.2, 0.7), PadShape::Rect),
        pad(
            "4",
            3.0,
            0.0,
            0,
            (1.0, 1.0),
            PadShape::Polygon(ell.map(|(x, y)| Pt::mm(x, y)).into()),
        ),
        pad("5", 0.0, 2.5, 90_000, (2.6, 1.4), PadShape::Oval),
        pad("", 3.0, 2.5, 0, (1.0, 1.0), PadShape::Round),
        pad("7", -3.0, 2.5, 0, (1.0, 1.0), PadShape::Rect),
    ];
    let hole = |w, h, plated| {
        Some(Drill {
            size: Pt::mm(w, h),
            plated,
        })
    };
    pads[4].drill = hole(1.6, 0.6, true);
    pads[4].layers = vec![F_CU, B_CU, F_MASK, B_MASK];
    pads[5].drill = hole(1.0, 1.0, false);
    pads[5].layers = vec![];
    pads[6].layers = vec![F_CU, F_MASK];
    for (i, x, rot, back) in [
        (1, 9.0, 45_000, false),
        (2, 20.0, 90_000, true),
        (3, 31.0, 200_000, true),
    ] {
        let net = |n: &str, v: &str| (n.to_string(), NetName(v.into()));
        let f = Placed {
            symbol: None,
            designator: format!("U{i}"),
            footprint: Footprint {
                name: "Mixed".into(),
                pads: pads.clone(),
                ..Default::default()
            },
            at: Pt::mm(x, 24.0),
            rot: Angle(rot),
            back,
            locked: false,
            nets: [
                net("1", LONG),
                net("5", "other"),
                net("4", &format!("{LONG} 2")),
            ]
            .into(),
            not_fitted: false,
            value: String::new(),
        };
        b.footprints.insert(FootprintId(1000 + i), f);
    }
    for (i, layer) in [(1, F_CU), (2, IN1), (3, IN2)] {
        let seg = Seg::Arc {
            a: Pt::mm(34.0, 4.0),
            mid: Pt::mm(36.0, 2.0),
            b: Pt::mm(38.0, 4.0),
        };
        let t = Track {
            net: Some(NetName("other".into())),
            layer,
            width: Nm(100_000 * i64::from(layer.0 + 2)),
            seg,
            locked: false,
        };
        b.tracks.insert(TrackId(1000 + i), t);
    }
    let via = Via {
        net: Some(NetName("other".into())),
        at: Pt::mm(34.0, 4.0),
        size: Nm(700_000),
        drill: Nm(300_000),
        from: F_CU,
        to: IN1,
        locked: false,
    };
    b.vias.insert(ViaId(1000), via);
    let circle = |x| DrawingKind::Circle {
        c: Pt::mm(x, 2.0),
        r: Nm(800_000),
    };
    let triangle = DrawingKind::Poly(Poly {
        outer: vec![Pt::mm(12.0, 1.0), Pt::mm(14.0, 1.0), Pt::mm(13.0, 3.0)],
        holes: vec![],
    });
    for (i, layer, width, kind) in [
        (1, F_CU, 200_000, triangle),
        (2, B_CU, 0, circle(16.0)),
        (3, B_CU, 300_000, circle(19.0)),
        (4, EDGE, 100_000, circle(29.0)),
    ] {
        let width = Nm(width);
        b.drawings
            .insert(ShapeId(1000 + i), Drawing { layer, width, kind });
    }
    p
}

/// Without the pours, which hide the pads and tracks of their layer.
fn bare() -> Project {
    let mut p = four();
    p.board.as_mut().unwrap().zones.clear();
    p
}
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
type P = (f64, f64);
/// Rounded to 10 um: KiCad rounds turned pads on its own.
fn near(p: P) -> (i64, i64) {
    ((p.0 * 100.0).round() as i64, (p.1 * 100.0).round() as i64)
}
fn turn((x, y): P, degrees: f64) -> P {
    let (s, c) = degrees.to_radians().sin_cos();
    (x * c - y * s, x * s + y * c)
}
fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}
/// Letters and digits only: every writer replaces other characters in its own way.
fn plain(s: &str) -> String {
    let low = s.to_lowercase();
    low.chars().filter(|c| c.is_alphanumeric()).collect()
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

/// Pixels of 20 um over the board and 1 mm around it, y up.
const PIXEL: f64 = 0.02;
struct Ink {
    w: usize,
    h: usize,
    on: Vec<bool>,
}
impl Ink {
    fn new() -> Self {
        let (w, h) = (2100, 1600);
        Ink {
            w,
            h,
            on: vec![false; w * h],
        }
    }
    fn cells(lo: f64, hi: f64, from: f64, n: usize) -> std::ops::Range<usize> {
        let cell = |v: f64| ((v - from) / PIXEL - 0.5).ceil().max(0.0) as usize;
        cell(lo).min(n)..cell(hi).min(n)
    }
    fn line(&mut self, a: P, b: P, r: f64, dark: bool) {
        let d = (b.0 - a.0, b.1 - a.1);
        let l = d.0 * d.0 + d.1 * d.1;
        for y in Self::cells(a.1.min(b.1) - r, a.1.max(b.1) + r, -31.0, self.h) {
            for x in Self::cells(a.0.min(b.0) - r, a.0.max(b.0) + r, -1.0, self.w) {
                let p = (
                    (x as f64 + 0.5) * PIXEL - 1.0 - a.0,
                    (y as f64 + 0.5) * PIXEL - 31.0 - a.1,
                );
                let t = if l == 0.0 {
                    0.0
                } else {
                    ((p.0 * d.0 + p.1 * d.1) / l).clamp(0.0, 1.0)
                };
                if (p.0 - t * d.0).hypot(p.1 - t * d.1) <= r {
                    self.on[y * self.w + x] = dark;
                }
            }
        }
    }
    fn path(&mut self, path: &[P], width: f64, dark: bool) {
        for w in path.windows(2) {
            self.line(w[0], w[1], width / 2.0, dark);
        }
    }
    /// The first ring without the others.
    fn fill(&mut self, rings: &[Vec<P>], dark: bool) {
        for y in 0..self.h {
            let v = (y as f64 + 0.5) * PIXEL - 31.0;
            let mut cuts = Vec::new();
            for r in rings {
                for (a, b) in r.iter().zip(r.iter().cycle().skip(1)) {
                    if (a.1 > v) != (b.1 > v) {
                        cuts.push(a.0 + (b.0 - a.0) * (v - a.1) / (b.1 - a.1));
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            for c in cuts.chunks(2) {
                for x in Self::cells(c[0], c[1], -1.0, self.w) {
                    self.on[y * self.w + x] = dark;
                }
            }
        }
    }
    /// Compares pixel by pixel, so a moved shape does not cancel out.
    fn check(&self, other: &Ink, what: &str) {
        let count = |i: &Ink| i.on.iter().filter(|p| **p).count();
        let differ = self.on.iter().zip(&other.on).filter(|(a, b)| a != b);
        let (differ, mm2) = (differ.count(), PIXEL * PIXEL);
        println!(
            "{what}: ours {:.3} mm2, KiCad {:.3} mm2, differ {:.4} mm2",
            count(self) as f64 * mm2,
            count(other) as f64 * mm2,
            differ as f64 * mm2
        );
        // The board has 1200 mm2.
        assert!(differ as f64 * mm2 < 0.02, "{what}");
    }
}
fn arc(a: P, b: P, c: P, clockwise: bool) -> Vec<P> {
    let angle = |p: P| (p.1 - c.1).atan2(p.0 - c.0);
    let sign = if clockwise { -1.0 } else { 1.0 };
    let mut sweep = (sign * (angle(b) - angle(a))).rem_euclid(std::f64::consts::TAU);
    if sweep < 1e-9 {
        sweep = std::f64::consts::TAU;
    }
    let r = (a.0 - c.0).hypot(a.1 - c.1);
    let at = |i: i32| {
        let t = angle(a) + sign * sweep * f64::from(i) / 64.0;
        (c.0 + r * t.cos(), c.1 + r * t.sin())
    };
    (0..=64).map(at).collect()
}
fn boxed(w: f64, h: f64) -> Vec<P> {
    let (x, y) = (w / 2.0, h / 2.0);
    vec![(-x, -y), (x, -y), (x, y), (-x, y)]
}

// --- IPC-D-356A ---

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Test {
    kind: String,
    net: String,
    part: String,
    pin: String,
    /// um and plating
    drill: Option<(i64, char)>,
    access: u32,
    at: (i64, i64),
    size: (i64, i64),
    mask: String,
}
/// Reads by column, as the format is defined.
fn test_points(text: &str) -> Vec<Test> {
    let unit = if text.contains("UNITS CUST 1") {
        1.0
    } else {
        2.54
    };
    let mut alias = BTreeMap::new();
    let mut out = Vec::new();
    for l in text.lines() {
        if let Some(a) = l.strip_prefix("P  NNAME") {
            let (short, long) = a.trim().split_once(' ').unwrap();
            alias.insert(format!("NNAME{short}"), long.to_owned());
            // KiCad leaves the first letters out where it uses the name.
            alias.insert(short.to_owned(), long.to_owned());
            continue;
        }
        if l.starts_with(['P', 'C', '9']) {
            continue;
        }
        assert_eq!(l.chars().count(), 80, "{l}");
        let col = |a: usize, b: usize| l[a - 1..b].trim();
        let n = |a, b| (col(a, b).parse::<f64>().unwrap_or(0.0) * unit).round();
        let net = col(4, 17).to_owned();
        let net = alias.get(&net).cloned().unwrap_or(net);
        // Tens of micrometres: the coarser file has steps of 2.54 um.
        let ten = |v: f64| (v / 10.0).round() as i64;
        out.push(Test {
            kind: col(1, 3).into(),
            net: plain(&net),
            part: col(21, 26).into(),
            pin: col(28, 31).into(),
            drill: (col(33, 33) == "D").then(|| (ten(n(34, 37)), l.as_bytes()[37] as char)),
            access: col(40, 41).parse().unwrap(),
            at: (ten(n(43, 49)), ten(n(51, 57))),
            size: (ten(n(59, 62)), ten(n(64, 67))),
            mask: col(73, 80).into(),
        });
    }
    out
}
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

#[derive(Debug, Default)]
struct Node {
    name: String,
    attributes: BTreeMap<String, String>,
    kids: Vec<Node>,
}
/// Strict enough: every tag is closed, every attribute is quoted, and only the five known entities occur.
fn xml(text: &str) -> Node {
    let unescape = |s: &str| {
        let mut out = String::new();
        let mut parts = s.split('&');
        out.push_str(parts.next().unwrap());
        for part in parts {
            let (e, rest) = part.split_once(';').expect("a lone &");
            out.push(match e {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" | "#39" => '\'',
                other => panic!("{other}"),
            });
            out.push_str(rest);
        }
        out
    };
    let mut stack = vec![Node::default()];
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        assert!(rest[..i].trim().is_empty(), "text between tags");
        let end = i + rest[i..].find('>').unwrap();
        let tag = &rest[i + 1..end];
        rest = &rest[end + 1..];
        if tag.starts_with('?') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let done = stack.pop().unwrap();
            assert_eq!(done.name, name.trim());
            stack.last_mut().unwrap().kids.push(done);
            continue;
        }
        let (body, empty) = match tag.strip_suffix('/') {
            Some(b) => (b, true),
            None => (tag, false),
        };
        let (name, mut more) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
        let mut n = Node {
            name: name.into(),
            ..Default::default()
        };
        while let Some((key, value)) = more.split_once("=\"") {
            let (value, after) = value.split_once('"').unwrap();
            let old = n.attributes.insert(key.trim().into(), unescape(value));
            assert!(old.is_none(), "{key} twice");
            more = after;
        }
        assert!(more.trim().is_empty(), "{tag}");
        if empty {
            stack.last_mut().unwrap().kids.push(n);
        } else {
            stack.push(n);
        }
    }
    assert_eq!(stack.len(), 1);
    stack.pop().unwrap().kids.pop().unwrap()
}
impl Node {
    fn get(&self, key: &str) -> &str {
        self.attributes.get(key).map_or("", String::as_str)
    }
    fn num(&self, key: &str) -> f64 {
        self.get(key)
            .parse()
            .unwrap_or_else(|_| panic!("{key} {self:?}"))
    }
    fn at(&self) -> P {
        (self.num("x"), self.num("y"))
    }
    fn kid(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find(|k| k.name == name)
    }
    /// Every node of that name, at any depth.
    fn all<'a>(&'a self, name: &'a str) -> Vec<&'a Node> {
        let mut out = Vec::new();
        let mut open = vec![self];
        while let Some(n) = open.pop() {
            if n.name == name {
                out.push(n);
            }
            open.extend(n.kids.iter().rev());
        }
        out
    }
    fn named<'a>(&'a self, name: &'a str, key: &str, value: &str) -> &'a Node {
        let mut all = self.all(name).into_iter();
        all.find(|n| n.get(key) == value)
            .unwrap_or_else(|| panic!("no {name} {key}={value}"))
    }
}
fn ring(n: &Node) -> Vec<P> {
    let mut out: Vec<P> = Vec::new();
    for k in &n.kids {
        match k.name.as_str() {
            "PolyBegin" | "PolyStepSegment" => out.push(k.at()),
            "PolyStepCurve" => {
                let c = (k.num("centerX"), k.num("centerY"));
                let from = *out.last().unwrap();
                out.extend(arc(from, k.at(), c, k.get("clockwise") == "true"));
            }
            _ => {}
        }
    }
    out
}
struct Shapes<'a> {
    by_id: BTreeMap<&'a str, &'a Node>,
}
impl Shapes<'_> {
    fn pen(&self, n: &Node) -> Option<f64> {
        let own = n.kid("LineDesc").map(|l| l.num("lineWidth"));
        own.or_else(|| {
            let id = n.kid("LineDescRef")?.get("id").to_owned();
            Some(self.by_id[id.as_str()].kids[0].num("lineWidth"))
        })
    }
    fn draw(&self, ink: &mut Ink, n: &Node, to: &dyn Fn(P) -> P, dark: bool) {
        let all = |v: Vec<P>| v.into_iter().map(to).collect::<Vec<P>>();
        let hollow = n
            .kid("FillDesc")
            .is_some_and(|f| f.get("fillProperty") == "HOLLOW");
        match n.name.as_str() {
            "Circle" => {
                let d = n.num("diameter");
                match self.pen(n).filter(|_| hollow) {
                    Some(w) => {
                        let path = arc((d / 2.0, 0.0), (d / 2.0, 0.0), (0.0, 0.0), false);
                        ink.path(&all(path), w, dark);
                    }
                    None => ink.line(to((0.0, 0.0)), to((0.0, 0.0)), d / 2.0, dark),
                }
            }
            "RectCenter" => {
                ink.fill(&[all(boxed(n.num("width"), n.num("height")))], dark);
            }
            "RectRound" | "Oval" => {
                let (w, h) = (n.num("width"), n.num("height"));
                let r = if n.name == "Oval" {
                    w.min(h) / 2.0
                } else {
                    n.num("radius")
                };
                let mut inner = all(boxed(w - 2.0 * r, h - 2.0 * r));
                ink.fill(&[inner.clone()], dark);
                inner.push(inner[0]);
                ink.path(&inner, 2.0 * r, dark);
            }
            "Contour" => {
                let area = n.kid("Polygon").unwrap();
                let hollow = area.kid("FillDesc").is_some();
                let holes = n.kids.iter().filter(|k| k.name == "Cutout");
                let rings: Vec<Vec<P>> = std::iter::once(area)
                    .chain(holes)
                    .map(|r| all(ring(r)))
                    .collect();
                if !hollow {
                    ink.fill(&rings, dark);
                }
                if let Some(w) = self.pen(area) {
                    ink.path(&rings[0], w, dark);
                }
            }
            "Line" => {
                let (a, b) = (
                    (n.num("startX"), n.num("startY")),
                    (n.num("endX"), n.num("endY")),
                );
                ink.path(&all(vec![a, b]), self.pen(n).unwrap(), dark);
            }
            "Arc" => {
                let (a, b) = (
                    (n.num("startX"), n.num("startY")),
                    (n.num("endX"), n.num("endY")),
                );
                let c = (n.num("centerX"), n.num("centerY"));
                let path = arc(a, b, c, n.get("clockwise") == "true");
                ink.path(&all(path), self.pen(n).unwrap(), dark);
            }
            "Polyline" => ink.path(&all(ring(n)), self.pen(n).unwrap(), dark),
            "StandardPrimitiveRef" | "UserPrimitiveRef" => {
                for k in &self.by_id[n.get("id")].kids {
                    self.draw(ink, k, to, dark);
                }
            }
            "UserSpecial" => n.kids.iter().for_each(|k| self.draw(ink, k, to, dark)),
            "Pad" | "Features" => {
                let angle = n.kid("Xform").map_or(0.0, |x| x.num("rotation"));
                let at = n.kid("Location").map_or((0.0, 0.0), Node::at);
                for k in &n.kids {
                    self.draw(ink, k, &|p| to(add(turn(p, angle), at)), dark);
                }
            }
            _ => {}
        }
    }
}
fn shapes(root: &Node) -> Shapes<'_> {
    let ids = ["EntryLineDesc", "EntryStandard", "EntryUser"];
    let all = ids.iter().flat_map(|n| root.all(n));
    Shapes {
        by_id: all.map(|n| (n.get("id"), n)).collect(),
    }
}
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
        [
            "Content",
            "LogisticHeader",
            "HistoryRecord",
            "Bom",
            "Ecad",
            "Avl"
        ]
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

type Files = BTreeMap<String, String>;
fn read(dir: &Path, below: &str, out: &mut Files) {
    for f in std::fs::read_dir(dir.join(below)).unwrap().flatten() {
        let name = format!("{below}{}", f.file_name().to_string_lossy());
        if f.path().is_dir() {
            read(dir, &format!("{name}/"), out);
        } else {
            let text = String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()).into_owned();
            out.insert(name, text);
        }
    }
}
fn nums(s: &str) -> Vec<f64> {
    s.split_whitespace().map_while(|w| w.parse().ok()).collect()
}
struct Features {
    ink: Ink,
    /// Kind, first point, symbol and attributes of each feature.
    all: Vec<(char, P, String, String)>,
}
fn odb_shape(ink: &mut Ink, files: &Files, name: &str, to: &dyn Fn(P) -> P, dark: bool) {
    let size = |s: &str| -> Vec<f64> {
        let parts = s.split('x').map(|v| v.trim_start_matches('r'));
        parts.map(|v| v.parse::<f64>().unwrap() / 1000.0).collect()
    };
    let round = |ink: &mut Ink, w: f64, h: f64, r: f64| {
        let inner = boxed(w - 2.0 * r, h - 2.0 * r);
        let mut inner: Vec<P> = inner.into_iter().map(to).collect();
        ink.fill(&[inner.clone()], dark);
        inner.push(inner[0]);
        ink.path(&inner, 2.0 * r, dark);
    };
    if let Some(s) = name.strip_prefix("donut_r") {
        let (v, c) = (size(s), (0.0, 0.0));
        let r = ((v[0] + v[1]) / 4.0, 0.0);
        let path: Vec<P> = arc(r, r, c, false).into_iter().map(to).collect();
        ink.path(&path, (v[0] - v[1]) / 2.0, dark);
    } else if let Some(s) = name.strip_prefix("rect") {
        let v = size(s);
        round(ink, v[0], v[1], v.get(2).copied().unwrap_or(0.0));
    } else if let Some(s) = name.strip_prefix("oval") {
        let v = size(s);
        round(ink, v[0], v[1], v[0].min(v[1]) / 2.0);
    } else if let Some(d) = name.strip_prefix('r').and_then(|d| d.parse::<f64>().ok()) {
        ink.line(to((0.0, 0.0)), to((0.0, 0.0)), d / 2000.0, dark);
    } else if let Some(d) = name.strip_prefix('s').and_then(|d| d.parse::<f64>().ok()) {
        round(ink, d / 1000.0, d / 1000.0, 0.0);
    } else {
        let file = files
            .iter()
            .find(|f| f.0.to_lowercase() == format!("symbols/{}/features", name.to_lowercase()));
        surfaces(
            file.unwrap_or_else(|| panic!("no symbol {name}")).1,
            ink,
            to,
        );
    }
}
fn surfaces(text: &str, ink: &mut Ink, to: &dyn Fn(P) -> P) {
    let mut rings: Vec<Vec<P>> = Vec::new();
    for l in text.lines() {
        let v = nums(l.get(2..).unwrap_or(""));
        match l.split(' ').next().unwrap() {
            "OB" => rings.push(vec![(v[0], v[1])]),
            "OS" => rings.last_mut().unwrap().push((v[0], v[1])),
            "OC" => {
                let r = rings.last_mut().unwrap();
                r.extend(arc(
                    *r.last().unwrap(),
                    (v[0], v[1]),
                    (v[2], v[3]),
                    l.ends_with('Y'),
                ));
            }
            "SE" => {
                let all: Vec<Vec<P>> = rings
                    .iter()
                    .map(|r| r.iter().map(|p| to(*p)).collect())
                    .collect();
                ink.fill(&all, true);
                rings.clear();
            }
            _ => {}
        }
    }
}
fn odb_features(files: &Files, layer: &str) -> Features {
    let text = &files[&format!("steps/pcb/layers/{layer}/features")];
    let mut out = Features {
        ink: Ink::new(),
        all: Vec::new(),
    };
    let mut symbols: BTreeMap<usize, &str> = BTreeMap::new();
    let mut surface = String::new();
    let mut count = None;
    for l in text.lines() {
        let (line, attributes) = l.split_once(';').unwrap_or((l, ""));
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(first) = words.first() else { continue };
        if let Some(n) = first.strip_prefix('$') {
            symbols.insert(n.parse().unwrap(), words[1]);
            continue;
        }
        let v = nums(&words[1..].join(" "));
        let mut add = |kind, p, symbol: &str| {
            out.all.push((kind, p, symbol.into(), attributes.into()));
        };
        match *first {
            "F" => count = Some(v[0] as usize),
            "P" => {
                let (s, at, dark) = (symbols[&(v[2] as usize)], (v[0], v[1]), words[4] == "P");
                let tail: Vec<f64> = nums(&words[6..].join(" "));
                // Clockwise; KiCad means 9 as turned, then mirrored. We never write it.
                let (mirror, angle) = match tail[..] {
                    [n] => (n > 3.0, 90.0 * (n % 4.0)),
                    [k, a] => (k == 9.0, a),
                    _ => panic!("{l}"),
                };
                add('P', at, s);
                let to = |p: P| {
                    let (x, y) = turn(p, -angle);
                    crate::add((if mirror { -x } else { x }, y), at)
                };
                odb_shape(&mut out.ink, files, s, &to, dark);
            }
            "L" | "A" => {
                let (a, b) = ((v[0], v[1]), (v[2], v[3]));
                let is_arc = *first == "A";
                let s = symbols[&(v[if is_arc { 6 } else { 4 }] as usize)];
                add(first.chars().next().unwrap(), a, s);
                let w = s[1..].parse::<f64>().unwrap() / 1000.0;
                let path = if is_arc {
                    arc(a, b, (v[4], v[5]), line.trim().ends_with('Y'))
                } else {
                    vec![a, b]
                };
                out.ink.path(&path, w, true);
            }
            "S" => add('S', (0.0, 0.0), ""),
            "OB" | "OS" | "OC" | "OE" | "SE" => {
                surface.push_str(line.trim());
                surface.push('\n');
                if *first == "SE" {
                    surfaces(&surface, &mut out.ink, &|p| p);
                    surface.clear();
                }
            }
            _ => {}
        }
    }
    assert_eq!(count, Some(out.all.len()), "{layer}");
    out
}
/// (type, name, start, end) from the top to the bottom.
fn odb_matrix(files: &Files) -> Vec<(String, String, String, String)> {
    let get = |b: &str, k: &str| {
        let line = b
            .lines()
            .find_map(|l| l.trim().strip_prefix(&format!("{k}=")));
        line.unwrap_or("").to_lowercase()
    };
    let blocks = files["matrix/matrix"].split("LAYER {").skip(1);
    blocks
        .map(|b| {
            (
                get(b, "TYPE"),
                get(b, "NAME"),
                get(b, "START_NAME"),
                get(b, "END_NAME"),
            )
        })
        .collect()
}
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
            surfaces(&f["steps/pcb/profile"], &mut ink, &|p| p);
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
