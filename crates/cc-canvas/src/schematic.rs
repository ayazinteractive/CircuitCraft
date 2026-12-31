use crate::View;
use cc_geom::{dist, dist_pt_seg, place, strictly_inside};
use cc_look::{EdaTokens, Tokens};
use cc_model::*;
use egui::{Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape, Stroke, pos2};
use std::collections::BTreeMap;

const GRID: i64 = 1_270_000;
const PIN_TEXT: i64 = GRID * 7 / 10;
/// Space between a label and what it belongs to.
const GAP: i64 = GRID * 3 / 10;
type Area = (Pt, Pt);

#[derive(Clone, Debug, Default)]
pub struct State {
    pub view: View,
    pub selected: Vec<Item>,
    /// The sheet the application shows
    pub sheet: SheetId,
    /// Active tool: "select" "wire" "place" "no_connect" "sheet" "port"; any other name acts like "select"
    pub tool: String,
    /// The wire being drawn, or the first corner of a new sheet box
    pub draft: Vec<Pt>,
    /// The part to place
    pub ghost: Option<PartId>,
    /// Its definition, needed when the project does not hold the part yet
    pub ghost_part: Option<Part>,
    pub ghost_rot: Angle,
    pub fitted: bool,
    pub grid_off: bool,
    /// Is the ERC findings list open?
    pub findings: bool,
    /// Name for the sheet or port about to be placed
    pub name: String,
    scene: Option<Scene>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Select(Option<Item>),
    Moved {
        symbol: SymbolId,
        to: Pt,
    },
    WireDone(Vec<Pt>),
    Place {
        part: PartId,
        at: Pt,
        rot: Angle,
    },
    NoConnect(Pt),
    /// Two corners were clicked; `at` is the top left one
    Sheet {
        at: Pt,
        size: Pt,
    },
    /// A point on the edge of a child sheet's box
    Port {
        sheet: SheetId,
        at: Pt,
    },
    /// A child sheet's box was dragged
    SheetMoved {
        sheet: SheetId,
        to: Pt,
    },
    /// A child sheet's box was double-clicked
    Enter(SheetId),
}
fn snap(p: Pt) -> Pt {
    let r = |v: i64| (v as f64 / GRID as f64).round() as i64 * GRID;
    Pt::new(r(p.x.0), r(p.y.0))
}
/// Every point a wire can attach to: symbol pins and the ports of child sheets.
fn pins<'a>(p: &'a Project, sheet: &'a Sheet) -> impl Iterator<Item = Pt> + 'a {
    sheet
        .symbols
        .values()
        .flat_map(move |s| {
            let part = p.parts.get(&s.part);
            part.into_iter()
                .flat_map(|q| &q.pins)
                .map(move |n| place(n.at, s.at, s.rot, s.mirror))
        })
        .chain(
            sheet
                .children
                .iter()
                .flat_map(|c| c.ports.iter().map(|q| q.1)),
        )
}
/// A nearby pin first, then a nearby horizontal/vertical wire, otherwise the grid.
fn snap_connect(p: &Project, sheet: &Sheet, at: Pt, tol: f64) -> Pt {
    let near = pins(p, sheet)
        .filter(|q| dist(*q, at) <= tol)
        .min_by(|a, b| dist(*a, at).total_cmp(&dist(*b, at)));
    if let Some(q) = near {
        return q;
    }
    let mut g = snap(at);
    for s in sheet.wires.values().flat_map(|w| w.path.windows(2)) {
        let (a, b) = (s[0], s[1]);
        if dist_pt_seg(at, a, b) <= tol {
            if a.x == b.x {
                g = Pt {
                    x: a.x,
                    y: g.y.clamp(a.y.min(b.y), a.y.max(b.y)),
                };
                break;
            } else if a.y == b.y {
                g = Pt {
                    x: g.x.clamp(a.x.min(b.x), a.x.max(b.x)),
                    y: a.y,
                };
                break;
            }
        }
    }
    g
}
fn connects(p: &Project, sheet: &Sheet, at: Pt) -> bool {
    pins(p, sheet).any(|q| q == at)
        || sheet.wires.values().any(|w| {
            w.path.contains(&at) || w.path.windows(2).any(|s| strictly_inside(at, s[0], s[1]))
        })
}
fn push_l(path: &mut Vec<Pt>, to: Pt) {
    if let Some(&a) = path.last() {
        let corner = Pt { x: to.x, y: a.y };
        if corner != a && corner != to {
            path.push(corner);
        }
    }
    if path.last() != Some(&to) {
        path.push(to);
    }
}
fn drawing_points<'a>(drawings: impl IntoIterator<Item = &'a Drawing>) -> Vec<Pt> {
    let mut v = Vec::new();
    for d in drawings {
        match &d.kind {
            DrawingKind::Seg(Seg::Line { a, b }) => v.extend([*a, *b]),
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => v.extend([*a, *mid, *b]),
            DrawingKind::Circle { c, r } => {
                v.extend([*c - Pt { x: *r, y: *r }, *c + Pt { x: *r, y: *r }]);
            }
            DrawingKind::Poly(q) => v.extend(&q.outer),
            DrawingKind::Text { at, .. } => v.push(*at),
        }
    }
    v
}
fn part_points(part: &Part) -> Vec<Pt> {
    let mut v = drawing_points(&part.drawings);
    v.extend(part.pins.iter().map(|n| n.at));
    v
}
fn bounds(v: impl IntoIterator<Item = Pt>) -> Option<(Pt, Pt)> {
    v.into_iter().fold(None, |r, p| {
        let (a, b) = r.unwrap_or((p, p));
        Some((
            Pt {
                x: a.x.min(p.x),
                y: a.y.min(p.y),
            },
            Pt {
                x: b.x.max(p.x),
                y: b.y.max(p.y),
            },
        ))
    })
}
fn symbol_box(p: &Project, s: &Symbol) -> (Pt, Pt) {
    let v = p.parts.get(&s.part).map(part_points).unwrap_or_default();
    bounds(v.into_iter().map(|q| place(q, s.at, s.rot, s.mirror))).unwrap_or((s.at, s.at))
}
/// The child sheet whose box holds the point, or nearly so.
fn child_at(sheet: &Sheet, at: Pt, tol: f64) -> Option<&SheetRef> {
    let t = Pt::new(tol as i64, tol as i64);
    sheet
        .children
        .iter()
        .find(|c| overlap((at - t, at + t), (c.at, c.at + c.size)))
}
/// The closest point on the edge of the box; along the edge it is on the grid.
fn edge(c: &SheetRef, at: Pt) -> Pt {
    let (a, b) = (c.at, c.at + c.size);
    let g = snap(at);
    let q = Pt {
        x: Nm(g.x.0.max(a.x.0).min(b.x.0)),
        y: Nm(g.y.0.max(a.y.0).min(b.y.0)),
    };
    let sides = [
        ((at.x - a.x).0.abs(), Pt { x: a.x, y: q.y }),
        ((b.x - at.x).0.abs(), Pt { x: b.x, y: q.y }),
        ((at.y - a.y).0.abs(), Pt { x: q.x, y: a.y }),
        ((b.y - at.y).0.abs(), Pt { x: q.x, y: b.y }),
    ];
    sides.into_iter().min_by_key(|s| s.0).map_or(q, |s| s.1)
}
/// The sheet as it will look after the drag: the symbol and the wires attached to its pins move together.
fn moved(p: &Project, sheet: &Sheet, id: SymbolId, to: Pt) -> Sheet {
    let mut out = sheet.clone();
    let Some(y) = out.symbols.get_mut(&id) else {
        return out;
    };
    y.at = to;
    let y = y.clone();
    let end = |r: &Option<PinRef>, old: Pt| {
        let pin = r.as_ref().filter(|r| r.symbol == id).and_then(|r| {
            let pins = &p.parts.get(&y.part)?.pins;
            pins.iter().find(|n| n.number == r.pin)
        });
        pin.map_or(old, |n| place(n.at, y.at, y.rot, y.mirror))
    };
    for w in out.wires.values_mut() {
        let (Some(&a), Some(&b)) = (w.path.first(), w.path.last()) else {
            continue;
        };
        let (a2, b2) = (end(&w.from, a), end(&w.to, b));
        if (a2, b2) != (a, b) {
            w.path = vec![a2];
            push_l(&mut w.path, b2);
        }
    }
    out
}
/// The smallest symbol box, otherwise the nearest wire.
fn hit(p: &Project, id: SheetId, at: Pt, tol: f64) -> Option<Item> {
    let sheet = p.sheets.get(&id)?;
    let t = tol as i64;
    let sym = sheet
        .symbols
        .iter()
        .filter_map(|(k, s)| {
            let (a, b) = symbol_box(p, s);
            let inside = at.x.0 >= a.x.0 - t
                && at.x.0 <= b.x.0 + t
                && at.y.0 >= a.y.0 - t
                && at.y.0 <= b.y.0 + t;
            inside.then_some((dist(a, b), *k))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, k)) = sym {
        return Some(Item::Symbol(id, k));
    }
    sheet
        .wires
        .iter()
        .flat_map(|(k, w)| {
            w.path
                .windows(2)
                .map(move |s| (dist_pt_seg(at, s[0], s[1]), *k))
        })
        .filter(|(d, _)| *d <= tol)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, k)| Item::Wire(id, k))
        .or_else(|| child_at(sheet, at, tol).map(|c| Item::Sheet(id, c.sheet)))
}
/// Points where three or more ends meet, plus junctions placed by hand.
// shortcut: scans ends x wires after every edit, needs a spatial index for sheets with thousands of wires
fn dots(p: &Project, sheet: &Sheet) -> Vec<Pt> {
    let mut n: BTreeMap<Pt, usize> = BTreeMap::new();
    for q in pins(p, sheet) {
        *n.entry(q).or_default() += 1;
    }
    for w in sheet.wires.values() {
        for (i, q) in w.path.iter().enumerate() {
            *n.entry(*q).or_default() += if i == 0 || i + 1 == w.path.len() {
                1
            } else {
                2
            };
        }
    }
    for (q, c) in &mut n {
        for s in sheet.wires.values().flat_map(|w| w.path.windows(2)) {
            if strictly_inside(*q, s[0], s[1]) {
                *c += 2;
            }
        }
    }
    let mut v: Vec<Pt> = n
        .into_iter()
        .filter(|(_, c)| *c >= 3)
        .map(|(q, _)| q)
        .collect();
    v.extend(&sheet.junctions);
    v
}
/// Arc through three points; a straight line if they are collinear.
fn arc(a: Pos2, m: Pos2, b: Pos2) -> Vec<Pos2> {
    let (u, v) = (m - a, b - a);
    let d = 2.0 * (u.x * v.y - u.y * v.x);
    if d.abs() < 1e-3 {
        return vec![a, m, b];
    }
    let (uu, vv) = (u.length_sq(), v.length_sq());
    let o = egui::vec2((v.y * uu - u.y * vv) / d, (u.x * vv - v.x * uu) / d);
    let (c, r) = (a + o, o.length());
    let tau = std::f32::consts::TAU;
    let (s, am, ab) = ((a - c).angle(), (m - c).angle(), (b - c).angle());
    let (sm, sb) = ((am - s).rem_euclid(tau), (ab - s).rem_euclid(tau));
    let sweep = if sm <= sb { sb } else { sb - tau };
    (0..=24)
        .map(|i| c + r * egui::Vec2::angled(s + sweep * i as f32 / 24.0))
        .collect()
}
fn overlap(a: Area, b: Area) -> bool {
    a.0.x < b.1.x && b.0.x < a.1.x && a.0.y < b.1.y && b.0.y < a.1.y
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink {
    Text,
    Net,
    Pin,
}
#[derive(Clone, Debug)]
struct Label {
    at: Pt,
    anchor: Align2,
    text: String,
    /// Font size in world units
    size: i64,
    ink: Ink,
    /// The world space it needs before the size limit of `Pen::label`
    area: Area,
}
/// Derived from the sheet: labels moved to free places, and junction dots. Rebuilt only when its inputs change.
#[derive(Clone, Debug, Default)]
struct Scene {
    sheet: Sheet,
    parts: BTreeMap<PartId, Option<Part>>,
    /// Names of the child sheets, in the order of `Sheet::children`
    children: Vec<Option<String>>,
    dots: Vec<Pt>,
    labels: Vec<Label>,
}
fn child_names(p: &Project, sheet: &Sheet) -> Vec<Option<String>> {
    let name = |c: &SheetRef| p.sheets.get(&c.sheet).map(|s| s.name.clone());
    sheet.children.iter().map(name).collect()
}
/// Text size in units of the font size.
type Measure<'a> = &'a dyn Fn(&str) -> egui::Vec2;
struct Labeler<'a> {
    measure: Measure<'a>,
    taken: Vec<Area>,
    labels: Vec<Label>,
}
impl Labeler<'_> {
    fn area(&self, at: Pt, anchor: Align2, text: &str, size: i64) -> Area {
        let m = (self.measure)(text) * size as f32;
        let (w, h) = (m.x as i64, m.y as i64);
        let from = |a: egui::Align, len: i64| match a {
            egui::Align::Min => 0,
            egui::Align::Center => len / 2,
            egui::Align::Max => len,
        };
        let a = at - Pt::new(from(anchor.x(), w), from(anchor.y(), h));
        (a, a + Pt::new(w, h))
    }
    /// Takes the first candidate that touches nothing, otherwise the one that touches the least.
    // shortcut: labels x obstacles, needs a spatial index beyond a few thousand labels per sheet
    fn put(&mut self, text: &str, size: i64, ink: Ink, spots: &[(Pt, Align2)]) {
        if text.is_empty() {
            return;
        }
        let area = |s: &(Pt, Align2)| self.area(s.0, s.1, text, size);
        let Some(reach) = bounds(spots.iter().flat_map(|s| <[Pt; 2]>::from(area(s)))) else {
            return;
        };
        let labels = self.labels.iter().map(|l| l.area);
        let all = self.taken.iter().copied().chain(labels);
        let near: Vec<Area> = all.filter(|b| overlap(reach, *b)).collect();
        let hits = |s: &&(Pt, Align2)| {
            let a = area(s);
            near.iter().filter(|b| overlap(a, **b)).count()
        };
        // Of equally good places, the first one is taken.
        if let Some(s) = spots.iter().min_by_key(hits) {
            self.labels.push(Label {
                at: s.0,
                anchor: s.1,
                text: text.into(),
                size,
                ink,
                area: area(s),
            });
        }
    }
    fn line(&mut self, a: Pt, b: Pt) {
        // A sloped line would block its whole bounding box, so it is cut into short pieces.
        let n = if a.x == b.x || a.y == b.y {
            1
        } else {
            (dist(a, b) / GAP as f64).ceil().clamp(1.0, 64.0) as i64
        };
        let at = |i: i64| {
            let f = |a: i64, b: i64| a + ((b - a) as f64 * i as f64 / n as f64).round() as i64;
            Pt::new(f(a.x.0, b.x.0), f(a.y.0, b.y.0))
        };
        self.taken
            .extend((0..n).filter_map(|i| bounds([at(i), at(i + 1)])));
    }
    fn drawing(&mut self, d: &Drawing, to: impl Fn(Pt) -> Pt) {
        match &d.kind {
            DrawingKind::Seg(Seg::Line { a, b }) => self.line(to(*a), to(*b)),
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
                self.line(to(*a), to(*mid));
                self.line(to(*mid), to(*b));
            }
            DrawingKind::Circle { c, r } => {
                let (c, r) = (to(*c), Pt { x: *r, y: *r });
                self.taken.push((c - r, c + r));
            }
            DrawingKind::Poly(q) => {
                for (a, b) in q.outer.iter().zip(q.outer.iter().cycle().skip(1)) {
                    self.line(to(*a), to(*b));
                }
            }
            DrawingKind::Text {
                at, text, height, ..
            } => {
                let a = self.area(to(*at), Align2::CENTER_CENTER, text, height.0);
                self.taken.push(a);
            }
        }
    }
    /// Number beside the pin's line, name inside the body; the other side of the line if the body is busy.
    fn pin(&mut self, part: &Part, y: &Symbol, n: &Pin) {
        use Align2 as A;
        let to = |q: Pt| place(q, y.at, y.rot, y.mirror);
        let tip = to(n.at);
        let inner = part
            .drawings
            .iter()
            .find_map(|d| match &d.kind {
                DrawingKind::Seg(Seg::Line { a, b }) if *a == n.at => Some(to(*b)),
                DrawingKind::Seg(Seg::Line { a, b }) if *b == n.at => Some(to(*a)),
                _ => None,
            })
            .unwrap_or(tip);
        let out = place(Pt::new(GAP, 0), Pt::new(0, 0), n.dir, false);
        let out = to(n.at + out) - tip;
        let mid = Pt::new((tip.x.0 + inner.x.0) / 2, (tip.y.0 + inner.y.0) / 2);
        let (dx, dy) = (Pt::new(GAP / 2, 0), Pt::new(0, GAP / 2));
        let (first, second, inside) = if out.x.0.abs() >= out.y.0.abs() {
            let a = if out.x.0 < 0 {
                A::LEFT_CENTER
            } else {
                A::RIGHT_CENTER
            };
            ((mid - dy, A::CENTER_BOTTOM), (mid + dy, A::CENTER_TOP), a)
        } else {
            let a = if out.y.0 < 0 {
                A::CENTER_TOP
            } else {
                A::CENTER_BOTTOM
            };
            ((mid - dx, A::RIGHT_CENTER), (mid + dx, A::LEFT_CENTER), a)
        };
        // Nearer to the tip there is more room when the body is drawn close to the pin.
        let shift = Pt::new((tip.x.0 - mid.x.0) / 2, (tip.y.0 - mid.y.0) / 2);
        let near = |s: (Pt, Align2)| (s.0 + shift, s.1);
        let spots = [first, near(first), second, near(second)];
        self.put(&n.number, PIN_TEXT, Ink::Pin, &spots);
        if n.name != "~" && n.name != n.number {
            let beside = [second, near(second), first, near(first)];
            let spots: Vec<_> = std::iter::once((inner - out, inside))
                .chain(beside)
                .collect();
            self.put(&n.name, PIN_TEXT, Ink::Pin, &spots);
        }
    }
}
/// Places around a box, the near ones first.
fn around((a, b): Area) -> Vec<(Pt, Align2)> {
    use Align2 as A;
    let c = Pt::new((a.x.0 + b.x.0) / 2, (a.y.0 + b.y.0) / 2);
    let mut out = Vec::new();
    for d in (0..4).map(|k| Nm(GAP + k * GRID)) {
        let (l, r, t, u) = (a.x - d, b.x + d, a.y - d, b.y + d);
        let pt = |x, y| Pt { x, y };
        let mut sides = [
            (pt(r, c.y), A::LEFT_CENTER),
            (pt(l, c.y), A::RIGHT_CENTER),
            (pt(c.x, t), A::CENTER_BOTTOM),
            (pt(c.x, u), A::CENTER_TOP),
        ];
        // The pins of a wide symbol are at its left and right ends.
        if b.x - a.x >= b.y - a.y {
            sides.rotate_left(2);
        }
        out.extend(sides);
        out.extend([
            (pt(r, a.y), A::LEFT_BOTTOM),
            (pt(l, a.y), A::RIGHT_BOTTOM),
            (pt(r, b.y), A::LEFT_TOP),
            (pt(l, b.y), A::RIGHT_TOP),
        ]);
    }
    out
}
impl Scene {
    fn fresh(&self, p: &Project, sheet: &Sheet) -> bool {
        self.sheet == *sheet
            && self
                .parts
                .iter()
                .all(|(id, q)| p.parts.get(id) == q.as_ref())
            && self.children == child_names(p, sheet)
    }
    fn new(p: &Project, sheet: &Sheet, measure: Measure) -> Self {
        use Align2 as A;
        let dots = dots(p, sheet);
        let children = child_names(p, sheet);
        let mut l = Labeler {
            measure,
            taken: Vec::new(),
            labels: Vec::new(),
        };
        for w in sheet.wires.values() {
            w.path.windows(2).for_each(|s| l.line(s[0], s[1]));
        }
        let marks = dots.iter().chain(&sheet.no_connects);
        let r = Pt::new(GRID / 3, GRID / 3);
        l.taken.extend(marks.map(|q| (*q - r, *q + r)));
        for d in sheet.shapes.values() {
            l.drawing(d, |q| q);
        }
        let known = |y: &Symbol| p.parts.get(&y.part);
        for y in sheet.symbols.values() {
            for d in known(y).iter().flat_map(|q| &q.drawings) {
                l.drawing(d, |q| place(q, y.at, y.rot, y.mirror));
            }
        }
        for y in sheet.symbols.values() {
            if let Some(part) = known(y).filter(|q| q.pins.len() > 2) {
                part.pins.iter().for_each(|n| l.pin(part, y, n));
            }
        }
        for c in &sheet.children {
            for (name, at) in &c.ports {
                let (a, b) = (*at - c.at, c.at + c.size - *at);
                let (dx, dy) = (Pt::new(GAP * 2, 0), Pt::new(0, GAP * 2));
                let spot = match a.x.0.min(b.x.0).min(a.y.0).min(b.y.0) {
                    d if d == a.x.0 => (*at + dx, A::LEFT_CENTER),
                    d if d == b.x.0 => (*at - dx, A::RIGHT_CENTER),
                    d if d == a.y.0 => (*at + dy, A::CENTER_TOP),
                    _ => (*at - dy, A::CENTER_BOTTOM),
                };
                l.put(name, PIN_TEXT, Ink::Net, &[spot]);
            }
        }
        l.taken
            .extend(sheet.children.iter().map(|c| (c.at, c.at + c.size)));
        l.taken
            .extend(sheet.symbols.values().map(|y| symbol_box(p, y)));
        for w in sheet.wires.values() {
            let Some(name) = &w.net_name else { continue };
            let mut spots = Vec::new();
            for f in [2, 1, 3] {
                for s in w.path.windows(2) {
                    let (a, d) = (s[0], s[1] - s[0]);
                    let q = a + Pt::new(d.x.0 * f / 4, d.y.0 * f / 4);
                    let gap = GAP / 2;
                    spots.extend(if d.x.0.abs() >= d.y.0.abs() {
                        [
                            (q - Pt::new(0, gap), A::CENTER_BOTTOM),
                            (q + Pt::new(0, gap), A::CENTER_TOP),
                        ]
                    } else {
                        [
                            (q + Pt::new(gap, 0), A::LEFT_CENTER),
                            (q - Pt::new(gap, 0), A::RIGHT_CENTER),
                        ]
                    });
                }
            }
            l.put(name, GRID, Ink::Net, &spots);
        }
        for (c, name) in sheet.children.iter().zip(&children) {
            let spots = around((c.at, c.at + c.size));
            l.put(
                name.as_deref().unwrap_or("Missing sheet"),
                GRID,
                Ink::Text,
                &spots,
            );
        }
        for y in sheet.symbols.values() {
            let Some(part) = known(y) else { continue };
            let spots = around(symbol_box(p, y));
            if part.prefix == "#PWR" {
                l.put(&part.name, GRID, Ink::Net, &spots);
                continue;
            }
            // One block, so the value always stays next to its designator.
            let name = Some(&y.designator).filter(|d| !d.starts_with('#'));
            let lines = name.into_iter().chain(y.fields.get("value"));
            let lines: Vec<&str> = lines.map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
            l.put(&lines.join("\n"), GRID, Ink::Text, &spots);
        }
        let parts = sheet.symbols.values().map(|y| y.part);
        Scene {
            sheet: sheet.clone(),
            parts: parts.map(|id| (id, p.parts.get(&id).cloned())).collect(),
            children,
            dots,
            labels: l.labels,
        }
    }
}
struct Pen<'a> {
    painter: &'a egui::Painter,
    view: View,
    rect: Rect,
    eda: EdaTokens,
}
impl Pen<'_> {
    fn at(&self, p: Pt) -> Pos2 {
        self.view.to_screen(self.rect, p)
    }
    fn px(&self, nm: i64) -> f32 {
        (nm as f64 * self.view.scale) as f32
    }
    fn path(&self, path: &[Pt], stroke: Stroke) {
        self.painter
            .line(path.iter().map(|q| self.at(*q)).collect(), stroke);
    }
    /// Text is always horizontal, so it stays readable when the symbol is rotated.
    fn text(&self, at: Pos2, anchor: Align2, text: &str, nm: i64, color: Color32) {
        let size = self.px(nm);
        if size >= 5.0 {
            self.painter.text(
                at,
                anchor,
                text,
                FontId::proportional(size.min(48.0)),
                color,
            );
        }
    }
    /// Zooming in stops enlarging a label at the heading size, so it never dominates the drawing.
    fn label(&self, l: &Label, color: Color32) {
        let size = self.px(l.size).min(Tokens::HEADING);
        if size < 5.0 {
            return;
        }
        let font = FontId::proportional(size);
        let mut job = egui::text::LayoutJob::simple(l.text.clone(), font, color, f32::INFINITY);
        job.halign = l.anchor.x();
        let galley = self.painter.layout_job(job);
        let at = self.at(l.at);
        // `halign` already places the galley left or right of its origin.
        let top = l.anchor.anchor_size(at, galley.size()).top();
        self.painter.galley(pos2(at.x, top), galley, color);
    }
    fn drawing(&self, d: &Drawing, to: impl Fn(Pt) -> Pos2, color: Color32) {
        let stroke = Stroke::new(self.px(d.width.0).max(1.4), color);
        match &d.kind {
            DrawingKind::Seg(Seg::Line { a, b }) => {
                self.painter.line_segment([to(*a), to(*b)], stroke);
            }
            DrawingKind::Seg(Seg::Arc { a, mid, b }) => {
                self.painter.line(arc(to(*a), to(*mid), to(*b)), stroke);
            }
            DrawingKind::Circle { c, r } => {
                self.painter
                    .circle(to(*c), self.px(r.0), self.eda.symbol_fill, stroke);
            }
            // shortcut: the fill is only right for convex shapes, triangulate when a concave symbol appears
            DrawingKind::Poly(q) => {
                let v = q.outer.iter().map(|q| to(*q)).collect();
                self.painter
                    .add(Shape::convex_polygon(v, self.eda.symbol_fill, stroke));
            }
            DrawingKind::Text {
                at, text, height, ..
            } => {
                self.text(to(*at), Align2::CENTER_CENTER, text, height.0, color);
            }
        }
    }
    fn symbol(&self, part: &Part, at: Pt, rot: Angle, mirror: bool, color: Color32) {
        let to = |q: Pt| self.at(place(q, at, rot, mirror));
        for d in &part.drawings {
            self.drawing(d, to, color);
        }
        for n in &part.pins {
            self.painter.circle_stroke(
                to(n.at),
                self.px(200_000).max(1.5),
                Stroke::new(1.0, self.eda.pin),
            );
        }
    }
}
fn grid(pen: &Pen, color: Color32) {
    let mut step = GRID;
    while pen.px(step) < 12.0 {
        step *= 5;
    }
    let (a, b) = (
        pen.view.to_world(pen.rect, pen.rect.min),
        pen.view.to_world(pen.rect, pen.rect.max),
    );
    for i in a.x.0.div_euclid(step)..=b.x.0.div_euclid(step) {
        for j in a.y.0.div_euclid(step)..=b.y.0.div_euclid(step) {
            let q = pen.at(Pt::new(i * step, j * step));
            pen.painter.circle_filled(q, 0.8, color);
        }
    }
}
pub fn show(ui: &mut egui::Ui, p: &Project, sheet: SheetId, s: &mut State) -> Vec<Event> {
    let mut out = Vec::new();
    let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    let (tok, eda) = (Tokens::get(ui.ctx()), EdaTokens::get(ui.ctx()));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, tok.canvas);
    let Some(sh) = p.sheets.get(&sheet) else {
        return out;
    };
    if !s.fitted && rect.width() > 1.0 && rect.height() > 1.0 {
        let boxes = sh.symbols.values().map(|y| symbol_box(p, y));
        let all = boxes
            .flat_map(|(a, b)| [a, b])
            .chain(sh.wires.values().flat_map(|w| w.path.iter().copied()))
            .chain(sh.children.iter().flat_map(|c| [c.at, c.at + c.size]))
            .chain(drawing_points(sh.shapes.values()));
        let (a, b) = bounds(all).unwrap_or((
            Pt::new(-20 * GRID, -20 * GRID),
            Pt::new(20 * GRID, 20 * GRID),
        ));
        s.view.fit(rect, a, b);
        s.fitted = true;
    }
    s.view.navigate(ui, &resp);
    let tol = 7.0 / s.view.scale;
    let world = |q: Pos2| s.view.to_world(rect, q);
    let hover = resp.hover_pos().map(world);
    let click = resp
        .interact_pointer_pos()
        .filter(|_| resp.clicked())
        .map(world);
    let keys = ui.memory(|m| m.focused().is_none_or(|f| f == resp.id));
    let key = |k| keys && ui.input(|i| i.key_pressed(k));
    if !matches!(s.tool.as_str(), "wire" | "sheet") || key(Key::Escape) {
        s.draft.clear();
    }

    let mut ghost_box: Option<(Pt, Pt)> = None;
    let mut moving: Option<(SymbolId, Pt)> = None;
    let mut preview = Vec::new();
    let mut mark = None;
    match s.tool.as_str() {
        "wire" => {
            if let Some(c) = click {
                let c = snap_connect(p, sh, c, tol);
                let started = !s.draft.is_empty();
                if resp.double_clicked() {
                    if s.draft.len() >= 2 {
                        out.push(Event::WireDone(std::mem::take(&mut s.draft)));
                    }
                } else {
                    push_l(&mut s.draft, c);
                    if started && s.draft.len() >= 2 && connects(p, sh, c) {
                        out.push(Event::WireDone(std::mem::take(&mut s.draft)));
                    }
                }
            }
            preview.clone_from(&s.draft);
            if let Some(h) = hover.filter(|_| !preview.is_empty()) {
                push_l(&mut preview, snap_connect(p, sh, h, tol));
            }
        }
        "place" => {
            if let (Some(c), Some(part)) = (click, s.ghost) {
                out.push(Event::Place {
                    part,
                    at: snap(c),
                    rot: s.ghost_rot,
                });
            }
        }
        "no_connect" => {
            mark = hover.map(|h| snap_connect(p, sh, h, tol));
            out.extend(click.map(|c| Event::NoConnect(snap_connect(p, sh, c, tol))));
        }
        "sheet" => {
            if let Some(c) = click.map(snap) {
                match s.draft.first() {
                    None => s.draft.push(c),
                    Some(&d) if d.x != c.x && d.y != c.y => {
                        s.draft.clear();
                        if let Some((at, b)) = bounds([c, d]) {
                            out.push(Event::Sheet { at, size: b - at });
                        }
                    }
                    Some(_) => {}
                }
            }
            if let (Some(&a), Some(b)) = (s.draft.first(), hover.map(snap)) {
                let (c, d) = (Pt { x: b.x, y: a.y }, Pt { x: a.x, y: b.y });
                preview = vec![a, c, b, d, a];
            }
        }
        "port" => {
            let port = |q: Pt| child_at(sh, q, tol).map(|c| (c.sheet, edge(c, q)));
            mark = hover.and_then(port).map(|q| q.1);
            if let Some((sheet, at)) = click.and_then(port) {
                out.push(Event::Port { sheet, at });
            }
        }
        _ => {
            if let Some(c) = click {
                let item = hit(p, sheet, c, tol);
                let child = match item {
                    Some(Item::Sheet(_, child)) if resp.double_clicked() => Some(child),
                    _ => None,
                };
                out.push(Event::Select(item));
                out.extend(child.map(Event::Enter));
            }
            let id = resp.id.with("drag");
            if resp.drag_started_by(PointerButton::Primary) {
                let from = ui.input(|i| i.pointer.press_origin()).map(world);
                let grab = from.and_then(|q| match hit(p, sheet, q, tol) {
                    Some(Item::Symbol(_, k)) => Some((k, q)),
                    _ => None,
                });
                ui.data_mut(|d| d.insert_temp(id, grab));
                if let Some((k, _)) = grab {
                    out.push(Event::Select(Some(Item::Symbol(sheet, k))));
                }
            }
            let grab: Option<(SymbolId, Pt)> = ui.data(|d| d.get_temp(id)).flatten();
            if let (Some((k, from)), Some(q)) = (grab, resp.interact_pointer_pos())
                && let Some(y) = sh.symbols.get(&k)
            {
                let to = snap(y.at + (world(q) - from));
                if resp.dragged_by(PointerButton::Primary) {
                    moving = Some((k, to));
                } else if resp.drag_stopped_by(PointerButton::Primary) && to != y.at {
                    moving = Some((k, to));
                    out.push(Event::Moved { symbol: k, to });
                }
            }
            if !resp.dragged() {
                ui.data_mut(|d| d.remove::<Option<(SymbolId, Pt)>>(id));
            }
            // A sheet box moves as a ghost; its wires stay, as the command leaves them.
            let id = resp.id.with("drag sheet");
            if resp.drag_started_by(PointerButton::Primary) {
                let from = ui.input(|i| i.pointer.press_origin()).map(world);
                let grab = from.and_then(|q| match hit(p, sheet, q, tol) {
                    Some(Item::Sheet(_, k)) => Some((k, q)),
                    _ => None,
                });
                ui.data_mut(|d| d.insert_temp(id, grab));
                if let Some((k, _)) = grab {
                    out.push(Event::Select(Some(Item::Sheet(sheet, k))));
                }
            }
            let grab: Option<(SheetId, Pt)> = ui.data(|d| d.get_temp(id)).flatten();
            if let (Some((k, from)), Some(q)) = (grab, resp.interact_pointer_pos())
                && let Some(c) = sh.children.iter().find(|c| c.sheet == k)
            {
                let to = snap(c.at + (world(q) - from));
                if resp.dragged_by(PointerButton::Primary) {
                    ghost_box = Some((to, to + c.size));
                } else if resp.drag_stopped_by(PointerButton::Primary) && to != c.at {
                    out.push(Event::SheetMoved { sheet: k, to });
                }
            }
            if !resp.dragged() {
                ui.data_mut(|d| d.remove::<Option<(SheetId, Pt)>>(id));
            }
        }
    }

    let pen = Pen {
        painter: &painter,
        view: s.view,
        rect,
        eda,
    };
    if !s.grid_off {
        grid(&pen, tok.grid);
    }
    let after = moving.map(|(k, to)| moved(p, sh, k, to));
    let sh = after.as_ref().unwrap_or(sh);
    let scene = match s.scene.take() {
        Some(c) if c.fresh(p, sh) => c,
        _ => {
            // Measured at one size, so the layout does not depend on the zoom; the extra room covers font rounding.
            let font = FontId::proportional(Tokens::HEADING);
            let measure = |t: &str| {
                let size = painter
                    .layout_no_wrap(t.into(), font.clone(), tok.text)
                    .size();
                size / Tokens::HEADING + egui::vec2(0.2, 0.0)
            };
            Scene::new(p, sh, &measure)
        }
    };
    for d in sh.shapes.values() {
        pen.drawing(d, |q| pen.at(q), tok.text_dim);
    }
    if let Some((a, b)) = ghost_box {
        let stroke = Stroke::new(1.4, eda.selection);
        let r = Rect::from_two_pos(pen.at(a), pen.at(b));
        painter.rect_stroke(r, 2.0, stroke, egui::StrokeKind::Middle);
    }
    for c in &sh.children {
        let r = Rect::from_two_pos(pen.at(c.at), pen.at(c.at + c.size));
        let selected = s.selected.contains(&Item::Sheet(sheet, c.sheet));
        let color = if selected { eda.selection } else { eda.symbol };
        let stroke = Stroke::new(1.4, color);
        painter.rect(r, 2.0, eda.symbol_fill, stroke, egui::StrokeKind::Middle);
        for (_, q) in &c.ports {
            let r = Rect::from_center_size(pen.at(*q), egui::Vec2::splat(pen.px(GAP * 2).max(4.0)));
            painter.rect_filled(r, 1.0, eda.net_label);
        }
    }
    let wire_w = pen.px(150_000).max(1.5);
    for (k, w) in &sh.wires {
        if s.selected.contains(&Item::Wire(sheet, *k)) {
            pen.path(&w.path, Stroke::new(wire_w + 3.0, eda.selection));
        }
        pen.path(&w.path, Stroke::new(wire_w, eda.wire));
    }
    for q in &scene.dots {
        painter.circle_filled(pen.at(*q), pen.px(400_000).max(2.5), eda.junction);
    }
    let cross = |q: Pt, color| {
        let (c, r) = (pen.at(q), pen.px(GAP).max(3.0));
        for d in [egui::vec2(r, r), egui::vec2(r, -r)] {
            painter.line_segment([c - d, c + d], Stroke::new(wire_w, color));
        }
    };
    for q in &sh.no_connects {
        cross(*q, tok.warning);
    }
    for (k, y) in &sh.symbols {
        let Some(part) = p.parts.get(&y.part) else {
            continue;
        };
        let selected = s.selected.contains(&Item::Symbol(sheet, *k));
        let color = if selected { eda.selection } else { eda.symbol };
        pen.symbol(part, y.at, y.rot, y.mirror, color);
        if selected {
            let (a, b) = symbol_box(p, y);
            let r = Rect::from_two_pos(pen.at(a), pen.at(b)).expand(4.0);
            painter.rect_stroke(
                r,
                2.0,
                Stroke::new(1.0, eda.selection),
                egui::StrokeKind::Outside,
            );
        }
    }
    for l in &scene.labels {
        let color = match l.ink {
            Ink::Text => tok.text,
            Ink::Net => eda.net_label,
            Ink::Pin => eda.pin,
        };
        pen.label(l, color);
    }
    s.scene = Some(scene);
    if preview.len() >= 2 {
        pen.path(&preview, Stroke::new(wire_w, eda.selection));
    }
    if let Some(q) = mark {
        cross(q, eda.selection);
    }
    let ghost = s.ghost_part.as_ref();
    if s.tool == "place"
        && let (Some(h), Some(part)) = (
            hover,
            ghost.or_else(|| s.ghost.and_then(|g| p.parts.get(&g))),
        )
    {
        pen.symbol(
            part,
            snap(h),
            s.ghost_rot,
            false,
            eda.selection.gamma_multiply(0.6),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    const G: i64 = GRID;
    fn sample() -> (Project, SheetId, SymbolId, WireId) {
        let (sid, yid, wid, pid) = (SheetId(1), SymbolId(2), WireId(3), PartId(4));
        let pin = |n: &str, x| Pin {
            number: n.into(),
            name: n.into(),
            at: Pt::new(x, 0),
            dir: Angle(0),
            kind: PinKind::Passive,
        };
        let part = Part {
            pins: vec![pin("1", -2 * G), pin("2", 2 * G)],
            ..Default::default()
        };
        let sym = Symbol {
            part: pid,
            designator: "R1".into(),
            at: Pt::new(0, 0),
            rot: Angle(90_000),
            mirror: false,
            fields: BTreeMap::new(),
            spice_override: None,
        };
        let wire = Wire {
            path: vec![Pt::new(0, 2 * G), Pt::new(10 * G, 2 * G)],
            from: None,
            to: None,
            net_name: None,
        };
        let mut sh = Sheet::default();
        sh.symbols.insert(yid, sym);
        sh.wires.insert(wid, wire);
        let mut p = Project::default();
        p.parts.insert(pid, part);
        p.sheets.insert(sid, sh);
        (p, sid, yid, wid)
    }
    #[test]
    fn hits_rotated_symbol_wire_and_nothing() {
        let (p, s, y, w) = sample();
        let t = G as f64 / 2.0;
        assert_eq!(hit(&p, s, Pt::new(0, -G), t), Some(Item::Symbol(s, y)));
        assert_eq!(
            hit(&p, s, Pt::new(6 * G, 2 * G + 100), t),
            Some(Item::Wire(s, w))
        );
        assert_eq!(hit(&p, s, Pt::new(6 * G, 6 * G), t), None);
    }
    #[test]
    fn snaps_and_connects() {
        let (p, s, ..) = sample();
        let sh = &p.sheets[&s];
        assert_eq!(snap(Pt::new(G * 2 / 3, -G * 2 / 3)), Pt::new(G, -G));
        let near = snap_connect(&p, sh, Pt::new(300, -2 * G + 300), 1000.0);
        assert_eq!(near, Pt::new(0, -2 * G));
        assert!(connects(&p, sh, near));
        assert!(connects(&p, sh, Pt::new(5 * G, 2 * G)));
        assert!(!connects(&p, sh, Pt::new(5 * G, 3 * G)));
    }
    #[test]
    fn l_path_and_dots() {
        let mut path = vec![Pt::new(0, 0)];
        push_l(&mut path, Pt::new(G, G));
        push_l(&mut path, Pt::new(G, G));
        assert_eq!(path, [Pt::new(0, 0), Pt::new(G, 0), Pt::new(G, G)]);
        let (mut p, s, ..) = sample();
        assert!(dots(&p, &p.sheets[&s]).is_empty());
        let t = Pt::new(5 * G, 2 * G);
        let w = Wire {
            path: vec![t, Pt::new(5 * G, 9 * G)],
            from: None,
            to: None,
            net_name: None,
        };
        if let Some(sh) = p.sheets.get_mut(&s) {
            sh.wires.insert(WireId(9), w);
        }
        assert_eq!(dots(&p, &p.sheets[&s]), [t]);
    }

    /// Each step is one frame: the pointer position and the primary button change, if any.
    fn play(p: &Project, id: SheetId, s: &mut State, steps: &[(Pos2, Option<bool>)]) -> Vec<Event> {
        let ctx = egui::Context::default();
        let mut out = Vec::new();
        let idle = [(steps[0].0, None)];
        for (n, (pos, press)) in idle.iter().chain(steps).enumerate() {
            let mut events = vec![egui::Event::PointerMoved(*pos)];
            if let Some(pressed) = *press {
                events.push(egui::Event::PointerButton {
                    pos: *pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                time: Some(n as f64 * 0.05),
                events,
                ..Default::default()
            };
            let mut full = ctx.run_ui(input, |ui| out.extend(show(ui, p, id, s)));
            full.textures_delta.clear();
        }
        out
    }
    #[test]
    fn drag_emits_one_move_and_wire_ends_on_pin() {
        let (p, id, y, _) = sample();
        // 1 grid step = 12.7 px, the world origin is the screen center
        let at = |x: f32, y: f32| pos2(400.0 + x * 12.7, 300.0 + y * 12.7);
        let mut s = State {
            fitted: true,
            ..Default::default()
        };
        let ev = play(
            &p,
            id,
            &mut s,
            &[
                (at(0.0, 0.0), Some(true)),
                (at(2.0, 0.0), None),
                (at(4.0, 1.0), None),
                (at(4.0, 1.0), Some(false)),
            ],
        );
        let moved: Vec<_> = ev
            .iter()
            .filter(|e| matches!(e, Event::Moved { .. }))
            .collect();
        assert_eq!(
            moved,
            [&Event::Moved {
                symbol: y,
                to: Pt::new(4 * G, G)
            }]
        );

        let mut s = State {
            fitted: true,
            tool: "wire".into(),
            ..Default::default()
        };
        let ev = play(
            &p,
            id,
            &mut s,
            &[
                (at(-6.0, -5.0), Some(true)),
                (at(-6.0, -5.0), Some(false)),
                (at(0.0, -2.0), Some(true)),
                (at(0.0, -2.0), Some(false)),
            ],
        );
        let path = vec![
            Pt::new(-6 * G, -5 * G),
            Pt::new(0, -5 * G),
            Pt::new(0, -2 * G),
        ];
        assert_eq!(ev, [Event::WireDone(path)]);
        assert!(s.draft.is_empty());
    }
    const CLICK: [Option<bool>; 2] = [Some(true), Some(false)];
    fn clicks(p: &Project, id: SheetId, s: &mut State, at: &[(f32, f32)]) -> Vec<Event> {
        let at = at
            .iter()
            .map(|q| pos2(400.0 + q.0 * 12.7, 300.0 + q.1 * 12.7));
        let steps: Vec<_> = at.flat_map(|q| CLICK.map(|c| (q, c))).collect();
        play(p, id, s, &steps)
    }
    fn tool(tool: &str) -> State {
        State {
            fitted: true,
            tool: tool.into(),
            ..Default::default()
        }
    }
    fn with_child() -> (Project, SheetId) {
        let (mut p, id, ..) = sample();
        p.sheets.insert(
            SheetId(7),
            Sheet {
                name: "Power".into(),
                ..Default::default()
            },
        );
        let child = SheetRef {
            sheet: SheetId(7),
            at: Pt::new(-20 * G, -10 * G),
            size: Pt::new(10 * G, 8 * G),
            ports: vec![("out".into(), Pt::new(-10 * G, -6 * G))],
        };
        p.sheets.get_mut(&id).unwrap().children.push(child);
        (p, id)
    }
    #[test]
    fn a_dragged_sheet_box_emits_one_move() {
        let (mut p, id) = (Project::default(), SheetId(1));
        let g = 1_270_000;
        let sheet = Sheet {
            children: vec![SheetRef {
                sheet: SheetId(7),
                at: Pt::new(0, 0),
                size: Pt::new(8 * g, 8 * g),
                ports: vec![],
            }],
            ..Default::default()
        };
        (p.root, p.sheets) = (id, [(id, sheet)].into());
        let mut s = State {
            tool: "select".into(),
            fitted: true,
            view: View {
                center: (0.0, 0.0),
                scale: 1e-5,
            },
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut at = Vec::new();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let (a, b) = (egui::pos2(440.0, 340.0), egui::pos2(490.8, 340.0));
        for events in [
            vec![],
            vec![egui::Event::PointerMoved(a)],
            vec![button(a, true)],
            vec![egui::Event::PointerMoved(b)],
            vec![button(b, false)],
        ] {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| at.extend(show(ui, &p, id, &mut s)));
            out.textures_delta.clear();
        }
        let moves: Vec<_> = at
            .iter()
            .filter(|e| matches!(e, Event::SheetMoved { .. }))
            .collect();
        assert_eq!(
            moves,
            [&Event::SheetMoved {
                sheet: SheetId(7),
                to: Pt::new(4 * g, 0)
            }]
        );
    }
    #[test]
    fn child_sheet_ports_and_no_connects() {
        let (p, id) = with_child();
        let port = Pt::new(-10 * G, -6 * G);
        assert!(connects(&p, &p.sheets[&id], port));
        let ev = clicks(&p, id, &mut tool("select"), &[(-15.0, -6.0); 2]);
        let select = Event::Select(Some(Item::Sheet(id, SheetId(7))));
        assert_eq!(ev, [select.clone(), select, Event::Enter(SheetId(7))]);
        assert_eq!(
            clicks(&p, id, &mut tool("port"), &[(-19.5, -5.1), (5.0, 5.0)]),
            [Event::Port {
                sheet: SheetId(7),
                at: Pt::new(-20 * G, -5 * G)
            }]
        );
        assert_eq!(
            clicks(&p, id, &mut tool("no_connect"), &[(0.1, -2.1)]),
            [Event::NoConnect(Pt::new(0, -2 * G))]
        );
        // The second corner may be up and to the left; a click on the same line is not a box.
        let at = [(8.0, 8.0), (8.0, 3.0), (3.0, 4.0)];
        assert_eq!(
            clicks(&p, id, &mut tool("sheet"), &at),
            [Event::Sheet {
                at: Pt::new(3 * G, 4 * G),
                size: Pt::new(5 * G, 4 * G)
            }]
        );
    }
    #[test]
    fn attached_wires_follow_a_moved_symbol() {
        let p = samples::divider();
        let sheet = &p.sheets[&p.root];
        let to = sheet.symbols[&SymbolId(2)].at + Pt::new(0, -3 * G);
        let after = moved(&p, sheet, SymbolId(2), to);
        let path = |s: &Sheet, n| s.wires[&WireId(n)].path.clone();
        assert_eq!(path(&after, 1).last(), Some(&Pt::new(2 * G, -7 * G)));
        assert_eq!(path(&after, 2).first(), Some(&Pt::new(6 * G, -7 * G)));
        assert_eq!(path(&after, 2).last(), path(sheet, 2).last());
        assert_eq!(path(&after, 3), path(sheet, 3));
    }
    /// The space every label needs, checked against wires, dots, symbol boxes and the other labels.
    fn check_labels(p: &Project, id: SheetId, want: &[&str]) {
        let mut s = tool("select");
        play(p, id, &mut s, &[(pos2(1.0, 1.0), None)]);
        let c = s.scene.unwrap();
        let sheet = &p.sheets[&id];
        for t in want {
            assert!(c.labels.iter().any(|l| l.text == *t), "{t}: {:?}", c.labels);
        }
        for (i, l) in c.labels.iter().enumerate() {
            for w in sheet.wires.values().flat_map(|w| w.path.windows(2)) {
                let w = bounds([w[0], w[1]]).unwrap();
                assert!(!overlap(l.area, w), "{} on a wire", l.text);
            }
            for q in &c.dots {
                let r = Pt::new(300_000, 300_000);
                assert!(!overlap(l.area, (*q - r, *q + r)), "{} on a dot", l.text);
            }
            if l.ink != Ink::Pin {
                for y in sheet.symbols.values() {
                    assert!(!overlap(l.area, symbol_box(p, y)), "{} on a symbol", l.text);
                }
            }
            for m in &c.labels[..i] {
                assert!(!overlap(l.area, m.area), "{} on {}", l.text, m.text);
            }
        }
    }
    #[test]
    fn labels_find_free_places() {
        let p = samples::divider();
        check_labels(&p, p.root, &["in", "out", "GND", "D1\n1N4148", "R2\n1k"]);
        let (p, id) = with_child();
        let mut s = tool("select");
        play(&p, id, &mut s, &[(pos2(1.0, 1.0), None)]);
        let c = s.scene.unwrap();
        assert!(
            ["out", "Power"]
                .iter()
                .all(|t| c.labels.iter().any(|l| l.text == *t))
        );

        for part in samples::parts().into_iter().filter(|q| q.pins.len() > 2) {
            let mut p = samples::divider();
            let root = p.root;
            let pins: Vec<_> = part.pins.iter().map(|n| n.name.clone()).collect();
            p.parts.insert(PartId(99), part);
            let mut y = p.sheets[&root].symbols[&SymbolId(2)].clone();
            (y.part, y.designator) = (PartId(99), "U1".into());
            for n in 1..=4 {
                (y.at, y.rot) = (Pt::new(20 * G * (n + 1), 0), Angle(90_000 * n as i32));
                let sheet = p.sheets.get_mut(&root).unwrap();
                sheet.symbols.insert(SymbolId(100 + n as u128), y.clone());
            }
            let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
            check_labels(&p, root, &pins);
        }
    }
    #[test]
    fn scene_is_kept_until_something_changes() {
        let (mut p, id) = with_child();
        let measure = |t: &str| egui::vec2(t.len() as f32 * 0.6, 1.2);
        let c = Scene::new(&p, &p.sheets[&id], &measure);
        assert!(c.fresh(&p, &p.sheets[&id]));
        p.sheets.get_mut(&SheetId(7)).unwrap().name = "Supply".into();
        assert!(!c.fresh(&p, &p.sheets[&id]));
        let c = Scene::new(&p, &p.sheets[&id], &measure);
        p.parts.get_mut(&PartId(4)).unwrap().name = "X".into();
        assert!(!c.fresh(&p, &p.sheets[&id]));
    }
}
