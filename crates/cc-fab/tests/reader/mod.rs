//! Readers of the exchange formats for the tests, written from what is published about them and not from our writers.
#![allow(dead_code)]
use cc_model::*;
use std::collections::BTreeMap;
use std::path::Path;

pub type P = (f64, f64);
pub fn turn((x, y): P, degrees: f64) -> P {
    let (s, c) = degrees.to_radians().sin_cos();
    (x * c - y * s, x * s + y * c)
}
pub fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}
/// A picture, y up. The usual one has pixels of 20 um over the board of 40 x 30 mm and 1 mm around it.
#[derive(Clone)]
pub struct Ink {
    pub pixel: f64,
    pub x0: f64,
    pub y0: f64,
    pub w: usize,
    pub h: usize,
    pub on: Vec<bool>,
}
impl Ink {
    pub fn new() -> Self {
        Ink::over((-1.0, -31.0), (41.0, 1.0), 0.02)
    }
    pub fn over(lo: P, hi: P, pixel: f64) -> Self {
        let n = |a: f64, b: f64| ((b - a) / pixel).round() as usize;
        let (w, h) = (n(lo.0, hi.0), n(lo.1, hi.1));
        Ink {
            pixel,
            x0: lo.0,
            y0: lo.1,
            w,
            h,
            on: vec![false; w * h],
        }
    }
    pub fn cells(&self, lo: f64, hi: f64, from: f64, n: usize) -> std::ops::Range<usize> {
        let cell = |v: f64| ((v - from) / self.pixel - 0.5).ceil().max(0.0) as usize;
        cell(lo).min(n)..cell(hi).min(n)
    }
    pub fn line(&mut self, a: P, b: P, r: f64, dark: bool) {
        let d = (b.0 - a.0, b.1 - a.1);
        let l = d.0 * d.0 + d.1 * d.1;
        for y in self.cells(a.1.min(b.1) - r, a.1.max(b.1) + r, self.y0, self.h) {
            for x in self.cells(a.0.min(b.0) - r, a.0.max(b.0) + r, self.x0, self.w) {
                let p = (
                    (x as f64 + 0.5) * self.pixel + self.x0 - a.0,
                    (y as f64 + 0.5) * self.pixel + self.y0 - a.1,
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
    pub fn path(&mut self, path: &[P], width: f64, dark: bool) {
        for w in path.windows(2) {
            self.line(w[0], w[1], width / 2.0, dark);
        }
    }
    /// The first ring without the others.
    pub fn fill(&mut self, rings: &[Vec<P>], dark: bool) {
        let ys = || rings.iter().flatten().map(|p| p.1);
        let (lo, hi) = (ys().fold(f64::MAX, f64::min), ys().fold(f64::MIN, f64::max));
        for y in self.cells(lo, hi, self.y0, self.h) {
            let v = (y as f64 + 0.5) * self.pixel + self.y0;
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
                for x in self.cells(c[0], c[1], self.x0, self.w) {
                    self.on[y * self.w + x] = dark;
                }
            }
        }
    }
    pub fn area(&self) -> f64 {
        self.on.iter().filter(|p| **p).count() as f64 * self.pixel * self.pixel
    }
    /// Compares pixel by pixel, so a moved shape does not cancel out.
    pub fn differ(&self, other: &Ink) -> f64 {
        let differ = self.on.iter().zip(&other.on).filter(|(a, b)| a != b);
        differ.count() as f64 * self.pixel * self.pixel
    }
    /// The same, but an edge may lie one pixel further: chords and rounded corners differ by micrometres.
    pub fn apart(&self, other: &Ink) -> usize {
        let near = |i: &Ink, k: usize, on: bool| {
            let rows = [k.wrapping_sub(i.w), k, k + i.w];
            let mut all = rows.iter().flat_map(|r| [r.wrapping_sub(1), *r, r + 1]);
            all.any(|k| i.on.get(k) == Some(&on))
        };
        let both = self.on.iter().zip(&other.on).enumerate();
        let both =
            both.filter(|(k, (a, b))| a != b && !(near(other, *k, **a) && near(self, *k, **b)));
        both.count()
    }
    pub fn check(&self, other: &Ink, what: &str) {
        let (a, b, differ) = (self.area(), other.area(), self.differ(other));
        println!("{what}: ours {a:.3} mm2, theirs {b:.3} mm2, differ {differ:.4} mm2");
        // The board has 1200 mm2.
        assert!(differ < 0.02, "{what}");
    }
}
pub fn arc(a: P, b: P, c: P, clockwise: bool) -> Vec<P> {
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
pub fn boxed(w: f64, h: f64) -> Vec<P> {
    let (x, y) = (w / 2.0, h / 2.0);
    vec![(-x, -y), (x, -y), (x, y), (-x, y)]
}

#[derive(Debug, Default)]
pub struct Node {
    pub name: String,
    pub attributes: BTreeMap<String, String>,
    pub kids: Vec<Node>,
}
/// Strict enough: every tag is closed, every attribute is quoted, and only the five known entities occur.
pub fn xml(text: &str) -> Node {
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
    pub fn get(&self, key: &str) -> &str {
        self.attributes.get(key).map_or("", String::as_str)
    }
    pub fn num(&self, key: &str) -> f64 {
        self.get(key)
            .parse()
            .unwrap_or_else(|_| panic!("{key} {self:?}"))
    }
    pub fn at(&self) -> P {
        (self.num("x"), self.num("y"))
    }
    pub fn kid(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find(|k| k.name == name)
    }
    /// Every node of that name, at any depth.
    pub fn all<'a>(&'a self, name: &'a str) -> Vec<&'a Node> {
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
    pub fn named<'a>(&'a self, name: &'a str, key: &str, value: &str) -> &'a Node {
        let mut all = self.all(name).into_iter();
        all.find(|n| n.get(key) == value)
            .unwrap_or_else(|| panic!("no {name} {key}={value}"))
    }
}
pub fn ring(n: &Node) -> Vec<P> {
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
pub struct Shapes<'a> {
    pub by_id: BTreeMap<&'a str, &'a Node>,
}
impl Shapes<'_> {
    pub fn pen(&self, n: &Node) -> Option<f64> {
        let own = n.kid("LineDesc").map(|l| l.num("lineWidth"));
        own.or_else(|| {
            let id = n.kid("LineDescRef")?.get("id").to_owned();
            Some(self.by_id[id.as_str()].kids[0].num("lineWidth"))
        })
    }
    pub fn draw(&self, ink: &mut Ink, n: &Node, to: &dyn Fn(P) -> P, dark: bool) {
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
            "Pad" | "Features" | "GlobalFiducial" => {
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
pub fn shapes(root: &Node) -> Shapes<'_> {
    let ids = ["EntryLineDesc", "EntryStandard", "EntryUser"];
    let all = ids.iter().flat_map(|n| root.all(n));
    Shapes {
        by_id: all.map(|n| (n.get("id"), n)).collect(),
    }
}
pub type Files = BTreeMap<String, String>;
pub fn read(dir: &Path, below: &str, out: &mut Files) {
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
pub fn nums(s: &str) -> Vec<f64> {
    s.split_whitespace().map_while(|w| w.parse().ok()).collect()
}
pub struct Features {
    pub ink: Ink,
    /// Kind, first point, symbol and attributes of each feature.
    pub all: Vec<(char, P, String, String)>,
}
pub fn odb_shape(ink: &mut Ink, files: &Files, name: &str, to: &dyn Fn(P) -> P, dark: bool) {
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
            dark,
        );
    }
}
pub fn surfaces(text: &str, ink: &mut Ink, to: &dyn Fn(P) -> P, dark: bool) {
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
                ink.fill(&all, dark);
                rings.clear();
            }
            _ => {}
        }
    }
}
pub fn odb_features(files: &Files, layer: &str) -> Features {
    odb_step(files, "pcb", layer, Ink::new(), &|p| p)
}
/// Draws the layer of a step into the picture; `place` puts the step on its panel.
pub fn odb_step(
    files: &Files,
    step: &str,
    layer: &str,
    ink: Ink,
    place: &dyn Fn(P) -> P,
) -> Features {
    let text = &files[&format!("steps/{step}/layers/{layer}/features")];
    let all = Vec::new();
    let mut out = Features { ink, all };
    let mut symbols: BTreeMap<usize, &str> = BTreeMap::new();
    let (mut surface, mut solid) = (String::new(), true);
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
                    place(self::add((if mirror { -x } else { x }, y), at))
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
                let path: Vec<P> = path.into_iter().map(place).collect();
                out.ink
                    .path(&path, w, words[if is_arc { 8 } else { 6 }] == "P");
            }
            "S" => {
                add('S', (0.0, 0.0), "");
                solid = words[1] == "P";
            }
            "OB" | "OS" | "OC" | "OE" | "SE" => {
                surface.push_str(line.trim());
                surface.push('\n');
                if *first == "SE" {
                    surfaces(&surface, &mut out.ink, place, solid);
                    surface.clear();
                }
            }
            _ => {}
        }
    }
    assert_eq!(count, Some(out.all.len()), "{layer}");
    out
}

