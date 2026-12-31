//! Turns the board into triangles and one flag texture per side.
use super::raster::{BOARD, COPPER, Mask, OPEN, Paint, Part, SILK, Tri, tinted};
use super::{bodies, models};
use cc_fab::font;
use cc_geom::{dist, place};
use cc_model::*;
use egui::Color32;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const DEFAULT_THICKNESS: f64 = 1.6;
const DEFAULT_HEIGHT: f64 = 1.0;
/// The usual courtyard margin (0.25 mm) less `COVER`: without it the body has the size of the part.
const COURTYARD_MARGIN: i64 = 200_000;
/// Bodies reach this far over the pads, so pad edges do not shine through along the box.
const COVER: i64 = 50_000;
/// Copper at the bottom of a blind via: darker, so that the hole shows from above.
const FLOOR: Color32 = Color32::from_rgb(122, 100, 58);
const DESIGNATOR: i64 = 1_000_000;
/// Outline ends closer than this are joined.
const JOIN: f64 = 10_000.0;

type Edge = (Pt, Pt);

/// Sets and clears the flags of texels, as an area with exact borders.
pub struct Area {
    pub set: u8,
    pub clear: u8,
    /// Millimetres, as `Tri`.
    pub quads: Vec<[[f32; 3]; 4]>,
}
pub struct Scene {
    pub tris: Vec<Tri>,
    /// The inner copper layers, only visible through a transparent board.
    pub inner: Vec<Tri>,
    /// Front, back, then the inner copper layers from the top. Empty if the areas were asked for.
    pub masks: Vec<Mask>,
    /// The same as areas, in the order they are applied; empty if textures were asked for.
    pub sheets: Vec<Vec<Area>>,
    /// Width, height and thickness in mm.
    pub size: [f32; 3],
    /// The closed outline with its cut-outs, mm in the scene. An edge that a part brings along, such as the slot of a
    /// jack, has its id.
    outline: Vec<([[f32; 2]; 2], Option<FootprintId>)>,
    /// The holes: both ends of the tool's way, and its radius.
    drills: Vec<([[f32; 2]; 2], f32)>,
    /// Centre of the outline in board coordinates, nm.
    mid: (f64, f64),
    /// Length of the board's diagonal in mm; 0 if there is nothing to draw.
    pub diagonal: f32,
    pub notes: Vec<&'static str>,
}
impl Scene {
    fn empty(notes: Vec<&'static str>) -> Self {
        Scene {
            tris: Vec::new(),
            inner: Vec::new(),
            masks: Vec::new(),
            sheets: Vec::new(),
            size: [0.0; 3],
            outline: Vec::new(),
            drills: Vec::new(),
            mid: (0.0, 0.0),
            diagonal: 0.0,
            notes,
        }
    }
    /// Is a point of the scene on the board? Its holes count as board.
    pub fn inside(&self, p: [f32; 2]) -> bool {
        self.inside_for(p, None)
    }
    /// The same without what the part itself has cut out of the board.
    pub fn inside_for(&self, p: [f32; 2], part: Option<FootprintId>) -> bool {
        let hit = |[a, b]: &&[[f32; 2]; 2]| {
            (a[1] > p[1]) != (b[1] > p[1])
                && p[0] < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1])
        };
        self.edges(part).filter(hit).count() % 2 == 1
    }
    fn edges(&self, part: Option<FootprintId>) -> impl Iterator<Item = &[[f32; 2]; 2]> {
        let own = move |o: &Option<FootprintId>| o.is_some() && *o == part;
        self.outline
            .iter()
            .filter(move |e| !own(&e.1))
            .map(|e| &e.0)
    }
    /// Distance to the nearest edge that the part has not brought along.
    pub fn edge_gap(&self, p: [f32; 2], part: FootprintId) -> f32 {
        let all = self.edges(Some(part)).map(|e| away(p, e));
        all.fold(f32::MAX, f32::min)
    }
    /// Is there a hole at this point, or closer than `near`?
    pub fn drilled(&self, p: [f32; 2], near: f32) -> bool {
        self.drills.iter().any(|(e, r)| away(p, e) < r + near)
    }
    /// Board coordinates in nm to millimetres in the scene.
    pub fn at(&self, p: (f64, f64)) -> [f64; 2] {
        [(p.0 - self.mid.0) / 1e6, (self.mid.1 - p.1) / 1e6]
    }
}
fn away(p: [f32; 2], [a, b]: &[[f32; 2]; 2]) -> f32 {
    let (d, v) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let long = d[0] * d[0] + d[1] * d[1];
    let t = (d[0] * v[0] + d[1] * v[1]) / long;
    let t = if long > 0.0 { t.clamp(0.0, 1.0) } else { 0.0 };
    (v[0] - d[0] * t).hypot(v[1] - d[1] * t)
}
/// The parts on a board: simple shapes, and the bodies read from files.
#[derive(Default)]
pub struct Bodies {
    pub simple: Vec<Tri>,
    pub real: Vec<Part>,
    pub items: Vec<Item>,
    pub notes: Vec<&'static str>,
}

/// What one footprint has in `Bodies`.
pub struct Item {
    pub id: FootprintId,
    pub simple: Range<usize>,
    pub real: Range<usize>,
    /// The box around it, mm in the scene.
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    /// Middle and half the size of the box that is turned with the part, and that turn as cosine and sine.
    pub base: [f32; 4],
    pub turn: [f32; 2],
}
impl Bodies {
    /// The triangles of a part in the scene.
    pub fn triangles<'a>(&'a self, i: &Item) -> impl Iterator<Item = [[f32; 3]; 3]> + 'a {
        let real = self.real[i.real.clone()].iter().flat_map(|p| {
            let map = |t: &cc_step::Triangle| t.at.map(|q| p.place(q));
            p.body.tris.iter().map(map)
        });
        self.simple[i.simple.clone()]
            .iter()
            .map(|t| t.at)
            .chain(real)
    }
    /// The parts to draw: without the hidden ones, the selected ones in another color.
    pub fn shown(
        &self,
        hidden: &BTreeSet<FootprintId>,
        selected: &[FootprintId],
        accent: Color32,
    ) -> Shown {
        let mut out = Shown::default();
        for i in self.items.iter().filter(|i| !hidden.contains(&i.id)) {
            let tint = selected.contains(&i.id).then_some(accent);
            out.simple
                .extend(self.simple[i.simple.clone()].iter().map(|t| Tri {
                    paint: match t.paint {
                        Paint::Solid(c) => Paint::Solid(tinted(c, tint)),
                        other => other,
                    },
                    ..*t
                }));
            let real = self.real[i.real.clone()].iter().cloned();
            out.real.extend(real.map(|p| Part { tint, ..p }));
            out.bases.push((i.base, i.turn, i.lo[2] + i.hi[2] > 0.0));
        }
        out
    }
}
/// What is drawn of the parts.
#[derive(Default)]
pub struct Shown {
    pub simple: Vec<Tri>,
    pub real: Vec<Part>,
    /// Where the parts stand: `Item::base`, `Item::turn` and if it is on the front.
    pub bases: Vec<([f32; 4], [f32; 2], bool)>,
}

