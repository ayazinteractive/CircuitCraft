//! The draft of a part: edits, undo, validation and hit testing. No drawing and no commands here.
use cc_geom::{dist, dist_pt_seg, in_ring, place};
use cc_model::*;
use std::collections::BTreeSet;

/// Schematic grid (50 mil); pins stay on it.
pub const GRID: i64 = 1_270_000;
/// Body lines may use a quarter of the grid.
pub const FINE: i64 = GRID / 4;
pub const PAD_GRID: i64 = 100_000;
const LINE: Nm = Nm(150_000);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sel {
    Pin(usize),
    Pad(usize),
    Shape(usize),
}
#[derive(Clone, Debug, Default)]
pub struct Draft {
    /// `None`: not in the project yet.
    pub id: Option<PartId>,
    pub builtin: bool,
    /// The part as it was read; the draft has changes when it differs.
    pub base: Part,
    pub part: Part,
    pub undo: Vec<Part>,
    pub redo: Vec<Part>,
}
impl Draft {
    pub fn open(id: PartId, part: &Part) -> Self {
        Draft {
            id: Some(id),
            base: part.clone(),
            part: part.clone(),
            ..Default::default()
        }
    }
    pub fn builtin(part: &Part) -> Self {
        Draft {
            id: None,
            builtin: true,
            ..Draft::open(PartId(0), part)
        }
    }
    pub fn blank() -> Self {
        let part = Part {
            name: "New part".into(),
            prefix: "U".into(),
            ..Default::default()
        };
        Draft {
            id: None,
            ..Draft::open(PartId(0), &part)
        }
    }
    pub fn dirty(&self) -> bool {
        self.part != self.base
    }
    /// One undo step. A changed built-in part always gets a name of its own.
    pub fn edit(&mut self, mut new: Part, names: &[String]) {
        if new == self.part {
            return;
        }
        if self.builtin && new.name == self.base.name {
            new.name = free_name(&format!("{} copy", new.name), names);
        }
        self.undo.push(std::mem::replace(&mut self.part, new));
        self.redo.clear();
    }
    pub fn step(&mut self, back: bool) {
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some(x) = from.pop() {
            to.push(std::mem::replace(&mut self.part, x));
        }
    }
}