pub const IN1: LayerId = LayerId(1);
pub const IN2: LayerId = LayerId(2);
pub const LONG: &str = "a net name <that> is \"far\" too long & odd";

/// Two layers, routed and poured.
pub fn two() -> Project {
    let v: serde_json::Value = serde_json::from_str(include_str!("../routed_board.json")).unwrap();
    let mut p: Project = serde_json::from_value(v.clone()).unwrap();
    // The model does not read fills from a file, so they are put back here.
    for (id, z) in &mut p.board.as_mut().unwrap().zones {
        let fill = &v["board"]["zones"][String::from(*id)]["fill"];
        z.fill = serde_json::from_value(fill.clone()).unwrap();
        assert!(!z.fill.is_empty());
    }
    p
}
pub fn pad(n: &str, x: f64, y: f64, rot: i32, size: (f64, f64), shape: PadShape) -> Pad {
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
pub fn four() -> Project {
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
        finish: Default::default(),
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
pub fn bare() -> Project {
    let mut p = four();
    p.board.as_mut().unwrap().zones.clear();
    p
}
/// Rounded to 10 um: KiCad rounds turned pads on its own.
pub fn near(p: P) -> (i64, i64) {
    ((p.0 * 100.0).round() as i64, (p.1 * 100.0).round() as i64)
}
/// Letters and digits only: every writer replaces other characters in its own way.
pub fn plain(s: &str) -> String {
    let low = s.to_lowercase();
    low.chars().filter(|c| c.is_alphanumeric()).collect()
}
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Test {
    pub kind: String,
    pub net: String,
    pub part: String,
    pub pin: String,
    /// um and plating
    pub drill: Option<(i64, char)>,
    pub access: u32,
    pub at: (i64, i64),
    pub size: (i64, i64),
    pub mask: String,
}
/// Reads by column, as the format is defined.
pub fn test_points(text: &str) -> Vec<Test> {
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

/// (type, name, start, end) from the top to the bottom.
pub fn odb_matrix(files: &Files) -> Vec<(String, String, String, String)> {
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
