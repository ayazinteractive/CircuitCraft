//! Turns the board into triangles and one flag texture per side.
use super::raster::{BOARD, COPPER, Mask, OPEN, Paint, Part, SILK, Tri};
use super::{bodies, models};
use cc_fab::font;
use cc_geom::{dist, place};
use cc_model::*;
use std::collections::BTreeMap;

const DEFAULT_THICKNESS: f64 = 1.6;
const DEFAULT_HEIGHT: f64 = 1.0;
/// The usual courtyard margin (0.25 mm) less `COVER`: without it the body has the size of the part.
const COURTYARD_MARGIN: i64 = 200_000;
/// Bodies reach this far over the pads, so pad edges do not shine through along the box.
const COVER: i64 = 50_000;
const DESIGNATOR: i64 = 1_000_000;
/// Outline ends closer than this are joined.
const JOIN: f64 = 10_000.0;

type Edge = (Pt, Pt);

pub struct Scene {
    pub tris: Vec<Tri>,
    /// The inner copper layers, only visible through a transparent board.
    pub inner: Vec<Tri>,
    /// Front, back, then the inner copper layers from the top.
    pub masks: Vec<Mask>,
    /// Width, height and thickness in mm.
    pub size: [f32; 3],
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
            size: [0.0; 3],
            mid: (0.0, 0.0),
            diagonal: 0.0,
            notes,
        }
    }
    /// Board coordinates in nm to millimetres in the scene.
    pub fn at(&self, p: (f64, f64)) -> [f64; 2] {
        [(p.0 - self.mid.0) / 1e6, (self.mid.1 - p.1) / 1e6]
    }
}
/// The parts on a board: simple shapes, and the bodies read from files.
#[derive(Default)]
pub struct Bodies {
    pub simple: Vec<Tri>,
    pub real: Vec<Part>,
    pub notes: Vec<&'static str>,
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
            paint,
        });
    }
    pub fn quad(&mut self, q: [[f32; 3]; 4], uv: [[f32; 2]; 4], paint: Paint) {
        for i in [[0, 1, 2], [0, 2, 3]] {
            self.out.tris.push(Tri {
                at: i.map(|i| q[i]),
                uv: i.map(|i| uv[i]),
                paint,
            });
        }
    }
    fn wall(&mut self, (a, b): Edge, z: (f32, f32), paint: Paint) {
        let q = [
            self.at(a, z.0),
            self.at(b, z.0),
            self.at(b, z.1),
            self.at(a, z.1),
        ];
        self.quad(q, [[0.0; 2]; 4], paint);
    }
    fn paint(&mut self, side: usize, edges: impl IntoIterator<Item = Edge>, set: u8, clear: u8) {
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
    fn hole(&mut self, ring: &[Pt], plated: bool) {
        for side in 0..self.out.masks.len() {
            self.paint(side, ring_edges(ring), 0, BOARD | COPPER);
        }
        let paint = if plated {
            Paint::Metal
        } else {
            Paint::Laminate
        };
        for e in ring_edges(ring) {
            self.wall(e, (-self.z, self.z), paint);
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
/// `texels` is the texture size along the longer side of the board.
pub fn build(b: &Board, texels: usize) -> Scene {
    let mut edges: Vec<Edge> = b.outline.iter().flat_map(|d| lines(&d.kind)).collect();
    edges.extend(
        b.drawings
            .values()
            .filter(|d| d.layer == EDGE)
            .flat_map(|d| lines(&d.kind)),
    );
    for f in b.footprints.values() {
        let own = f.footprint.drawings.iter().filter(|d| d.layer == EDGE);
        edges.extend(
            own.flat_map(|d| lines(&d.kind))
                .map(|(a, b)| (to_board(a, f), to_board(b, f))),
        );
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
        out: Scene {
            diagonal: (w.hypot(h) / 1e6) as f32,
            mid: (lo.x.0 as f64 + w / 2.0, lo.y.0 as f64 + h / 2.0),
            masks: (0..2 + inner.len())
                .map(|_| Mask {
                    width: tw,
                    height: th,
                    data: vec![0; tw * th],
                })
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
    for e in edges {
        s.wall(e, (-z, z), Paint::Laminate);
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
    let mut holes = Vec::new();
    for v in b.vias.values() {
        let ring = circle(v.at, v.size.0);
        let through = [F_CU, B_CU].map(|l| v.from.min(v.to) <= l && l <= v.from.max(v.to));
        let (from, to) = (v.from.min(v.to), v.from.max(v.to));
        for (side, _) in copper.iter().filter(|c| from <= c.1 && c.1 <= to) {
            s.paint(*side, ring_edges(&ring), COPPER, 0);
        }
        // shortcut: a blind or buried via shows no hole, add a pit when such boards are supported
        if through == [true, true] {
            holes.push((circle(v.at, v.drill.0), true));
        }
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
                holes.push((on_pad(f, pad, rounded(d.size, i64::MAX)), d.plated));
            }
        }
    }
    for (ring, plated) in holes {
        s.hole(&ring, plated);
    }
    s.out
}
/// Real bodies where their files are read, simple ones for the others. Without a tolerance all are simple.
pub fn bodies(b: &Board, scene: &Scene, tolerance: Option<f64>) -> Bodies {
    let mut out = Bodies::default();
    let mut s = Builder {
        half: (0.0, 0.0),
        res: 0.0,
        z: scene.size[2] / 2.0,
        inner: Vec::new(),
        out: Scene {
            mid: scene.mid,
            ..Scene::empty(Vec::new())
        },
    };
    let yard = |l: LayerId| {
        b.layers
            .iter()
            .any(|x| x.id == l && x.kind == LayerKind::Courtyard)
    };
    for f in b.footprints.values() {
        let found = tolerance.map(|t| models::parts(f, scene, t, &mut out.real));
        let (real, note) = found.unwrap_or_default();
        out.notes.extend(note.filter(|n| !out.notes.contains(n)));
        if !real {
            body(&mut s, f, yard);
        }
    }
    out.simple = s.out.tris;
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
fn body(s: &mut Builder, f: &Placed, yard: impl Fn(LayerId) -> bool) {
    let fp = &f.footprint;
    // Nothing is soldered into a mounting hole: one that is not plated, or one without a part.
    let hole = |p: &Pad| {
        let drill = p.drill.as_ref();
        drill.is_some_and(|d| !d.plated || f.symbol.is_none())
    };
    if fp.pads.iter().all(hole) || bodies::body(s, f) {
        return;
    }
    let art = fp
        .drawings
        .iter()
        .filter(|d| yard(d.layer))
        .flat_map(|d| lines(&d.kind));
    let mut inset = COURTYARD_MARGIN;
    let area = bounds(art.flat_map(|e| [e.0, e.1])).or_else(|| {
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
        s.wall(e, (base, top), Paint::Solid(bodies::EPOXY));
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
        let s = build(&b, 1000);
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
        let s = build(&gap(1.0), 100);
        assert_eq!(
            (s.tris.len(), s.notes),
            (0, vec!["Board outline is not closed"])
        );
        let s = build(&gap(0.005), 100);
        assert!(s.notes.is_empty() && s.masks[0].data.iter().all(|v| *v == BOARD));
        assert_eq!(build(&Board::default(), 100).notes, ["No board outline"]);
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
        let s = build(&b, 1000);
        let none = |b: &Board, s: &Scene| super::bodies(b, s, None).simple.is_empty();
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
        let s = build(&b, 1000);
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
        };
        let b = Board {
            outline: vec![poly(
                &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)],
                &[],
            )],
            footprints: BTreeMap::from([(FootprintId(1), f)]),
            ..Board::default()
        };
        let s = build(&b, 1000);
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
        let body = super::bodies(&b, &s, None).simple;
        let low = body
            .iter()
            .flat_map(|t| t.at)
            .map(|p| p[2])
            .fold(0.0, f32::min);
        assert_eq!(body.len(), 10);
        assert!((low + 1.8).abs() < 1e-5, "{low}");
    }
}