/// Even-odd scanline fill, so concave areas, holes and unordered edges need no triangulation.
fn scan(
    size: [usize; 2],
    edges: impl IntoIterator<Item = [(f64, f64); 2]>,
    mut span: impl FnMut(std::ops::Range<usize>),
) {
    let [w, h] = size;
    let clip = |v: f64, max: usize| ((v - 0.5).ceil().max(0.0) as usize).min(max);
    let mut hits: Vec<(usize, f64)> = Vec::new();
    for [a, b] in edges {
        let (a, b) = if a.1 <= b.1 { (a, b) } else { (b, a) };
        for r in clip(a.1, h)..clip(b.1, h) {
            let y = r as f64 + 0.5;
            hits.push((r, a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1)));
        }
    }
    hits.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    for row in hits.chunk_by(|a, b| a.0 == b.0) {
        for s in row.as_chunks::<2>().0 {
            let (l, r) = (clip(s[0].1, w), clip(s[1].1, w));
            if l < r {
                span(s[0].0 * w + l..s[0].0 * w + r);
            }
        }
    }
}
/// The same rule as trapezoids: upper left, upper right, lower right, lower left.
// shortcut: edges that cross between two corners swap at the next corner, cut them there if drawings need it
fn cover(edges: impl IntoIterator<Item = Edge>) -> Vec<[(f64, f64); 4]> {
    let f = |p: Pt| (p.x.0 as f64, p.y.0 as f64);
    let mut all: Vec<[(f64, f64); 2]> = edges
        .into_iter()
        .filter(|(a, b)| a.y != b.y)
        .map(|(a, b)| {
            if a.y < b.y {
                [f(a), f(b)]
            } else {
                [f(b), f(a)]
            }
        })
        .collect();
    all.sort_unstable_by(|a, b| a[0].1.total_cmp(&b[0].1));
    let mut ys: Vec<f64> = all.iter().flatten().map(|p| p.1).collect();
    ys.sort_unstable_by(f64::total_cmp);
    ys.dedup();
    let x = |e: usize, y: f64| {
        let [a, b] = all[e];
        a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1)
    };
    let mut out = Vec::new();
    let mut emit = |(l, r, from): (usize, usize, f64), to: f64| {
        out.push([
            (x(l, from), from),
            (x(r, from), from),
            (x(r, to), to),
            (x(l, to), to),
        ]);
    };
    let (mut active, mut next): (Vec<(f64, usize)>, usize) = (Vec::new(), 0);
    // The open trapezoid to the right of an edge: its other edge, its start and the row it was last seen in.
    let mut open = vec![(usize::MAX, 0.0, 0); all.len()];
    let mut lefts: Vec<usize> = Vec::new();
    for (row, w) in (2..).zip(ys.windows(2)) {
        active.retain(|e| all[e.1][1].1 > w[0]);
        while all.get(next).is_some_and(|e| e[0].1 <= w[0]) {
            active.push((0.0, next));
            next += 1;
        }
        let mid = (w[0] + w[1]) / 2.0;
        active.iter_mut().for_each(|e| e.0 = x(e.1, mid));
        active.sort_by(|a, b| a.0.total_cmp(&b.0));
        let pairs = active.as_chunks::<2>().0;
        for [l, r] in pairs {
            let o = &mut open[l.1];
            if o.0 == r.1 && o.2 + 1 == row {
                o.2 = row;
            } else if o.2 + 1 == row {
                emit((l.1, o.0, o.1), w[0]);
                *o = (r.1, w[0], row);
            } else {
                *o = (r.1, w[0], row);
            }
        }
        for l in lefts.drain(..).filter(|l| open[*l].2 != row) {
            emit((l, open[l].0, open[l].1), w[0]);
        }
        lefts.extend(pairs.iter().map(|p| p[0].1));
    }
    let end = ys.last().copied().unwrap_or(0.0);
    for l in lefts {
        emit((l, open[l].0, open[l].1), end);
    }
    out
}
/// The directions of the walls between two rings at their corners; zero if the walls are flat.
pub(super) fn directions(low: &[[f32; 3]], high: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let n = low.len().min(high.len());
    if n <= 8 {
        return vec![[0.0; 3]; n];
    }
    let minus = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let one = |i: usize| {
        // Rings may repeat a corner where two arcs meet.
        let near = |step: usize| {
            let at = |k: usize| low[(i + k * step) % n];
            (1..n).map(at).find(|p| *p != low[i]).unwrap_or(low[i])
        };
        let (t, up) = (minus(near(1), near(n - 1)), minus(high[i], low[i]));
        [
            t[1] * up[2] - t[2] * up[1],
            t[2] * up[0] - t[0] * up[2],
            t[0] * up[1] - t[1] * up[0],
        ]
    };
    (0..n).map(one).collect()
}
fn ring_edges(r: &[Pt]) -> impl Iterator<Item = Edge> + '_ {
    r.iter().copied().zip(r.iter().copied().cycle().skip(1))
}
/// Rounded rectangle around the origin; a circle and an oval are the case with the largest radius.
fn rounded(size: Pt, radius: i64) -> Vec<Pt> {
    let (w, h) = (size.x.0 as f64 / 2.0, size.y.0 as f64 / 2.0);
    let rad = (radius as f64).clamp(0.0, w.min(h).max(0.0));
    let steps = if rad > 0.0 { 12 } else { 0 };
    let corners = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)];
    let corner = |(i, (sx, sy)): (i32, (f64, f64))| {
        (0..=steps).map(move |k| {
            let a = (f64::from(i) + f64::from(k) / 12.0) * std::f64::consts::FRAC_PI_2;
            Pt::new(
                (sx * (w - rad) + rad * a.cos()).round() as i64,
                (sy * (h - rad) + rad * a.sin()).round() as i64,
            )
        })
    };
    (0..).zip(corners).flat_map(corner).collect()
}
fn circle(c: Pt, d: i64) -> Vec<Pt> {
    let r = rounded(Pt::new(d, d), i64::MAX);
    r.into_iter().map(|p| p + c).collect()
}
fn curve(s: &Seg) -> Vec<Pt> {
    let (a, m, b) = match *s {
        Seg::Line { a, b } => return vec![a, b],
        Seg::Arc { a, mid, b } => (a, mid, b),
    };
    let f = |q: Pt| ((q.x.0 - a.x.0) as f64, (q.y.0 - a.y.0) as f64);
    let ((mx, my), (bx, by)) = (f(m), f(b));
    let det = 2.0 * (mx * by - my * bx);
    if det == 0.0 {
        return vec![a, m, b];
    }
    let (m2, b2) = (mx * mx + my * my, bx * bx + by * by);
    let (cx, cy) = ((by * m2 - my * b2) / det, (mx * b2 - bx * m2) / det);
    let (rad, start) = (cx.hypot(cy), (-cy).atan2(-cx));
    let tau = std::f64::consts::TAU;
    let turn = ((by - cy).atan2(bx - cx) - start).rem_euclid(tau);
    let sweep = if det < 0.0 { turn - tau } else { turn };
    let point = |i: i32| {
        let t = start + sweep * f64::from(i) / 48.0;
        a + Pt::new(
            (cx + rad * t.cos()).round() as i64,
            (cy + rad * t.sin()).round() as i64,
        )
    };
    // The ends stay exact: the outline is closed only if they meet.
    std::iter::once(a)
        .chain((1..48).map(point))
        .chain([b])
        .collect()
}
/// The lines of a drawing; none for text.
fn lines(k: &DrawingKind) -> Vec<Edge> {
    match k {
        DrawingKind::Seg(s) => curve(s).windows(2).map(|w| (w[0], w[1])).collect(),
        DrawingKind::Circle { c, r } => ring_edges(&circle(*c, r.0.saturating_mul(2))).collect(),
        DrawingKind::Poly(p) => std::iter::once(&p.outer)
            .chain(&p.holes)
            .flat_map(|r| ring_edges(r))
            .collect(),
        DrawingKind::Text { .. } => Vec::new(),
    }
}
fn stroke(a: Pt, b: Pt, width: i64) -> Vec<Pt> {
    // Half circles around both ends.
    let (dx, dy) = ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64);
    let (start, r) = (
        dy.atan2(dx) + std::f64::consts::FRAC_PI_2,
        width as f64 / 2.0,
    );
    (0..=17)
        .map(|i| {
            let (c, k) = if i < 9 { (a, i) } else { (b, i - 1) };
            let t = start + f64::from(k) * std::f64::consts::PI / 8.0;
            c + Pt::new((r * t.cos()).round() as i64, (r * t.sin()).round() as i64)
        })
        .collect()
}
fn pad_ring(f: &Placed, pad: &Pad) -> Vec<Pt> {
    let r = match &pad.shape {
        PadShape::Rect => rounded(pad.size, 0),
        PadShape::RoundRect { radius } => rounded(pad.size, radius.0),
        PadShape::Round | PadShape::Oval => rounded(pad.size, i64::MAX),
        PadShape::Polygon(r) => r.clone(),
    };
    on_pad(f, pad, r)
}
fn on_pad(f: &Placed, pad: &Pad, r: Vec<Pt>) -> Vec<Pt> {
    let t = |p| to_board(place(p, pad.at, pad.rot, false), f);
    r.into_iter().map(t).collect()
}
fn bounds(pts: impl IntoIterator<Item = Pt>) -> Option<(Pt, Pt)> {
    pts.into_iter().fold(None, |acc, q| {
        let (lo, hi) = acc.unwrap_or((q, q));
        let lo = Pt {
            x: lo.x.min(q.x),
            y: lo.y.min(q.y),
        };
        let hi = Pt {
            x: hi.x.max(q.x),
            y: hi.y.max(q.y),
        };
        Some((lo, hi))
    })
}
fn flip(l: LayerId, back: bool) -> LayerId {
    let pairs = [(F_CU, B_CU), (F_SILK, B_SILK), (F_MASK, B_MASK)];
    let other = pairs.iter().find_map(|&(a, b)| match l {
        _ if l == a => Some(b),
        _ if l == b => Some(a),
        _ => None,
    });
    if back { other.unwrap_or(l) } else { l }
}
/// Joins ends that almost meet. `None`: the outline is open, so inside and outside are unknown.
fn close(mut edges: Vec<Edge>) -> Option<Vec<Edge>> {
    let mut ends: BTreeMap<Pt, usize> = BTreeMap::new();
    for p in edges.iter().flat_map(|e| [e.0, e.1]) {
        *ends.entry(p).or_default() += 1;
    }
    let mut odd: Vec<Pt> = ends
        .into_iter()
        .filter(|(_, n)| n % 2 == 1)
        .map(|(p, _)| p)
        .collect();
    if odd.len() > 1000 {
        return None;
    }
    while let Some(p) = odd.pop() {
        let near = (0..odd.len()).min_by(|&a, &b| dist(p, odd[a]).total_cmp(&dist(p, odd[b])))?;
        if dist(p, odd[near]) > JOIN {
            return None;
        }
        edges.push((p, odd.swap_remove(near)));
    }
    Some(edges)
}