/// "name", "name 2", "name 3"…
pub fn free_name(name: &str, taken: &[String]) -> String {
    let mut out = name.to_string();
    let mut n = 2;
    while taken.contains(&out) {
        out = format!("{name} {n}");
        n += 1;
    }
    out
}
fn free_number<'a>(used: impl Iterator<Item = &'a str>) -> String {
    let used: BTreeSet<&str> = used.collect();
    (1u32..)
        .map(|n| n.to_string())
        .find(|n| !used.contains(n.as_str()))
        .unwrap_or_default()
}
/// The first free place in a row that starts at `from`.
fn free_place(used: &[Pt], from: Pt, step: Pt) -> Pt {
    let mut at = from;
    while used.contains(&at) {
        at = at + step;
    }
    at
}
pub fn add_pin(part: &mut Part) -> Sel {
    let number = free_number(part.pins.iter().map(|x| x.number.as_str()));
    let used: Vec<Pt> = part.pins.iter().map(|x| x.at).collect();
    part.pins.push(Pin {
        name: number.clone(),
        number,
        at: free_place(&used, Pt::new(-4 * GRID, 0), Pt::new(0, GRID)),
        dir: Angle(180_000),
        kind: PinKind::Passive,
    });
    Sel::Pin(part.pins.len() - 1)
}
/// The new pad takes the number of a pin that has no pad yet.
pub fn add_pad(part: &mut Part) -> Sel {
    let name = part.name.clone();
    let f = part.footprint.get_or_insert_with(|| Footprint {
        name,
        ..Default::default()
    });
    let mut open = part
        .pins
        .iter()
        .filter(|x| !x.number.is_empty() && f.pads.iter().all(|q| q.number != x.number));
    let number = open.next().map_or_else(
        || free_number(f.pads.iter().map(|x| x.number.as_str())),
        |x| x.number.clone(),
    );
    let used: Vec<Pt> = f.pads.iter().map(|x| x.at).collect();
    f.pads.push(Pad {
        number,
        at: free_place(&used, Pt::default(), Pt::new(2_000_000, 0)),
        rot: Angle(0),
        size: Pt::new(1_000_000, 1_000_000),
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU],
    });
    Sel::Pad(f.pads.len() - 1)
}
/// A body rectangle or line between two corners; nothing when it would have no size.
pub fn add_shape(part: &mut Part, a: Pt, b: Pt, rect: bool) -> Option<Sel> {
    if a == b || (rect && (a.x == b.x || a.y == b.y)) {
        return None;
    }
    let kind = if rect {
        DrawingKind::Poly(Poly {
            outer: vec![a, Pt { x: b.x, y: a.y }, b, Pt { x: a.x, y: b.y }],
            holes: Vec::new(),
        })
    } else {
        DrawingKind::Seg(Seg::Line { a, b })
    };
    part.drawings.push(Drawing {
        layer: LayerId(0),
        width: LINE,
        kind,
    });
    Some(Sel::Shape(part.drawings.len() - 1))
}
pub fn delete(part: &mut Part, sel: Sel) {
    fn cut<T>(v: &mut Vec<T>, i: usize) {
        if i < v.len() {
            v.remove(i);
        }
    }
    match sel {
        Sel::Pin(i) => cut(&mut part.pins, i),
        Sel::Shape(i) => cut(&mut part.drawings, i),
        Sel::Pad(i) => {
            if let Some(f) = &mut part.footprint {
                cut(&mut f.pads, i);
            }
        }
    }
}
/// A zero size makes a surface pad; a new hole also puts copper on the back.
pub fn set_drill(pad: &mut Pad, size: Pt) {
    if size.x.0 <= 0 || size.y.0 <= 0 {
        pad.drill = None;
        if pad.layers.contains(&F_CU) {
            pad.layers.retain(|l| *l != B_CU);
        }
        return;
    }
    if !pad.layers.contains(&B_CU) {
        pad.layers.push(B_CU);
    }
    let plated = pad.drill.as_ref().is_none_or(|d| d.plated);
    pad.drill = Some(Drill { size, plated });
}

pub fn snap(p: Pt, grid: i64) -> Pt {
    let r = |v: i64| (v as f64 / grid as f64).round() as i64 * grid;
    Pt::new(r(p.x.0), r(p.y.0))
}
/// Moves the item by the drag; pins and pads land on their grid, body lines keep their shape.
pub fn shift(part: &mut Part, sel: Sel, by: Pt) {
    match sel {
        Sel::Pin(i) => {
            if let Some(x) = part.pins.get_mut(i) {
                x.at = snap(x.at + by, GRID);
            }
        }
        Sel::Pad(i) => {
            if let Some(x) = part.footprint.as_mut().and_then(|f| f.pads.get_mut(i)) {
                x.at = snap(x.at + by, PAD_GRID);
            }
        }
        Sel::Shape(i) => {
            let by = snap(by, FINE);
            let Some(d) = part.drawings.get_mut(i) else {
                return;
            };
            let points: Vec<&mut Pt> = match &mut d.kind {
                DrawingKind::Seg(Seg::Line { a, b }) => vec![a, b],
                DrawingKind::Seg(Seg::Arc { a, mid, b }) => vec![a, mid, b],
                DrawingKind::Circle { c, .. } => vec![c],
                DrawingKind::Poly(q) => q
                    .outer
                    .iter_mut()
                    .chain(q.holes.iter_mut().flatten())
                    .collect(),
                DrawingKind::Text { at, .. } => vec![at],
            };
            for p in points {
                *p = *p + by;
            }
        }
    }
}

