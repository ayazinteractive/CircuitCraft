//! The draft of a part: edits, undo, validation and hit testing. No drawing and no commands here.
use cc_geom::{dist, dist_pt_seg, in_ring, place};
use cc_model::*;
use std::collections::BTreeSet;

/// Schematic grid (50 mil); pins stay on it.
pub const GRID: i64 = 1_270_000;
/// Body lines may use a quarter of the grid.
pub const FINE: i64 = GRID / 4;
pub const PAD_GRID: i64 = 100_000;
/// Lines of a footprint.
pub const ART_GRID: i64 = 50_000;
const LINE: Nm = Nm(150_000);
pub const F_COURTYARD: LayerId = LayerId(47);
pub const F_FAB: LayerId = LayerId(49);
/// One step of the pin and pad arrays may not add more than this.
pub const MAX_ARRAY: u32 = 2000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sel {
    Pin(usize),
    Pad(usize),
    /// A line, area or text of the symbol.
    Shape(usize),
    /// A drawing of the footprint.
    Art(usize),
}
impl Sel {
    /// Does it belong to the footprint?
    pub fn in_footprint(self) -> bool {
        matches!(self, Sel::Pad(_) | Sel::Art(_))
    }
}
#[derive(Clone, Debug, Default)]
pub struct Draft {
    /// `None`: not in the project yet.
    pub id: Option<PartId>,
    /// A built-in or installed part: the first change starts a copy.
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
    /// One undo step. A changed built-in part gets a name of its own when `names` holds its name.
    pub fn edit(&mut self, mut new: Part, names: &[String]) {
        if new == self.part {
            return;
        }
        if self.builtin && new.name == self.base.name && names.contains(&new.name) {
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
/// Trades the shared drawings for those of the unit, so that every tool works on `Part::drawings`. A second call
/// trades them back.
pub fn swap_unit(part: &mut Part, unit: u8) {
    if let Some(u) = usize::from(unit)
        .checked_sub(1)
        .and_then(|i| part.units.get_mut(i))
    {
        std::mem::swap(&mut part.drawings, &mut u.drawings);
    }
}
/// A part in one piece becomes unit A first.
pub fn add_unit(part: &mut Part) {
    if part.units.is_empty() {
        part.pins.iter_mut().for_each(|p| p.unit = 1);
        part.units.push(PartUnit {
            drawings: std::mem::take(&mut part.drawings),
            ..Default::default()
        });
    }
    part.units.push(PartUnit::default());
}
/// Its pins and drawings go with it; what is left of two units is a part in one piece.
pub fn remove_unit(part: &mut Part, unit: u8) {
    let i = usize::from(unit).wrapping_sub(1);
    if i >= part.units.len() {
        return;
    }
    part.units.remove(i);
    part.pins.retain(|p| p.unit != unit);
    let after = part.pins.iter_mut().filter(|p| p.unit > unit);
    after.for_each(|p| p.unit -= 1);
    if part.units.len() == 1 {
        let own = part.units.drain(..).flat_map(|u| u.drawings);
        part.drawings.extend(own);
        part.pins.iter_mut().for_each(|p| p.unit = 0);
    }
}
pub fn add_pin(part: &mut Part, unit: u8) -> Sel {
    let number = free_number(part.pins.iter().map(|x| x.number.as_str()));
    let used = part.pins.iter().filter(|x| [0, unit].contains(&x.unit));
    let used: Vec<Pt> = used.map(|x| x.at).collect();
    part.pins.push(Pin {
        unit,
        hidden: false,
        name: number.clone(),
        number,
        at: free_place(&used, Pt::new(-4 * GRID, 0), Pt::new(0, GRID)),
        dir: Angle(180_000),
        kind: PinKind::Passive,
    });
    Sel::Pin(part.pins.len() - 1)
}
/// A box with a pin for every pad, numbered down the left side and up the right one: the symbol to start from.
pub fn box_symbol(part: &mut Part) {
    let mut numbers: Vec<String> = Vec::new();
    for pad in part.footprint.iter().flat_map(|f| &f.pads) {
        if !pad.number.is_empty() && !numbers.contains(&pad.number) {
            numbers.push(pad.number.clone());
        }
    }
    let (n, left) = (numbers.len() as i64, numbers.len().div_ceil(2) as i64);
    if n == 0 {
        return;
    }
    for (i, number) in (0..n).zip(numbers) {
        let right = i >= left;
        let row = if right { n - 1 - i } else { i };
        let (y, side) = ((2 * row + 1 - left) * GRID, if right { 1 } else { -1 });
        let at = Pt::new(6 * GRID * side, y);
        let lead = forms(Form::Line, Pt::new(4 * GRID * side, y), at, false);
        add_drawings(part, lead, None);
        part.pins.push(Pin {
            unit: 0,
            hidden: false,
            name: number.clone(),
            number,
            at,
            dir: Angle(if right { 0 } else { 180_000 }),
            kind: PinKind::Passive,
        });
    }
    let corner = Pt::new(4 * GRID, left * GRID);
    let body = forms(Form::Rect, Pt::default() - corner, corner, false);
    add_drawings(part, body, None);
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
        margin: Default::default(),
        number,
        at: free_place(&used, Pt::default(), Pt::new(2_000_000, 0)),
        rot: Angle(0),
        size: Pt::new(1_000_000, 1_000_000),
        shape: PadShape::Rect,
        drill: None,
        layers: vec![F_CU, F_MASK, F_PASTE],
    });
    Sel::Pad(f.pads.len() - 1)
}
/// The first free number for an array of pins or pads.
pub fn next_number(part: &Part, pads: bool) -> u32 {
    let numbers: Vec<&str> = if pads {
        let pads = part.footprint.iter().flat_map(|f| &f.pads);
        pads.map(|x| x.number.as_str()).collect()
    } else {
        part.pins.iter().map(|x| x.number.as_str()).collect()
    };
    let top = numbers.iter().filter_map(|n| n.parse::<u32>().ok()).max();
    top.unwrap_or(0).saturating_add(1)
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Order {
    /// Along the first row, then the next one.
    #[default]
    Rows,
    /// Down the first column, then the next one.
    Columns,
    /// Down the left column and up the right one, like a DIP.
    Around,
    /// A1, A2, B1: rows have letters, without I, O, Q, S, X and Z.
    Balls,
}
/// A grid of pins or pads added in one step.
#[derive(Clone, Debug, PartialEq)]
pub struct Array {
    pub pads: bool,
    pub columns: u32,
    pub rows: u32,
    /// Distance between columns and between rows.
    pub pitch: Pt,
    pub center: Pt,
    pub first: u32,
    pub order: Order,
}
fn ball_row(mut n: u32) -> String {
    const LETTERS: &[u8; 20] = b"ABCDEFGHJKLMNPRTUVWY";
    let mut out = Vec::new();
    loop {
        out.push(char::from(LETTERS[(n % 20) as usize]));
        if n < 20 {
            break;
        }
        n = n / 20 - 1;
    }
    out.iter().rev().collect()
}
impl Array {
    /// Adds the items; the last one is selected.
    pub fn add(&self, part: &mut Part, unit: u8) -> Result<Sel, String> {
        let (nx, ny) = (self.columns, self.rows);
        if nx == 0 || ny == 0 || nx.saturating_mul(ny) > MAX_ARRAY {
            return Err(format!(
                "Columns times rows must be between 1 and {MAX_ARRAY}."
            ));
        }
        if (nx > 1 && self.pitch.x.0 <= 0) || (ny > 1 && self.pitch.y.0 <= 0) {
            return Err("The pitch must be larger than zero.".into());
        }
        if self.order == Order::Around && nx != 2 {
            return Err("This numbering needs two columns.".into());
        }
        let mut items = Vec::new();
        for y in 0..ny {
            for x in 0..nx {
                let step = match self.order {
                    Order::Rows => y * nx + x,
                    Order::Columns => x * ny + y,
                    Order::Around if x == 0 => y,
                    Order::Around => 2 * ny - 1 - y,
                    Order::Balls => 0,
                };
                let number = match self.order {
                    Order::Balls => format!("{}{}", ball_row(y), x.saturating_add(self.first)),
                    _ => self.first.saturating_add(step).to_string(),
                };
                let off = |i: u32, n: u32, p: Nm| (2 * i64::from(i) + 1 - i64::from(n)) * p.0 / 2;
                let at = self.center + Pt::new(off(x, nx, self.pitch.x), off(y, ny, self.pitch.y));
                items.push((step, number, at, nx > 1 && x >= nx / 2));
            }
        }
        // The list follows the numbers; the balls are already in order.
        items.sort_by_key(|x| x.0);
        if self.pads {
            for (_, number, at, _) in items {
                let sel = add_pad(part);
                let pads = part.footprint.as_mut().map(|f| &mut f.pads);
                if let (Sel::Pad(i), Some(pads)) = (sel, pads)
                    && let Some(pad) = pads.get_mut(i)
                {
                    (pad.number, pad.at) = (number, at);
                    // New pads fit between their neighbours.
                    let room = |n: u32, p: Nm| if n > 1 { p.0 * 6 / 10 } else { i64::MAX };
                    let side = room(nx, self.pitch.x).min(room(ny, self.pitch.y));
                    if side < pad.size.x.0 {
                        pad.size = Pt::new(side, side);
                    }
                }
            }
            let n = part.footprint.as_ref().map_or(0, |f| f.pads.len());
            return Ok(Sel::Pad(n.saturating_sub(1)));
        }
        for (_, number, at, right) in items {
            part.pins.push(Pin {
                unit,
                hidden: false,
                name: number.clone(),
                number,
                at: snap(at, GRID),
                dir: Angle(if right { 0 } else { 180_000 }),
                kind: PinKind::Passive,
            });
        }
        Ok(Sel::Pin(part.pins.len().saturating_sub(1)))
    }
}
/// What a drawing tool makes from its points; nothing when it would have no size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Line,
    Rect,
    /// `a` is the center.
    Circle,
    /// Through the third point.
    Arc(Pt),
}
pub fn forms(form: Form, a: Pt, b: Pt, footprint: bool) -> Vec<DrawingKind> {
    let line = |a, b| DrawingKind::Seg(Seg::Line { a, b });
    let corners = [a, Pt { x: b.x, y: a.y }, b, Pt { x: a.x, y: b.y }];
    match form {
        _ if a == b => Vec::new(),
        Form::Line => vec![line(a, b)],
        Form::Rect if a.x == b.x || a.y == b.y => Vec::new(),
        // A filled area on silkscreen would print as a block, so a footprint gets four lines.
        Form::Rect if footprint => (0..4)
            .map(|i| line(corners[i], corners[(i + 1) % 4]))
            .collect(),
        Form::Rect => vec![DrawingKind::Poly(Poly {
            outer: corners.to_vec(),
            holes: Vec::new(),
        })],
        Form::Circle => vec![DrawingKind::Circle {
            c: a,
            r: Nm(dist(a, b).round() as i64),
        }],
        Form::Arc(mid) if cc_geom::cross(a, mid, b) == 0 => vec![line(a, b)],
        Form::Arc(mid) => vec![DrawingKind::Seg(Seg::Arc { a, mid, b })],
    }
}
/// Adds drawings to the symbol, or to a layer of the footprint; the last one is selected.
pub fn add_drawings(
    part: &mut Part,
    kinds: Vec<DrawingKind>,
    layer: Option<LayerId>,
) -> Option<Sel> {
    if kinds.is_empty() {
        return None;
    }
    let width = match layer {
        None => LINE,
        Some(F_COURTYARD) => Nm(50_000),
        Some(F_FAB) => Nm(100_000),
        Some(_) => Nm(120_000),
    };
    let new = kinds.into_iter().map(|kind| Drawing {
        layer: layer.unwrap_or_default(),
        width,
        kind,
    });
    if layer.is_none() {
        part.drawings.extend(new);
        return Some(Sel::Shape(part.drawings.len() - 1));
    }
    let name = part.name.clone();
    let f = part.footprint.get_or_insert_with(|| Footprint {
        name,
        ..Default::default()
    });
    f.drawings.extend(new);
    Some(Sel::Art(f.drawings.len() - 1))
}
/// The box around a pad.
pub fn pad_box(p: &Pad) -> (Pt, Pt) {
    let ring = pad_ring(p);
    bounds(&ring).unwrap_or((p.at, p.at))
}
fn bounds(v: &[Pt]) -> Option<(Pt, Pt)> {
    let (x, y) = (v.iter().map(|p| p.x), v.iter().map(|p| p.y));
    let lo = Pt {
        x: x.clone().min()?,
        y: y.clone().min()?,
    };
    Some((
        lo,
        Pt {
            x: x.max()?,
            y: y.max()?,
        },
    ))
}
/// Replaces the courtyard with a rectangle around pads and body. `false`: there is nothing to surround.
pub fn courtyard(f: &mut Footprint, excess: Nm) -> bool {
    f.drawings.retain(|d| d.layer != F_COURTYARD);
    let mut around: Vec<Pt> = f.pads.iter().flat_map(pad_ring).collect();
    let body = f.drawings.iter().filter(|d| d.layer == F_FAB);
    around.extend(body.flat_map(|d| points(&d.kind)));
    let Some((lo, hi)) = bounds(&around) else {
        return false;
    };
    // Outwards to 0.01 mm.
    let down = |v: Nm| (v.0 - excess.0).div_euclid(10_000) * 10_000;
    let up = |v: Nm| -((-v.0 - excess.0).div_euclid(10_000) * 10_000);
    let (a, b) = (Pt::new(down(lo.x), down(lo.y)), Pt::new(up(hi.x), up(hi.y)));
    f.drawings.extend(
        forms(Form::Rect, a, b, true)
            .into_iter()
            .map(|kind| Drawing {
                layer: F_COURTYARD,
                width: Nm(50_000),
                kind,
            }),
    );
    true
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
        Sel::Art(i) => {
            if let Some(f) = &mut part.footprint {
                cut(&mut f.drawings, i);
            }
        }
        Sel::Pad(i) => {
            if let Some(f) = &mut part.footprint {
                cut(&mut f.pads, i);
            }
        }
    }
}
const SIDES: [(LayerId, LayerId, LayerId); 2] = [(F_CU, F_MASK, F_PASTE), (B_CU, B_MASK, B_PASTE)];
/// The copper sides of a pad and the layers of their openings.
fn openings(pad: &Pad, paste: bool) -> Vec<LayerId> {
    let sides = SIDES.iter().filter(|s| pad.layers.contains(&s.0));
    sides.map(|s| if paste { s.2 } else { s.1 }).collect()
}
/// Is the solder mask, or the paste stencil, open over the copper of the pad?
pub fn is_open(pad: &Pad, paste: bool) -> bool {
    openings(pad, paste).iter().any(|l| pad.layers.contains(l))
}
/// A pad has exactly the openings it lists, so they are always written out.
pub fn set_open(pad: &mut Pad, paste: bool, on: bool) {
    let layers = openings(pad, paste);
    pad.layers.retain(|l| !layers.contains(l));
    if on {
        pad.layers.extend(layers);
    }
}
/// Moves the copper to these sides; the mask opening follows, paste is only for surface pads.
fn set_copper(pad: &mut Pad, sides: &[LayerId], paste: bool) {
    let mask = is_open(pad, false);
    for (cu, m, p) in SIDES {
        pad.layers.retain(|l| ![cu, m, p].contains(l));
    }
    pad.layers.extend(sides);
    set_open(pad, false, mask);
    set_open(pad, true, paste);
}
/// Puts a surface pad on the front or on the back.
pub fn set_back(pad: &mut Pad, back: bool) {
    let paste = is_open(pad, true);
    set_copper(pad, &[if back { B_CU } else { F_CU }], paste);
}
/// A zero size makes a surface pad; a new hole puts copper on both sides.
pub fn set_drill(pad: &mut Pad, size: Pt) {
    let old = pad.drill.take();
    if size.x.0 <= 0 || size.y.0 <= 0 {
        if old.is_some() {
            let side = if pad.layers.contains(&F_CU) {
                F_CU
            } else {
                B_CU
            };
            let paste = is_open(pad, false);
            set_copper(pad, &[side], paste);
        }
        return;
    }
    if old.is_none() {
        set_copper(pad, &[F_CU, B_CU], false);
    }
    let plated = old.is_none_or(|d| d.plated);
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
            if let Some(d) = part.drawings.get_mut(i) {
                translate(&mut d.kind, snap(by, FINE));
            }
        }
        Sel::Art(i) => {
            if let Some(d) = part.footprint.as_mut().and_then(|f| f.drawings.get_mut(i)) {
                translate(&mut d.kind, snap(by, ART_GRID));
            }
        }
    }
}
/// A quarter turn counterclockwise; drawings do not turn.
pub fn rotate(part: &mut Part, sel: Sel) {
    let turn = |a: &mut Angle| a.0 = (a.0.rem_euclid(360_000) + 90_000) % 360_000;
    match sel {
        Sel::Pin(i) => {
            if let Some(x) = part.pins.get_mut(i) {
                turn(&mut x.dir);
            }
        }
        Sel::Pad(i) => {
            if let Some(x) = part.footprint.as_mut().and_then(|f| f.pads.get_mut(i)) {
                turn(&mut x.rot);
            }
        }
        Sel::Shape(_) | Sel::Art(_) => {}
    }
}
fn translate(kind: &mut DrawingKind, by: Pt) {
    let points: Vec<&mut Pt> = match kind {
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
fn nearest(v: impl Iterator<Item = f64>, tol: f64) -> Option<usize> {
    v.enumerate()
        .filter(|(_, d)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}
/// The nearest pin, otherwise the nearest body line; the inside of an area comes last.
pub fn hit_symbol(part: &Part, unit: u8, at: Pt, tol: f64) -> Option<Sel> {
    // A pin of another unit is not on screen.
    let far = |x: &Pin| {
        if [0, unit].contains(&x.unit) {
            dist(x.at, at)
        } else {
            f64::INFINITY
        }
    };
    nearest(part.pins.iter().map(far), tol)
        .map(Sel::Pin)
        .or_else(|| {
            let v = part.drawings.iter().map(|d| distance(&d.kind, at, tol));
            nearest(v, tol).map(Sel::Shape)
        })
}
/// The top pad under the point, otherwise the nearest drawing. Round pads are picked by their box.
pub fn hit_footprint(part: &Part, at: Pt, tol: f64) -> Option<Sel> {
    let f = part.footprint.as_ref()?;
    let pad = f.pads.iter().rposition(|p| {
        let back = Angle(p.rot.0.wrapping_neg());
        let q = place(at - p.at, Pt::default(), back, false);
        if let PadShape::Polygon(v) = &p.shape {
            return in_ring(q, v);
        }
        let inside = |v: Nm, size: Nm| (v.0 as f64).abs() <= size.0 as f64 / 2.0;
        inside(q.x, p.size.x) && inside(q.y, p.size.y)
    });
    pad.map(Sel::Pad).or_else(|| {
        let v = f.drawings.iter().map(|d| distance(&d.kind, at, tol));
        nearest(v, tol).map(Sel::Art)
    })
}
fn pad_ring(p: &Pad) -> Vec<Pt> {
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
/// Points that surround a drawing.
pub fn points(kind: &DrawingKind) -> Vec<Pt> {
    match kind {
        DrawingKind::Seg(Seg::Line { a, b }) => vec![*a, *b],
        DrawingKind::Seg(Seg::Arc { a, mid, b }) => vec![*a, *mid, *b],
        DrawingKind::Circle { c, r } => {
            let r = Pt { x: *r, y: *r };
            vec![*c - r, *c + r]
        }
        DrawingKind::Poly(q) => q.outer.clone(),
        DrawingKind::Text {
            at, text, height, ..
        } => {
            let half = Pt::new(height.0 * text.chars().count() as i64 / 3, height.0 / 2);
            vec![*at - half, *at + half]
        }
    }
}
/// Points that surround the selected item.
pub fn outline(part: &Part, sel: Sel) -> Vec<Pt> {
    let f = part.footprint.as_ref();
    match sel {
        Sel::Pin(i) => part.pins.get(i).map(|x| x.at).into_iter().collect(),
        Sel::Pad(i) => f
            .and_then(|f| f.pads.get(i))
            .map_or_else(Vec::new, pad_ring),
        Sel::Shape(i) => part
            .drawings
            .get(i)
            .map_or_else(Vec::new, |d| points(&d.kind)),
        Sel::Art(i) => f
            .and_then(|f| f.drawings.get(i))
            .map_or_else(Vec::new, |d| points(&d.kind)),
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
    let copper = |p: &&Pad| p.layers.iter().any(|l| *l <= B_CU);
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
        if copper(&p) && !seen.contains(p.number.as_str()) && lone.insert(p.number.as_str()) {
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
    fn a_footprint_gives_a_symbol_to_start_from() {
        let mut p = part("OPAMP");
        (p.pins, p.drawings) = Default::default();
        box_symbol(&mut p);
        let at = |n: usize| (p.pins[n].number.as_str(), p.pins[n].at);
        assert_eq!(at(0), ("1", Pt::new(-6 * GRID, -3 * GRID)));
        assert_eq!(at(7), ("8", Pt::new(6 * GRID, -3 * GRID)));
        assert_eq!((p.pins.len(), p.drawings.len()), (8, 9));
        assert!(check(&p, &[]).is_empty(), "{:?}", check(&p, &[]));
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
        let mut add = |form, a, b| add_drawings(&mut p, forms(form, a, b, false), None);
        assert_eq!(add(Form::Rect, c(-3, -3), c(-3, 3)), None);
        add(Form::Rect, c(-3, -3), c(3, 3));
        add(Form::Line, c(-1, 0), c(1, 0));
        let tol = GRID as f64 / 4.0;
        assert_eq!(hit_symbol(&p, 0, c(0, -2), tol), Some(Sel::Pin(0)));
        assert_eq!(hit_symbol(&p, 0, c(0, 0), tol), Some(Sel::Shape(1)));
        assert_eq!(hit_symbol(&p, 0, c(2, 1), tol), Some(Sel::Shape(0)));
        assert_eq!(hit_symbol(&p, 0, c(4, 0), tol), None);
    }
    #[test]
    fn rotated_pad_is_hit_and_moved_on_the_grid() {
        let mut p = part("R");
        let f = p.footprint.as_mut().unwrap();
        f.pads[1].size = Pt::mm(3.0, 0.4);
        f.pads[1].rot = Angle(90_000);
        assert_eq!(hit_footprint(&p, Pt::mm(0.95, 1.4), 0.0), Some(Sel::Pad(1)));
        assert_eq!(hit_footprint(&p, Pt::mm(2.5, 0.0), 0.0), None);
        rotate(&mut p, Sel::Pad(1));
        assert_eq!(hit_footprint(&p, Pt::mm(0.95, 1.4), 0.0), None);
        shift(&mut p, Sel::Pad(1), Pt::mm(0.08, 1.02));
        assert_eq!(p.footprint.unwrap().pads[1].at, Pt::mm(1.0, 1.0));
    }
    #[test]
    fn arrays_number_their_items() {
        let mut a = Array {
            pads: false,
            columns: 2,
            rows: 3,
            pitch: Pt::new(8 * GRID, 2 * GRID),
            center: Pt::default(),
            first: 1,
            order: Order::Around,
        };
        let mut p = Part::default();
        assert_eq!(a.add(&mut p, 0), Ok(Sel::Pin(5)));
        let at = |n: &str| p.pins.iter().find(|x| x.number == n).unwrap();
        assert_eq!(at("1").at, Pt::new(-4 * GRID, -2 * GRID));
        assert_eq!(
            (at("4").at, at("4").dir),
            (Pt::new(4 * GRID, 2 * GRID), Angle(0))
        );
        assert_eq!(next_number(&p, false), 7);
        (a.pads, a.rows, a.columns, a.order) = (true, 21, 2, Order::Balls);
        (a.pitch, p) = (Pt::mm(0.8, 0.8), Part::default());
        a.add(&mut p, 0).unwrap();
        let pads = &p.footprint.as_ref().unwrap().pads;
        let names: Vec<_> = pads.iter().map(|x| x.number.as_str()).collect();
        assert_eq!(
            (names[0], names[3], names[16], names[41]),
            ("A1", "B2", "J1", "AA2")
        );
        assert_eq!(pads[0].size, Pt::mm(0.48, 0.48));
        a.columns = u32::MAX;
        assert!(a.add(&mut p, 0).is_err());
        (a.columns, a.order) = (3, Order::Around);
        assert!(a.add(&mut p, 0).is_err());
    }
    #[test]
    fn courtyard_surrounds_pads_and_is_replaced() {
        let mut f = part("R").footprint.unwrap();
        for _ in 0..2 {
            assert!(courtyard(&mut f, Nm::mm(0.25)));
        }
        let yard: Vec<_> = f
            .drawings
            .iter()
            .filter(|d| d.layer == F_COURTYARD)
            .collect();
        assert_eq!(yard.len(), 4);
        assert_eq!(
            points(&yard[0].kind),
            [Pt::mm(-1.7, -0.98), Pt::mm(1.7, -0.98)]
        );
        assert!(!courtyard(&mut Footprint::default(), Nm::mm(0.25)));
    }
    #[test]
    fn new_pads_follow_the_pins() {
        let mut p = Part::default();
        add_pin(&mut p, 0);
        add_pin(&mut p, 0);
        assert_ne!(p.pins[0].at, p.pins[1].at);
        p.pins[1].number = "K".into();
        for _ in 0..3 {
            add_pad(&mut p);
        }
        let pads = &mut p.footprint.as_mut().unwrap().pads;
        let numbers: Vec<_> = pads.iter().map(|x| x.number.as_str()).collect();
        assert_eq!(numbers, ["1", "K", "2"]);
        set_drill(&mut pads[0], Pt::mm(0.8, 0.8));
        assert_eq!(pads[0].layers, [F_CU, B_CU, F_MASK, B_MASK]);
        set_drill(&mut pads[0], Pt::mm(0.9, 0.9));
        assert!(!is_open(&pads[0], true));
        set_drill(&mut pads[0], Pt::default());
        assert_eq!(
            (&pads[0].drill, &pads[0].layers),
            (&None, &vec![F_CU, F_MASK, F_PASTE])
        );
        set_back(&mut pads[0], true);
        assert_eq!(pads[0].layers, [B_CU, B_MASK, B_PASTE]);
        // A covered pad stays covered.
        set_open(&mut pads[0], false, false);
        set_drill(&mut pads[0], Pt::mm(0.8, 0.8));
        assert_eq!(pads[0].layers, [F_CU, B_CU]);
        delete(&mut p, Sel::Pin(0));
        delete(&mut p, Sel::Pin(9));
        assert_eq!(p.pins.len(), 1);
    }
}