pub(super) struct Builder {
    half: (f64, f64),
    /// Texels per nm.
    res: f64,
    /// Half of the board's thickness, mm.
    pub z: f32,
    inner: Vec<LayerId>,
    /// The height of each inner layer.
    levels: Vec<f32>,
    out: Scene,
}
impl Builder {
    /// The mask and the flag a layer is drawn with; `None` for layers a finished board does not show.
    fn target(&self, l: LayerId) -> Option<(usize, u8)> {
        Some(match l {
            F_CU => (0, COPPER),
            B_CU => (1, COPPER),
            F_MASK => (0, OPEN),
            B_MASK => (1, OPEN),
            F_SILK => (0, SILK),
            B_SILK => (1, SILK),
            _ => (2 + self.inner.iter().position(|i| *i == l)?, COPPER),
        })
    }
    pub fn at(&self, p: Pt, z: f32) -> [f32; 3] {
        let [x, y] = self.out.at((p.x.0 as f64, p.y.0 as f64));
        [x as f32, y as f32, z]
    }
    pub fn tri(&mut self, at: [[f32; 3]; 3], paint: Paint) {
        self.out.tris.push(Tri {
            at,
            uv: [[0.0; 2]; 3],
            normal: [[0.0; 3]; 3],
            paint,
        });
    }
    /// A quad whose first and last corner share a direction, and the other two.
    pub fn wall(&mut self, q: [[f32; 3]; 4], [a, b]: [[f32; 3]; 2], paint: Paint) {
        let around = [a, b, b, a];
        for i in [[0, 1, 2], [0, 2, 3]] {
            self.out.tris.push(Tri {
                at: i.map(|i| q[i]),
                uv: [[0.0; 2]; 3],
                normal: i.map(|i| around[i]),
                paint,
            });
        }
    }
    pub fn quad(&mut self, q: [[f32; 3]; 4], uv: [[f32; 2]; 4], paint: Paint) {
        for i in [[0, 1, 2], [0, 2, 3]] {
            self.out.tris.push(Tri {
                at: i.map(|i| q[i]),
                uv: i.map(|i| uv[i]),
                normal: [[0.0; 3]; 3],
                paint,
            });
        }
    }
    fn side(&mut self, (a, b): Edge, z: (f32, f32), paint: Paint) {
        let q = [
            self.at(a, z.0),
            self.at(b, z.0),
            self.at(b, z.1),
            self.at(a, z.1),
        ];
        self.wall(q, [[0.0; 3]; 2], paint);
    }
    fn paint(&mut self, side: usize, edges: impl IntoIterator<Item = Edge>, set: u8, clear: u8) {
        if !self.out.sheets.is_empty() {
            return self.area(side, edges, set, clear);
        }
        let (mid, half, res) = (self.out.mid, self.half, self.res);
        let t = |p: Pt| {
            (
                (p.x.0 as f64 - mid.0 + half.0) * res,
                (p.y.0 as f64 - mid.1 + half.1) * res,
            )
        };
        let m = &mut self.out.masks[side];
        let data = &mut m.data;
        scan(
            [m.width, m.height],
            edges.into_iter().map(|(a, b)| [t(a), t(b)]),
            |s| {
                data[s].iter_mut().for_each(|v| *v = *v & !clear | set);
            },
        );
    }
    fn area(&mut self, side: usize, edges: impl IntoIterator<Item = Edge>, set: u8, clear: u8) {
        if set | clear == 0 {
            return;
        }
        let z = match side {
            0 => self.z,
            1 => -self.z,
            i => self.levels[i - 2],
        };
        let quads = cover(edges).into_iter().map(|q| {
            q.map(|p| {
                let [x, y] = self.out.at(p);
                [x as f32, y as f32, z]
            })
        });
        let quads: Vec<_> = quads.collect();
        // Everything that only sets flags may change places, and so may what clears the same ones: the
        // silkscreen is complete before the first pad clears it, and the holes come last.
        let areas = &mut self.out.sheets[side];
        match areas.iter_mut().find(|a| a.set == set && a.clear == clear) {
            Some(a) => a.quads.extend(quads),
            None => areas.push(Area { set, clear, quads }),
        }
    }
    /// A hole from one copper layer to another; one that ends inside the board has a floor.
    fn hole(&mut self, ring: &[Pt], plated: bool, (from, to): (LayerId, LayerId)) {
        let outer = [F_CU, B_CU].into_iter().zip([self.z, -self.z]);
        let inner = self.inner.iter().copied().zip(self.levels.iter().copied());
        let all: Vec<(LayerId, f32)> = outer.chain(inner).collect();
        for (side, _) in all
            .iter()
            .enumerate()
            .filter(|(_, l)| (from..=to).contains(&l.0))
        {
            self.paint(side, ring_edges(ring), 0, BOARD | COPPER);
        }
        let z = |l: LayerId, other: f32| all.iter().find(|x| x.0 == l).map_or(other, |x| x.1);
        let (top, floor) = (z(from, self.z), z(to, -self.z));
        let paint = if plated {
            Paint::Metal
        } else {
            Paint::Laminate
        };
        let level = |z: f32| ring.iter().map(|p| self.at(*p, z)).collect::<Vec<_>>();
        let (low, high) = (level(floor), level(top));
        let around = directions(&low, &high);
        for i in 0..ring.len() {
            let j = (i + 1) % ring.len();
            if ring[i] != ring[j] {
                self.wall(
                    [low[i], low[j], high[j], high[i]],
                    [around[i], around[j]],
                    paint,
                );
            }
        }
        for (end, at) in [(from == F_CU, &low), (to == B_CU, &high)] {
            // Seen from the side it is open to.
            if end && (from, to) != (F_CU, B_CU) {
                for w in at[1..].windows(2) {
                    self.tri([at[0], w[0], w[1]], Paint::Solid(FLOOR));
                }
            }
        }
    }
    /// A drawing on copper, mask or silkscreen, in board coordinates.
    fn drawing(&mut self, layer: LayerId, width: i64, k: &DrawingKind, map: impl Fn(Pt) -> Pt) {
        let Some((side, flag)) = self.target(layer) else {
            return;
        };
        if matches!(k, DrawingKind::Poly(_)) {
            let edges: Vec<Edge> = lines(k)
                .into_iter()
                .map(|(a, b)| (map(a), map(b)))
                .collect();
            self.paint(side, edges, flag, 0);
        }
        for (a, b) in lines(k) {
            self.paint(side, ring_edges(&stroke(map(a), map(b), width)), flag, 0);
        }
    }
    fn text(&mut self, layer: LayerId, width: i64, text: &str, at: Pt, height: Nm, rot: i64) {
        let r = rot.rem_euclid(360_000) as i32;
        // Text that ends up upside down is turned by half a turn, as in the Gerber output.
        let r = if (90_001..=270_000).contains(&r) {
            r - 180_000
        } else {
            r
        };
        let width = if width > 0 {
            width
        } else {
            height.0 / 100 * 15
        };
        for s in font::strokes(
            text,
            at,
            height,
            Angle(r),
            [B_SILK, B_CU, B_MASK].contains(&layer),
        ) {
            self.drawing(layer, width, &DrawingKind::Seg(s), |p| p);
        }
    }
}
pub(super) fn to_board(p: Pt, f: &Placed) -> Pt {
    place(p, f.at, f.rot, f.back)
}
/// `texels` is the texture size along the longer side of the board; 0 gives areas instead of textures.
pub fn build(b: &Board, vias: &ViaRules, texels: usize) -> Scene {
    let mut edges: Vec<Edge> = b.outline.iter().flat_map(|d| lines(&d.kind)).collect();
    edges.extend(
        b.drawings
            .values()
            .filter(|d| d.layer == EDGE)
            .flat_map(|d| lines(&d.kind)),
    );
    let mut owners = vec![None; edges.len()];
    for (id, f) in &b.footprints {
        let own = f.footprint.drawings.iter().filter(|d| d.layer == EDGE);
        let own = own.flat_map(|d| lines(&d.kind));
        let own: Vec<Edge> = own.map(|(a, b)| (to_board(a, f), to_board(b, f))).collect();
        // Lines that are only a piece of the board's edge belong to the board.
        let whole = close(own.clone()).is_some_and(|all| all.len() == own.len());
        owners.resize(owners.len() + own.len(), whole.then_some(*id));
        edges.extend(own);
    }
    let Some((lo, hi)) = bounds(edges.iter().flat_map(|e| [e.0, e.1])) else {
        return Scene::empty(vec!["No board outline"]);
    };
    let Some(edges) = close(edges) else {
        return Scene::empty(vec!["Board outline is not closed"]);
    };
    let (w, h) = (hi.x.0 as f64 - lo.x.0 as f64, hi.y.0 as f64 - lo.y.0 as f64);
    if w <= 0.0 || h <= 0.0 {
        return Scene::empty(vec!["Board outline has no area"]);
    }
    let res = texels as f64 / w.max(h);
    let size = |v: f64| ((v * res).ceil() as usize).clamp(1, texels.max(1));
    let (tw, th) = (size(w), size(h));
    let sum: f64 = b.layers.iter().map(|l| l.thickness.to_mm().max(0.0)).sum();
    let z = if sum > 0.0 { sum } else { DEFAULT_THICKNESS } as f32 / 2.0;
    let inner = inner_layers(b, z);
    let mut s = Builder {
        half: (w / 2.0, h / 2.0),
        res,
        z,
        inner: inner.iter().map(|l| l.0).collect(),
        levels: inner.iter().map(|l| l.1).collect(),
        out: Scene {
            diagonal: (w.hypot(h) / 1e6) as f32,
            mid: (lo.x.0 as f64 + w / 2.0, lo.y.0 as f64 + h / 2.0),
            masks: (0..if texels > 0 { 2 + inner.len() } else { 0 })
                .map(|_| Mask {
                    width: tw,
                    height: th,
                    data: vec![0; tw * th],
                })
                .collect(),
            sheets: (0..if texels > 0 { 0 } else { 2 + inner.len() })
                .map(|_| Vec::new())
                .collect(),
            size: [(w / 1e6) as f32, (h / 1e6) as f32, z * 2.0],
            ..Scene::empty(Vec::new())
        },
    };
    let corners = [lo, Pt { x: hi.x, y: lo.y }, hi, Pt { x: lo.x, y: hi.y }];
    let (u, v) = ((w * res) as f32, (h * res) as f32);
    for (side, z) in [(0, z), (1, -z)] {
        s.paint(side, edges.iter().copied(), BOARD, 0);
        let q = corners.map(|p| s.at(p, z));
        s.quad(
            q,
            [[0.0, 0.0], [u, 0.0], [u, v], [0.0, v]],
            Paint::Face(side),
        );
    }
    let flat = |p: Pt, s: &Builder| {
        let [x, y, _] = s.at(p, 0.0);
        [x, y]
    };
    s.out.outline = edges
        .iter()
        .map(|e| [flat(e.0, &s), flat(e.1, &s)])
        .zip(owners.into_iter().chain(std::iter::repeat(None)))
        .collect();
    for e in edges {
        s.side(e, (-z, z), Paint::Laminate);
    }
    let board = s.out.tris.len();
    for (i, (_, z)) in inner.iter().enumerate() {
        let q = corners.map(|p| s.at(p, *z));
        let uv = [[0.0, 0.0], [u, 0.0], [u, v], [0.0, v]];
        s.quad(q, uv, Paint::Face(2 + i));
    }
    s.out.inner = s.out.tris.split_off(board);
    let copper: Vec<(usize, LayerId)> = [(0, F_CU), (1, B_CU)]
        .into_iter()
        .chain((2..).zip(inner.iter().map(|l| l.0)))
        .collect();

    for zone in b.zones.values().filter(|z| !z.keepout) {
        if zone.filled_at.is_none() {
            s.out.notes = vec![super::STALE];
            continue;
        }
        for &(side, l) in &copper {
            for p in zone.fill.get(&l).into_iter().flatten() {
                let rings = std::iter::once(&p.outer).chain(&p.holes);
                s.paint(side, rings.flat_map(|r| ring_edges(r)), COPPER, 0);
            }
        }
    }
    for t in b.tracks.values() {
        s.drawing(t.layer, t.width.0, &DrawingKind::Seg(t.seg.clone()), |p| p);
    }
    for d in b.drawings.values() {
        match &d.kind {
            DrawingKind::Text {
                at,
                text,
                height,
                rot,
            } => {
                s.text(d.layer, d.width.0, text, *at, *height, i64::from(rot.0));
            }
            k => s.drawing(d.layer, d.width.0, k, |p| p),
        }
    }
    let (mut holes, mut resin) = (Vec::new(), Vec::new());
    for v in b.vias.values() {
        let ring = circle(v.at, v.size.0);
        let (from, to) = (v.from.min(v.to), v.from.max(v.to));
        for (side, _) in copper.iter().filter(|c| from <= c.1 && c.1 <= to) {
            s.paint(*side, ring_edges(&ring), COPPER, 0);
        }
        match vias.of(v).hole {
            Hole::Empty => holes.push((circle(v.at, v.drill.0), true, (from, to))),
            // Resin in the middle of the ring.
            Hole::Plugged | Hole::Filled => resin.push((circle(v.at, v.drill.0), from, to)),
            // Copper lies over it.
            Hole::Capped => {}
        }
        let at = flat(v.at, &s);
        s.out.drills.push(([at, at], v.drill.to_mm() as f32 / 2.0));
    }
    for f in b.footprints.values() {
        let mut art = Vec::new();
        for d in &f.footprint.drawings {
            let layer = flip(d.layer, f.back);
            if [F_SILK, B_SILK].contains(&layer) {
                art.extend(
                    lines(&d.kind)
                        .into_iter()
                        .flat_map(|e| [to_board(e.0, f), to_board(e.1, f)]),
                );
            }
            match &d.kind {
                DrawingKind::Text {
                    at,
                    text,
                    height,
                    rot,
                } => {
                    let turn = i64::from(rot.0) * if f.back { -1 } else { 1 };
                    s.text(
                        layer,
                        d.width.0,
                        text,
                        to_board(*at, f),
                        *height,
                        i64::from(f.rot.0) + turn,
                    );
                }
                k => s.drawing(layer, d.width.0, k, |p| to_board(p, f)),
            }
        }
        art.extend(f.footprint.pads.iter().flat_map(|q| pad_ring(f, q)));
        let (lo, hi) = bounds(art).unwrap_or((f.at, f.at));
        let at = Pt::new(lo.x.0 / 2 + hi.x.0 / 2, lo.y.0.saturating_sub(DESIGNATOR));
        s.text(
            flip(F_SILK, f.back),
            0,
            &f.designator,
            at,
            Nm(DESIGNATOR),
            0,
        );
    }
    // The openings come last: silkscreen is not printed on them.
    for f in b.footprints.values() {
        for pad in &f.footprint.pads {
            let on: Vec<LayerId> = pad.layers.iter().map(|l| flip(*l, f.back)).collect();
            let ring = pad_ring(f, pad);
            for (side, cu, mask) in [(0, F_CU, F_MASK), (1, B_CU, B_MASK)] {
                let copper = on.contains(&cu);
                let open = on.contains(&mask);
                let set = if copper { COPPER } else { 0 } | if open { OPEN } else { 0 };
                s.paint(side, ring_edges(&ring), set, if open { SILK } else { 0 });
            }
            for (side, _) in copper.iter().skip(2).filter(|c| on.contains(&c.1)) {
                s.paint(*side, ring_edges(&ring), COPPER, 0);
            }
            if let Some(d) = &pad.drill {
                let ring = on_pad(f, pad, rounded(d.size, i64::MAX));
                holes.push((ring, d.plated, (F_CU, B_CU)));
                let r = d.size.x.0.min(d.size.y.0) / 2;
                let end = Pt::new(d.size.x.0 / 2 - r, d.size.y.0 / 2 - r);
                let ends = on_pad(f, pad, vec![Pt::default() - end, end]);
                let ends = [ends[0], ends[1]].map(|p| flat(p, &s));
                s.out.drills.push((ends, Nm(r).to_mm() as f32));
            }
        }
    }
    for v in b.vias.values() {
        let open = vias.of(v).open;
        for side in [0, 1].into_iter().filter(|side| open[*side]) {
            s.paint(side, ring_edges(&circle(v.at, v.size.0)), OPEN, SILK);
        }
    }
    for (ring, from, to) in resin {
        for (side, _) in [from == F_CU, to == B_CU]
            .iter()
            .enumerate()
            .filter(|x| *x.1)
        {
            s.paint(side, ring_edges(&ring), 0, COPPER);
        }
    }
    for (ring, plated, span) in holes {
        s.hole(&ring, plated, span);
    }
    s.out
}
/// Real bodies where their files are read, simple ones for the others. Without a tolerance all are simple.
/// The parts in `skip` have none.
pub fn bodies(
    b: &Board,
    scene: &Scene,
    tolerance: Option<f64>,
    skip: &BTreeSet<FootprintId>,
) -> Bodies {
    let mut out = Bodies::default();
    let mut items = Vec::new();
    let mut s = Builder {
        half: (0.0, 0.0),
        res: 0.0,
        z: scene.size[2] / 2.0,
        inner: Vec::new(),
        levels: Vec::new(),
        out: Scene {
            mid: scene.mid,
            ..Scene::empty(Vec::new())
        },
    };
    let kind = |l: LayerId| {
        let listed = b.layers.iter().find(|x| x.id == l).map(|x| x.kind);
        // The board of a preview lists no layers.
        listed.or(match l.0 {
            46 | 47 => Some(LayerKind::Courtyard),
            48 | 49 => Some(LayerKind::Fab),
            _ => None,
        })
    };
    for (id, f) in b.footprints.iter().filter(|x| !skip.contains(x.0)) {
        let first = (s.out.tris.len(), out.real.len());
        let found = tolerance.map(|t| models::parts(f, scene, t, &mut out.real));
        let (real, note) = found.unwrap_or_default();
        out.notes.extend(note.filter(|n| !out.notes.contains(n)));
        if !real {
            body(&mut s, f, kind);
        }
        items.push((*id, first.0..s.out.tris.len(), first.1..out.real.len(), f));
    }
    out.simple = s.out.tris;
    let item = |(id, simple, real, f): (_, Range<usize>, Range<usize>, &Placed)| {
        let (sin, cos) = (f64::from(f.rot.0) / 1000.0).to_radians().sin_cos();
        let (sin, cos) = (sin as f32, cos as f32);
        let [mut lo, mut hi] = [[f32::MAX; 3], [f32::MIN; 3]];
        let [mut from, mut to] = [[f32::MAX; 2], [f32::MIN; 2]];
        let boxes = out.real[real.clone()].iter().flat_map(Part::corners);
        let points = out.simple[simple.clone()].iter().flat_map(|t| t.at);
        for p in points.chain(boxes) {
            for k in 0..3 {
                (lo[k], hi[k]) = (lo[k].min(p[k]), hi[k].max(p[k]));
            }
            let q = [p[0] * cos + p[1] * sin, p[1] * cos - p[0] * sin];
            for k in 0..2 {
                (from[k], to[k]) = (from[k].min(q[k]), to[k].max(q[k]));
            }
        }
        let m = [0, 1].map(|k| (from[k] + to[k]) / 2.0);
        let h = [0, 1].map(|k| (to[k] - from[k]) / 2.0);
        let mid = [m[0] * cos - m[1] * sin, m[0] * sin + m[1] * cos];
        (lo[0] <= hi[0]).then_some(Item {
            id,
            simple,
            real,
            lo,
            hi,
            base: [mid[0], mid[1], h[0], h[1]],
            turn: [cos, sin],
        })
    };
    out.items = items.into_iter().filter_map(item).collect();
    out
}
/// The inner copper layers from the top, and their height above the middle of the board.
fn inner_layers(b: &Board, half: f32) -> Vec<(LayerId, f32)> {
    let mut z = half;
    let mut out = Vec::new();
    for l in &b.layers {
        let t = l.thickness.to_mm().max(0.0) as f32;
        if l.kind == LayerKind::Copper && ![F_CU, B_CU].contains(&l.id) {
            out.push((l.id, z - t / 2.0));
        }
        z -= t;
    }
    out
}
/// The shape of its package family, otherwise a box in the footprint's own axes, so it turns with the part.
fn body(s: &mut Builder, f: &Placed, kind: impl Fn(LayerId) -> Option<LayerKind>) {
    let fp = &f.footprint;
    // Nothing is soldered into a mounting hole: one that is not plated, or one without a part.
    let hole = |p: &Pad| {
        let drill = p.drill.as_ref();
        drill.is_some_and(|d| !d.plated || f.symbol.is_none())
    };
    if fp.pads.iter().all(hole) || bodies::body(s, f) {
        return;
    }
    let drawn = |k: LayerKind| {
        let on = fp.drawings.iter().filter(|d| kind(d.layer) == Some(k));
        let lines = on.flat_map(|d| lines(&d.kind));
        bounds(lines.flat_map(|e| [e.0, e.1])).filter(|(lo, hi)| lo.x < hi.x && lo.y < hi.y)
    };
    // The fabrication outline is the part itself.
    let own = drawn(LayerKind::Fab);
    let mut inset = if own.is_some() { 0 } else { COURTYARD_MARGIN };
    let area = own.or_else(|| drawn(LayerKind::Courtyard)).or_else(|| {
        inset = -COVER;
        let ring = |p: &Pad| match &p.shape {
            PadShape::Polygon(r) => r.clone(),
            _ => rounded(p.size, 0),
        };
        let pads = fp
            .pads
            .iter()
            .flat_map(|p| ring(p).into_iter().map(|q| place(q, p.at, p.rot, false)));
        bounds(pads)
    });
    let Some((mut lo, mut hi)) = area else { return };
    if hi.x.0 - lo.x.0 > 4 * inset && hi.y.0 - lo.y.0 > 4 * inset {
        (lo, hi) = (lo + Pt::new(inset, inset), hi - Pt::new(inset, inset));
    }
    let height = if fp.height.0 > 0 {
        fp.height.to_mm()
    } else {
        DEFAULT_HEIGHT
    } as f32;
    let (base, top) = if f.back {
        (-s.z, -s.z - height)
    } else {
        (s.z, s.z + height)
    };
    let ring = [lo, Pt { x: hi.x, y: lo.y }, hi, Pt { x: lo.x, y: hi.y }].map(|p| to_board(p, f));
    for e in ring_edges(&ring) {
        s.side(e, (base, top), Paint::Solid(bodies::EPOXY));
    }
    let q = ring.map(|p| s.at(p, top));
    s.quad(q, [[0.0; 2]; 4], Paint::Solid(bodies::EPOXY));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ring(p: &[(f64, f64)]) -> Vec<Pt> {
        p.iter().map(|&(x, y)| Pt::mm(x, y)).collect()
    }
    fn poly(outer: &[(f64, f64)], holes: &[&[(f64, f64)]]) -> Drawing {
        let kind = DrawingKind::Poly(Poly {
            outer: ring(outer),
            holes: holes.iter().map(|h| ring(h)).collect(),
        });
        Drawing {
            layer: EDGE,
            width: Nm(0),
            kind,
        }
    }
    fn at(s: &Scene, side: usize, x: f64, y: f64) -> u8 {
        // All test boards start at 0,0 and are 10 mm on the longer side.
        let m = &s.masks[side];
        m.data[(y * 100.0) as usize * m.width + (x * 100.0) as usize]
    }
    #[test]
    fn concave_outline_with_cutout() {
        let l = [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 4.0),
            (4.0, 4.0),
            (4.0, 10.0),
            (0.0, 10.0),
        ];
        let cut = [(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)];
        let b = Board {
            outline: vec![poly(&l, &[&cut])],
            ..Board::default()
        };
        let s = build(&b, &ViaRules::default(), 1000);
        let area = s.masks[0].data.iter().filter(|v| **v & BOARD != 0).count();
        assert_eq!(area, 600_000); // 100 - 36 - 4 mm² at 10_000 texels per mm²
        assert_eq!(
            [
                at(&s, 0, 2.0, 2.0),
                at(&s, 0, 7.0, 7.0),
                at(&s, 1, 0.5, 9.0)
            ],
            [0, 0, BOARD]
        );
        // Two faces and a wall for each of the ten edges.
        assert_eq!(s.tris.len(), 2 * (2 + 10));
    }
    #[test]
    fn areas_cover_the_same_as_the_scan() {
        // A star with a hole, a ring around nothing and a part that only touches a corner.
        let star: Vec<_> = (0..22)
            .map(|i| {
                let (a, r) = (f64::from(i) * 0.2856, if i % 2 == 0 { 9.0 } else { 4.0 });
                (10.0 + r * a.cos(), 10.0 + r * a.sin())
            })
            .collect();
        let hole = [(8.0, 8.0), (12.0, 9.0), (11.0, 12.0)];
        let all = [ring(&star), ring(&hole)];
        let quads = cover(all.iter().flat_map(|r| ring_edges(r)));
        let size = |r: &[(f64, f64)]| {
            let next = r.iter().cycle().skip(1);
            let two: f64 = r.iter().zip(next).map(|(a, b)| a.0 * b.1 - a.1 * b.0).sum();
            two.abs() / 2.0
        };
        let got: f64 = quads.iter().map(|q| size(q)).sum::<f64>() / 1e12;
        let want = size(&star) - size(&hole);
        assert!((got / want - 1.0).abs() < 1e-6, "{got} {want}");
        // As many as corners at most: a trapezoid goes on while its two sides do.
        assert!(
            quads.len() <= star.len() + hole.len() + 4,
            "{}",
            quads.len()
        );
        assert!(cover([]).is_empty());
    }
    #[test]
    fn open_outline_is_reported_and_small_gaps_are_joined() {
        let gap = |g: f64| {
            let seg = |a, b| Drawing {
                layer: EDGE,
                width: Nm(0),
                kind: DrawingKind::Seg(Seg::Line { a, b }),
            };
            let p = ring(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, g)]);
            Board {
                outline: p.windows(2).map(|w| seg(w[0], w[1])).collect(),
                ..Board::default()
            }
        };
        let s = build(&gap(1.0), &ViaRules::default(), 100);
        assert_eq!(
            (s.tris.len(), s.notes),
            (0, vec!["Board outline is not closed"])
        );
        let s = build(&gap(0.005), &ViaRules::default(), 100);
        assert!(s.notes.is_empty() && s.masks[0].data.iter().all(|v| *v == BOARD));
        assert_eq!(
            build(&Board::default(), &ViaRules::default(), 100).notes,
            ["No board outline"]
        );
    }
    #[test]
    fn mounting_holes_are_bare_and_shapes_text_and_inner_copper_show() {
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let kind = |layer, kind| Drawing {
            layer,
            width: Nm::mm(0.2),
            kind,
        };
        let line = |y: f64| {
            DrawingKind::Seg(Seg::Line {
                a: Pt::mm(1.0, y),
                b: Pt::mm(4.0, y),
            })
        };
        let text = DrawingKind::Text {
            at: Pt::mm(7.0, 3.0),
            text: "I".into(),
            height: Nm::mm(2.0),
            rot: Angle(0),
        };
        let layer = |id, kind, um: i64| Layer {
            id,
            name: String::new(),
            kind,
            thickness: Nm(um * 1000),
            epsilon_r: None,
        };
        const IN1: LayerId = LayerId(1);
        let hole = Placed {
            symbol: None,
            designator: "H1".into(),
            footprint: Footprint {
                name: "MountingHole_3.2mm".into(),
                pads: vec![Pad {
                    margin: Default::default(),
                    number: "1".into(),
                    at: Pt::default(),
                    rot: Angle(0),
                    size: Pt::mm(4.0, 4.0),
                    shape: PadShape::Round,
                    drill: Some(Drill {
                        size: Pt::mm(3.2, 3.2),
                        plated: true,
                    }),
                    layers: vec![F_CU, B_CU],
                }],
                ..Footprint::default()
            },
            at: Pt::mm(5.0, 7.0),
            rot: Angle(0),
            back: false,
            locked: true,
            nets: BTreeMap::new(),
            not_fitted: false,
            value: String::new(),
        };
        let mut b = Board {
            layers: vec![
                layer(F_CU, LayerKind::Copper, 100),
                layer(LayerId(50), LayerKind::Dielectric, 200),
                layer(IN1, LayerKind::Copper, 100),
                layer(LayerId(51), LayerKind::Dielectric, 500),
                layer(B_CU, LayerKind::Copper, 100),
            ],
            outline: vec![poly(&square, &[])],
            footprints: BTreeMap::from([(FootprintId(1), hole)]),
            drawings: [
                kind(F_CU, line(1.0)),
                kind(F_SILK, line(2.0)),
                kind(IN1, line(3.0)),
                kind(F_CU, text),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, d)| (ShapeId(i as u128), d))
            .collect(),
            ..Board::default()
        };
        // A teardrop is a zone of high priority that is filled as drawn.
        let area = Poly {
            outer: ring(&[(1.0, 4.0), (4.0, 4.0), (4.0, 5.0)]),
            holes: vec![],
        };
        let zone = Zone {
            net: None,
            layers: vec![B_CU],
            outline: area.outer.clone(),
            priority: 1_000_000,
            keepout: false,
            fill: BTreeMap::from([(B_CU, vec![area])]),
            filled_at: Some(1),
        };
        b.zones.insert(ZoneId(1), zone);
        let s = build(&b, &ViaRules::default(), 1000);
        let none = |b: &Board, s: &Scene| {
            super::bodies(b, s, None, &BTreeSet::new())
                .simple
                .is_empty()
        };
        assert!(none(&b, &s), "a mounting hole has a body");
        let hits = [
            at(&s, 0, 2.0, 1.0),
            at(&s, 0, 2.0, 2.0),
            at(&s, 2, 2.0, 3.0),
            at(&s, 0, 2.0, 3.0),
            at(&s, 1, 3.8, 4.3),
            at(&s, 0, 7.0, 3.0),
        ];
        let copper = BOARD | COPPER;
        assert_eq!(hits, [copper, BOARD | SILK, COPPER, BOARD, copper, copper]);
        // 0.3 mm below the top, half of its own thickness further.
        assert!((s.inner[0].at[0][2] - (0.5 - 0.35)).abs() < 1e-5);
        assert_eq!(s.size, [10.0, 10.0, 1.0]);
        // The same footprint with a part in it gets a body.
        let f = b.footprints.get_mut(&FootprintId(1)).unwrap();
        f.symbol = Some(SymbolId(1));
        let s = build(&b, &ViaRules::default(), 1000);
        assert!(!none(&b, &s));
    }
    #[test]
    fn holes_pads_and_back_parts() {
        let pad = |x: f64, drill: Option<Drill>| Pad {
            margin: Default::default(),
            number: "1".into(),
            at: Pt::mm(x, 0.0),
            rot: Angle(0),
            size: Pt::mm(2.0, 1.0),
            shape: PadShape::Rect,
            layers: if drill.is_some() {
                vec![F_CU, B_CU, F_MASK, B_MASK]
            } else {
                vec![F_CU, F_MASK, F_PASTE]
            },
            drill,
        };
        let slot = Drill {
            size: Pt::mm(1.0, 0.4),
            plated: true,
        };
        let f = Placed {
            symbol: Some(SymbolId(1)),
            designator: String::new(),
            footprint: Footprint {
                pads: vec![pad(-3.0, None), pad(3.0, Some(slot))],
                ..Footprint::default()
            },
            at: Pt::mm(5.0, 5.0),
            rot: Angle(0),
            back: true,
            locked: false,
            nets: BTreeMap::new(),
            not_fitted: false,
            value: String::new(),
        };
        let b = Board {
            outline: vec![poly(
                &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)],
                &[],
            )],
            footprints: BTreeMap::from([(FootprintId(1), f)]),
            ..Board::default()
        };
        let s = build(&b, &ViaRules::default(), 1000);
        // Mirrored: the local x = -3 pad is at board x = 8 and only on the back.
        assert_eq!(
            [at(&s, 0, 8.0, 5.0), at(&s, 1, 8.0, 5.0)],
            [BOARD, BOARD | COPPER | OPEN]
        );
        // The slot goes through both sides, its pad surrounds it on both.
        for side in 0..2 {
            assert_eq!(
                [at(&s, side, 2.4, 5.0), at(&s, side, 1.2, 5.0)],
                [OPEN, BOARD | COPPER | OPEN]
            );
        }
        let body = super::bodies(&b, &s, None, &BTreeSet::new()).simple;
        let low = body
            .iter()
            .flat_map(|t| t.at)
            .map(|p| p[2])
            .fold(0.0, f32::min);
        assert_eq!(body.len(), 10);
        assert!((low + 1.8).abs() < 1e-5, "{low}");
    }
}