/// How far the point is from the drawing; anywhere inside an area counts as `inside`.
fn distance(kind: &DrawingKind, at: Pt, inside: f64) -> f64 {
    match kind {
        DrawingKind::Seg(Seg::Line { a, b }) => dist_pt_seg(at, *a, *b),
        // shortcut: an arc is tested by its two chords, sample it when large arcs are hard to pick
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
            dist_pt_seg(at, *a, *mid).min(dist_pt_seg(at, *mid, *b))
        }
        DrawingKind::Circle { c, r } => {
            let d = dist(at, *c) - r.0 as f64;
            if d < 0.0 { (-d).min(inside) } else { d }
        }
        DrawingKind::Poly(q) => {
            let next = q.outer.iter().cycle().skip(1);
            let edge = q.outer.iter().zip(next);
            let d = edge
                .map(|(a, b)| dist_pt_seg(at, *a, *b))
                .fold(f64::INFINITY, f64::min);
            if in_ring(at, &q.outer) {
                d.min(inside)
            } else {
                d
            }
        }
        DrawingKind::Text { at: t, height, .. } => (dist(at, *t) - height.0 as f64).max(0.0),
    }
}
/// The nearest pin, otherwise the nearest body line; the inside of an area comes last.
pub fn hit_symbol(part: &Part, at: Pt, tol: f64) -> Option<Sel> {
    let near = |v: Vec<f64>| {
        v.into_iter()
            .enumerate()
            .filter(|(_, d)| *d <= tol)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    };
    near(part.pins.iter().map(|x| dist(x.at, at)).collect())
        .map(Sel::Pin)
        .or_else(|| {
            let v = part.drawings.iter().map(|d| distance(&d.kind, at, tol));
            near(v.collect()).map(Sel::Shape)
        })
}
/// The top pad under the point. Round pads are picked by their box.
pub fn hit_pad(part: &Part, at: Pt, tol: f64) -> Option<Sel> {
    let pads = &part.footprint.as_ref()?.pads;
    let i = pads.iter().rposition(|p| {
        let back = Angle(p.rot.0.wrapping_neg());
        let q = place(at - p.at, Pt::default(), back, false);
        if let PadShape::Polygon(v) = &p.shape {
            return in_ring(q, v);
        }
        let inside = |v: Nm, size: Nm| (v.0 as f64).abs() <= size.0 as f64 / 2.0 + tol;
        inside(q.x, p.size.x) && inside(q.y, p.size.y)
    })?;
    Some(Sel::Pad(i))
}
/// Points that surround the selected item.
pub fn outline(part: &Part, sel: Sel) -> Vec<Pt> {
    match sel {
        Sel::Pin(i) => part.pins.get(i).map(|x| x.at).into_iter().collect(),
        Sel::Pad(i) => {
            let Some(p) = part.footprint.as_ref().and_then(|f| f.pads.get(i)) else {
                return Vec::new();
            };
            let (w, h) = (p.size.x.0 / 2, p.size.y.0 / 2);
            let ring = match &p.shape {
                PadShape::Polygon(v) => v.clone(),
                _ => [(-w, -h), (w, -h), (w, h), (-w, h)]
                    .map(|(x, y)| Pt::new(x, y))
                    .to_vec(),
            };
            ring.into_iter()
                .map(|q| place(q, p.at, p.rot, false))
                .collect()
        }
        Sel::Shape(i) => match part.drawings.get(i).map(|d| &d.kind) {
            Some(DrawingKind::Seg(Seg::Line { a, b })) => vec![*a, *b],
            Some(DrawingKind::Seg(Seg::Arc { a, mid, b })) => vec![*a, *mid, *b],
            Some(DrawingKind::Circle { c, r }) => {
                let r = Pt { x: *r, y: *r };
                vec![*c - r, *c + r]
            }
            Some(DrawingKind::Poly(q)) => q.outer.clone(),
            Some(DrawingKind::Text { at, .. }) => vec![*at],
            None => Vec::new(),
        },
    }
}

