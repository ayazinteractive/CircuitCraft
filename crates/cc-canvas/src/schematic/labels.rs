//! Where the texts go: labels moved to free places, and everything else derived from the sheet.
use super::GRID;
use super::geom::{Area, bounds, joints, overlap, symbol_box};
use cc_geom::{dist, place};
use cc_model::*;
use egui::Align2;
use std::collections::{BTreeMap, HashMap, VecDeque};

const PIN_TEXT: i64 = GRID * 7 / 10;
/// Space between a label and what it belongs to.
pub(super) const GAP: i64 = GRID * 3 / 10;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Ink {
    Text,
    Net,
    Pin,
}
#[derive(Clone, Debug)]
pub(super) struct Label {
    pub at: Pt,
    pub anchor: Align2,
    pub text: String,
    /// Font size in world units
    pub size: i64,
    pub ink: Ink,
    /// The world space it needs before the size limit of `Pen::label`
    #[cfg(test)]
    pub area: Area,
    /// What it names; it moves with that during a drag
    pub owner: Item,
}
/// Derived from the sheet. Rebuilt only when its inputs change.
#[derive(Clone, Debug, Default)]
pub(super) struct Scene {
    sheet: Sheet,
    parts: BTreeMap<PartId, Option<Part>>,
    /// Names of the child sheets, in the order of `Sheet::children`
    children: Vec<Option<String>>,
    pub dots: Vec<Pt>,
    /// Pins that nothing is connected to
    pub open: Vec<Pt>,
    pub labels: Vec<Label>,
    /// In the order of `Sheet::symbols`
    pub boxes: Vec<(SymbolId, Area)>,
    /// The space of the texts among the sheet's shapes
    pub texts: Vec<(ShapeId, Area)>,
}
fn child_names(p: &Project, sheet: &Sheet) -> Vec<Option<String>> {
    let name = |c: &SheetRef| {
        let s = p.sheets.get(&c.sheet)?;
        let apart = s.apart.iter().filter(|n| (1..=c.repeat).contains(n));
        Some(match usize::from(c.repeat) - apart.count() {
            0 => s.name.clone(),
            1 => format!("{} (1 channel)", s.name),
            n => format!("{} ({n} channels)", s.name),
        })
    };
    sheet.children.iter().map(name).collect()
}
/// Text size in units of the font size; `true` for the monospace face.
pub(super) type Measure<'a> = &'a dyn Fn(&str, bool) -> egui::Vec2;
/// Areas by grid cell, so a label only looks at what is near it.
#[derive(Default)]
struct Cells {
    areas: Vec<Area>,
    cells: HashMap<(i64, i64), Vec<usize>>,
    /// Areas that cover too many cells
    big: Vec<usize>,
}
impl Cells {
    fn span((a, b): Area) -> [i64; 4] {
        [a.x, a.y, b.x, b.y].map(|v| v.0.div_euclid(16 * GRID))
    }
    fn push(&mut self, a: Area) {
        let i = self.areas.len();
        self.areas.push(a);
        let [x0, y0, x1, y1] = Self::span(a);
        if (x1 - x0 + 1).saturating_mul(y1 - y0 + 1) > 256 {
            self.big.push(i);
            return;
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                self.cells.entry((x, y)).or_default().push(i);
            }
        }
    }
    fn near(&self, reach: Area) -> Vec<Area> {
        let [x0, y0, x1, y1] = Self::span(reach);
        let cells = (x0..=x1).flat_map(|x| (y0..=y1).map(move |y| (x, y)));
        let mut found: Vec<usize> = cells
            .filter_map(|c| self.cells.get(&c))
            .chain([&self.big])
            .flatten()
            .copied()
            .collect();
        found.sort_unstable();
        found.dedup();
        let areas = found.into_iter().map(|i| self.areas[i]);
        areas.filter(|a| overlap(reach, *a)).collect()
    }
}
struct Labeler<'a> {
    measure: Measure<'a>,
    taken: Cells,
    labels: Vec<Label>,
    owner: Item,
    /// Where the labels of every item were, from the item's own place
    was: HashMap<Item, VecDeque<(Pt, Align2)>>,
    home: Pt,
}
impl Labeler<'_> {
    fn area(&self, at: Pt, anchor: Align2, text: &str, size: i64, ink: Ink) -> Area {
        let m = (self.measure)(text, ink == Ink::Net) * size as f32;
        let (w, h) = (m.x as i64, m.y as i64);
        let from = |a: egui::Align, len: i64| match a {
            egui::Align::Min => 0,
            egui::Align::Center => len / 2,
            egui::Align::Max => len,
        };
        let a = at - Pt::new(from(anchor.x(), w), from(anchor.y(), h));
        (a, a + Pt::new(w, h))
    }
    /// Takes the first candidate that touches nothing, otherwise the one that touches the least. A label that was there
    /// before stays as near to its old place as that allows.
    fn put(&mut self, text: &str, size: i64, ink: Ink, spots: &[(Pt, Align2)]) {
        if text.is_empty() {
            return;
        }
        // They are asked for in the same order as before.
        let was = self.was.get_mut(&self.owner).and_then(|v| v.pop_front());
        let area = |s: &(Pt, Align2)| self.area(s.0, s.1, text, size, ink);
        let Some(reach) = bounds(spots.iter().flat_map(|s| <[Pt; 2]>::from(area(s)))) else {
            return;
        };
        let near = self.taken.near(reach);
        let hits = |s: &&(Pt, Align2)| {
            let a = area(s);
            near.iter().filter(|b| overlap(a, **b)).count()
        };
        let far = |s: &(Pt, Align2)| {
            was.map_or((false, 0), |(q, anchor)| {
                (anchor != s.1, dist(q + self.home, s.0) as i64)
            })
        };
        // Of equally good places, the first one is taken.
        let near_old = |s: &&(Pt, Align2)| {
            let (turned, d) = far(s);
            (hits(s), d, turned)
        };
        if let Some(s) = spots.iter().min_by_key(near_old) {
            let area = area(s);
            self.taken.push(area);
            self.labels.push(Label {
                at: s.0,
                anchor: s.1,
                text: text.into(),
                size,
                ink,
                #[cfg(test)]
                area,
                owner: self.owner.clone(),
            });
        }
    }
    fn own(&mut self, owner: Item, sheet: &Sheet) {
        self.home = home(sheet, &owner);
        self.owner = owner;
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
        for piece in (0..n).filter_map(|i| bounds([at(i), at(i + 1)])) {
            self.taken.push(piece);
        }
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
                let a = self.area(to(*at), Align2::CENTER_CENTER, text, height.0, Ink::Text);
                self.taken.push(a);
            }
        }
    }
    /// Number beside the pin's line, name inside the body; the other side of the line if the body is busy.
    fn pin(&mut self, part: &Part, y: &Symbol, n: &Pin) {
        use Align2 as A;
        if n.hidden {
            return;
        }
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
        if !part.hide_numbers {
            self.put(&n.number, PIN_TEXT, Ink::Pin, &spots);
        }
        if !part.hide_names && n.name != "~" && n.name != n.number {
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
/// What the labels of an item keep their distance to.
fn home(sheet: &Sheet, item: &Item) -> Pt {
    match item {
        Item::Symbol(_, k) => sheet.symbols.get(k).map(|y| y.at),
        Item::Sheet(_, k) => {
            let mut all = sheet.children.iter();
            all.find(|c| c.sheet == *k).map(|c| c.at)
        }
        _ => None,
    }
    .unwrap_or_default()
}
impl Scene {
    /// The wire's path when the scene was made.
    pub fn path_of(&self, id: &WireId) -> Option<&Vec<Pt>> {
        self.sheet.wires.get(id).map(|w| &w.path)
    }
    pub fn fresh(&self, p: &Project, sheet: &Sheet) -> bool {
        self.sheet == *sheet
            && self
                .parts
                .iter()
                .all(|(id, q)| p.parts.get(id) == q.as_ref())
            && self.children == child_names(p, sheet)
    }
    pub fn new(
        p: &Project,
        id: SheetId,
        sheet: &Sheet,
        measure: Measure,
        old: Option<&Scene>,
    ) -> Self {
        use Align2 as A;
        let (dots, open) = joints(p, sheet);
        let children = child_names(p, sheet);
        let mut was: HashMap<Item, VecDeque<(Pt, Align2)>> = HashMap::new();
        for l in old.iter().flat_map(|o| &o.labels) {
            // One that was turned gets the places that suit it now.
            if let (Item::Symbol(_, k), Some(o)) = (&l.owner, old) {
                let look = |s: &Sheet| {
                    let y = s.symbols.get(k)?;
                    Some((y.part, y.unit, y.rot, y.mirror))
                };
                if look(&o.sheet) != look(sheet) {
                    continue;
                }
            }
            let home = old.map_or(Pt::default(), |o| home(&o.sheet, &l.owner));
            let own = was.entry(l.owner.clone()).or_default();
            own.push_back((l.at - home, l.anchor));
        }
        let mut l = Labeler {
            was,
            home: Pt::default(),
            measure,
            taken: Cells::default(),
            labels: Vec::new(),
            owner: Item::Sheet(id, id),
        };
        for w in sheet.wires.values() {
            w.path.windows(2).for_each(|s| l.line(s[0], s[1]));
        }
        let marks = dots.iter().chain(&sheet.no_connects);
        let r = Pt::new(GRID / 3, GRID / 3);
        marks.for_each(|q| l.taken.push((*q - r, *q + r)));
        for d in sheet.shapes.values() {
            l.drawing(d, |q| q);
        }
        let known = |y: &Symbol| p.shown_part(y);
        // A two-pin part needs no pin texts; the supply unit of a larger one does.
        let labelled = |y: &Symbol| p.parts.get(&y.part).is_some_and(|q| q.pins.len() > 2);
        for y in sheet.symbols.values() {
            for d in known(y).iter().flat_map(|q| &q.drawings) {
                l.drawing(d, |q| place(q, y.at, y.rot, y.mirror));
            }
        }
        for (k, y) in &sheet.symbols {
            l.own(Item::Symbol(id, *k), sheet);
            if let Some(part) = known(y).filter(|_| labelled(y)) {
                part.pins.iter().for_each(|n| l.pin(&part, y, n));
            }
        }
        for c in &sheet.children {
            l.own(Item::Sheet(id, c.sheet), sheet);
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
        let boxes: Vec<_> = sheet
            .symbols
            .iter()
            .map(|(k, y)| (*k, symbol_box(p, y)))
            .collect();
        let children_at = sheet.children.iter().map(|c| (c.at, c.at + c.size));
        let solid = children_at.chain(boxes.iter().map(|x| x.1));
        solid.for_each(|a| l.taken.push(a));
        for (k, w) in &sheet.wires {
            l.own(Item::Wire(id, *k), sheet);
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
            l.own(Item::Sheet(id, c.sheet), sheet);
            l.put(
                name.as_deref().unwrap_or("Missing sheet"),
                GRID,
                Ink::Text,
                &spots,
            );
        }
        for ((k, y), (_, area)) in sheet.symbols.iter().zip(&boxes) {
            let Some(part) = known(y) else { continue };
            l.own(Item::Symbol(id, *k), sheet);
            let spots = around(*area);
            if part.prefix == "#PWR" {
                l.put(&part.name, GRID, Ink::Net, &spots);
                continue;
            }
            // One block, so the value always stays next to its designator.
            let name = y.label();
            let name = Some(&name).filter(|d| !d.starts_with('#'));
            let lines = name.into_iter().chain(y.fields.get("value"));
            let lines: Vec<&str> = lines.map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
            l.put(&lines.join("\n"), GRID, Ink::Text, &spots);
        }
        let text = |(k, d): (&ShapeId, &Drawing)| match &d.kind {
            DrawingKind::Text {
                at,
                text,
                height,
                rot,
            } => {
                let (a, b) = l.area(*at, A::CENTER_CENTER, text, height.0, Ink::Text);
                let half = Pt::new((b.x.0 - a.x.0) / 2, (b.y.0 - a.y.0) / 2);
                let turned = rot.0.rem_euclid(180_000) == 90_000;
                let half = if turned {
                    Pt {
                        x: half.y,
                        y: half.x,
                    }
                } else {
                    half
                };
                Some((*k, (*at - half, *at + half)))
            }
            _ => None,
        };
        let texts = sheet.shapes.iter().filter_map(text).collect();
        let parts = sheet.symbols.values().map(|y| y.part);
        Scene {
            sheet: sheet.clone(),
            parts: parts.map(|id| (id, p.parts.get(&id).cloned())).collect(),
            children,
            dots,
            open,
            labels: l.labels,
            boxes,
            texts,
        }
    }
}