pub fn finding(severity: Severity, code: &str, message: String) -> Finding {
    Finding {
        code: code.into(),
        severity,
        message,
        at: None,
        subjects: Vec::new(),
    }
}
/// What is wrong with the part. `others`: the names of all other parts.
pub fn check(part: &Part, others: &[&str]) -> Vec<Finding> {
    use Severity::{Error, Warning};
    let mut out = Vec::new();
    let mut add = |severity, code: &str, text: String| out.push(finding(severity, code, text));
    if part.name.trim().is_empty() {
        add(Error, "part.name", "The part has no name".into());
    } else if others.contains(&part.name.as_str()) {
        let text = format!("The name \"{}\" is used by another part", part.name);
        add(Error, "part.name", text);
    }
    if part.prefix.trim().is_empty() {
        let text = "The designator prefix is empty; type one, for example R or U";
        add(Error, "part.prefix", text.into());
    }
    let (mut seen, mut twice) = (BTreeSet::new(), BTreeSet::new());
    for p in &part.pins {
        if p.number.trim().is_empty() {
            let text = format!("Pin \"{}\" has no number", p.name);
            add(Error, "pin.number", text);
        } else if !seen.insert(p.number.as_str()) && twice.insert(p.number.as_str()) {
            let text = format!("Pin number {} is used more than once", p.number);
            add(Error, "pin.number", text);
        }
    }
    if let Some(m) = &part.spice {
        // The ground symbol has no element: its only node is the fixed ground.
        if m.nodes != ["0"] && !m.element.is_ascii_alphabetic() {
            let text = format!("SPICE element \"{}\" is not a letter", m.element);
            add(Error, "spice.element", text);
        }
        if m.nodes.is_empty() {
            add(Error, "spice.nodes", "The SPICE model has no nodes".into());
        }
        for n in &m.nodes {
            // The netlist looks a node up by pin number, then by pin name.
            let want = n.strip_prefix('@').unwrap_or(n);
            if n != "0" && !part.pins.iter().any(|p| p.number == want || p.name == want) {
                add(
                    Error,
                    "spice.nodes",
                    format!("SPICE node \"{n}\" names no pin"),
                );
            }
        }
        let card = m.card.as_deref().unwrap_or_default().to_lowercase();
        if card.trim_start().starts_with(".subckt")
            && !card.lines().any(|l| l.trim_start().starts_with(".ends"))
        {
            let text = "The SPICE card starts a .subckt but no line starts with .ends; type each line in its own row";
            add(Error, "spice.card", text.into());
        }
    }
    let mut lone = BTreeSet::new();
    for p in part.footprint.iter().flat_map(|f| &f.pads) {
        let empty = match &p.shape {
            PadShape::Polygon(v) => v.len() < 3,
            _ => p.size.x.0 <= 0 || p.size.y.0 <= 0,
        };
        if empty {
            add(
                Error,
                "pad.size",
                format!("Pad \"{}\" has no size", p.number),
            );
        }
        if !seen.contains(p.number.as_str()) && lone.insert(p.number.as_str()) {
            let text = format!("Pad \"{}\" has no pin with that number", p.number);
            add(Warning, "pad.number", text);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn part(name: &str) -> Part {
        let all = samples::parts();
        all.into_iter().find(|x| x.name == name).unwrap()
    }
    fn codes(part: &Part, others: &[&str]) -> Vec<(Severity, String)> {
        let v = check(part, others);
        v.into_iter().map(|f| (f.severity, f.code)).collect()
    }
    #[test]
    fn builtin_parts_have_no_errors() {
        for p in samples::parts() {
            let v = check(&p, &[]);
            assert!(v.iter().all(|f| f.severity < Severity::Error), "{v:?}");
        }
    }
    #[test]
    fn each_mistake_is_reported_once() {
        use Severity::{Error, Warning};
        let one = |s, c: &str| vec![(s, c.to_string())];
        let broken = |name: &str, f: fn(&mut Part)| {
            let mut p = part(name);
            f(&mut p);
            codes(&p, &["Other"])
        };
        assert_eq!(
            broken("R", |p| p.name = " ".into()),
            one(Error, "part.name")
        );
        assert_eq!(
            broken("R", |p| p.name = "Other".into()),
            one(Error, "part.name")
        );
        assert_eq!(broken("R", |p| p.prefix.clear()), one(Error, "part.prefix"));
        let twice = broken("NMOS", |p| {
            let pin = p.pins[0].clone();
            p.pins.extend([pin.clone(), pin]);
        });
        assert_eq!(twice, one(Error, "pin.number"));
        let empty = broken("GND", |p| p.pins[0].number.clear());
        assert_eq!(empty, one(Error, "pin.number"));
        let node = broken("NMOS", |p| {
            p.spice.as_mut().unwrap().nodes = ["0", "@S", "G", "9"].map(Into::into).to_vec();
        });
        assert_eq!(node, one(Error, "spice.nodes"));
        let element = broken("R", |p| p.spice.as_mut().unwrap().element = '1');
        assert_eq!(element, one(Error, "spice.element"));
        let card = broken("OPAMP", |p| {
            p.footprint = None;
            let m = p.spice.as_mut().unwrap();
            m.card = m.card.as_ref().map(|c| c.replace('\n', " "));
        });
        assert_eq!(card, one(Error, "spice.card"));
        let pad = |f: fn(&mut Pad)| {
            let mut p = part("R");
            f(&mut p.footprint.as_mut().unwrap().pads[0]);
            codes(&p, &[])
        };
        assert_eq!(pad(|q| q.size.y = Nm(0)), one(Error, "pad.size"));
        assert_eq!(pad(|q| q.number = "7".into()), one(Warning, "pad.number"));
    }
    #[test]
    fn hits_prefer_pins_then_lines_then_areas() {
        let mut p = part("R");
        p.drawings.clear();
        let c = |x, y| Pt::new(x * GRID, y * GRID);
        assert_eq!(add_shape(&mut p, c(-3, -3), c(-3, 3), true), None);
        add_shape(&mut p, c(-3, -3), c(3, 3), true);
        add_shape(&mut p, c(-1, 0), c(1, 0), false);
        let tol = GRID as f64 / 4.0;
        assert_eq!(hit_symbol(&p, c(0, -2), tol), Some(Sel::Pin(0)));
        assert_eq!(hit_symbol(&p, c(0, 0), tol), Some(Sel::Shape(1)));
        assert_eq!(hit_symbol(&p, c(2, 1), tol), Some(Sel::Shape(0)));
        assert_eq!(hit_symbol(&p, c(4, 0), tol), None);
    }
    #[test]
    fn rotated_pad_is_hit_and_moved_on_the_grid() {
        let mut p = part("R");
        let f = p.footprint.as_mut().unwrap();
        f.pads[1].size = Pt::mm(3.0, 0.4);
        f.pads[1].rot = Angle(90_000);
        assert_eq!(hit_pad(&p, Pt::mm(0.95, 1.4), 0.0), Some(Sel::Pad(1)));
        assert_eq!(hit_pad(&p, Pt::mm(2.0, 0.0), 0.0), None);
        shift(&mut p, Sel::Pad(1), Pt::mm(0.08, 1.02));
        assert_eq!(p.footprint.unwrap().pads[1].at, Pt::mm(1.0, 1.0));
    }
    #[test]
    fn new_pads_follow_the_pins() {
        let mut p = Part::default();
        add_pin(&mut p);
        add_pin(&mut p);
        assert_ne!(p.pins[0].at, p.pins[1].at);
        p.pins[1].number = "K".into();
        for _ in 0..3 {
            add_pad(&mut p);
        }
        let pads = &mut p.footprint.as_mut().unwrap().pads;
        let numbers: Vec<_> = pads.iter().map(|x| x.number.as_str()).collect();
        assert_eq!(numbers, ["1", "K", "2"]);
        set_drill(&mut pads[0], Pt::mm(0.8, 0.8));
        assert_eq!(pads[0].layers, [F_CU, B_CU]);
        set_drill(&mut pads[0], Pt::default());
        assert_eq!(
            (&pads[0].drill, pads[0].layers.as_slice()),
            (&None, &[F_CU][..])
        );
        delete(&mut p, Sel::Pin(0));
        delete(&mut p, Sel::Pin(9));
        assert_eq!(p.pins.len(), 1);
    }
}
