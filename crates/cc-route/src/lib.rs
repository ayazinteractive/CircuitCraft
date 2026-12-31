//! Autorouter and interactive routing.
use cc_drc::{Drc, art, bare_hole, drilled};
use cc_geom::{cross, dist, dist_pt_seg, dist_seg_seg, in_ring, ops, place};
mod auto;
use auto::why;
mod escape;
mod improve;
pub mod interactive;
mod lengths;
mod pairs;
use cc_model::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
#[derive(Clone, Debug)]
pub enum RouteScope {
    All,
    Nets(Vec<NetName>),
}
#[derive(Clone, Debug)]
pub struct RouteRequest {
    pub scope: RouteScope,
    pub seed: u64,
    pub via_cost: u32,
    pub max_passes: u32,
    /// Only pads inside this ring are joined, with each other; empty for the whole board.
    pub area: Vec<Pt>,
    /// Vias may stand in the surface pads of their own net. They need filled and capped holes.
    pub via_in_pad: bool,
    /// Lays finished nets again where that takes fewer vias or less track; nothing else is routed.
    pub improve: bool,
    /// When nets stay open, takes up unlocked tracks of other nets and lays them again.
    pub rip: bool,
}
impl Default for RouteRequest {
    fn default() -> Self {
        RouteRequest {
            scope: RouteScope::All,
            seed: 1,
            via_cost: 10,
            max_passes: 20,
            area: Vec::new(),
            via_in_pad: false,
            improve: false,
            rip: false,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct RouteResult {
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    /// Copper that the result replaces.
    pub removed: (Vec<TrackId>, Vec<ViaId>),
    pub failed: Vec<(NetName, String)>,
    /// The pins behind `failed`; what could be routed of these nets is in `tracks` and `vias`.
    pub open: Vec<OpenPin>,
    /// What the user must know about pairs and lengths.
    pub messages: Vec<String>,
    /// How many pairs were laid as pairs.
    pairs: usize,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct OpenPin {
    pub net: NetName,
    /// Designator and pad, as in `U1.7`.
    pub pin: String,
    pub why: String,
}

/// Grid steps, finest first; large boards and many net classes take a coarser one.
const CELLS: [i64; 4] = [100_000, 125_000, 200_000, 250_000];
/// More runs in another order when only a few nets are left open.
const RETRIES: usize = 4;
const MAX_NODES: i64 = 8_000_000;
/// Limit on nodes times net classes, for memory; the coarsest grid may take three times as much.
const MAX_CELLS: i64 = 20_000_000;
/// Least material between two holes.
const HOLE_GAP: f64 = cc_drc::HOLE_GAP.0 as f64;
/// Largest obstacle margin (1 m); keeps hostile rule values inside the integer range.
const MAX_MARGIN: f64 = 1e9;
const DIRS: [(i64, i64); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Copper or board edge: tracks and vias keep the clearance.
    Copper,
    /// Drilled hole: vias keep the hole spacing, on every net.
    Hole,
    /// Tracks and vias may touch it but not enter.
    Keepout,
}
/// Obstacle or own copper: 1 point is a circle, 2 points a capsule, more a filled polygon; inflated by `r`.
#[derive(Clone)]
struct Shape {
    pts: Vec<Pt>,
    r: f64,
    layers: Vec<usize>,
    net: Option<NetName>,
    kind: Kind,
    /// Exact connection points; empty for obstacle shapes.
    anchors: Vec<Pt>,
    pad: bool,
    /// A pad that is to be joined to the others of its net.
    goal: bool,
}
impl Shape {
    fn edges(&self) -> impl Iterator<Item = (Pt, Pt)> + '_ {
        let n = self.pts.len();
        // Two points are one edge, not a ring of two.
        (0..if n == 2 { 1 } else { n }).map(move |i| (self.pts[i], self.pts[(i + 1) % n]))
    }
    fn dist_seg(&self, a: Pt, b: Pt) -> f64 {
        if self.pts.len() > 2 && in_ring(a, &self.pts) {
            return 0.0;
        }
        let d = self
            .edges()
            .map(|(c, d)| {
                if a == b {
                    dist_pt_seg(a, c, d)
                } else {
                    dist_seg_seg(a, b, c, d)
                }
            })
            .fold(f64::MAX, f64::min);
        (d - self.r).max(0.0)
    }
    fn touches(&self, o: &Shape) -> bool {
        self.layers.iter().any(|l| o.layers.contains(l))
            && (o.edges().any(|(a, b)| self.dist_seg(a, b) <= o.r)
                || self.edges().any(|(a, b)| o.dist_seg(a, b) <= self.r))
    }
}

fn bounds(s: &Shape) -> Option<(Pt, Pt)> {
    let first = *s.pts.first()?;
    Some(s.pts.iter().fold((first, first), |(lo, hi), p| {
        let lo = Pt {
            x: lo.x.min(p.x),
            y: lo.y.min(p.y),
        };
        (
            lo,
            Pt {
                x: hi.x.max(p.x),
                y: hi.y.max(p.y),
            },
        )
    }))
}
/// Same sampling as in `cc-drc`, so that both see the same arc.
fn flatten(seg: &Seg) -> Vec<Pt> {
    let (a, m, b) = match seg {
        Seg::Line { a, b } => return vec![*a, *b],
        Seg::Arc { a, mid, b } => (*a, *mid, *b),
    };
    let f = |p: Pt| ((p.x.0 - a.x.0) as f64, (p.y.0 - a.y.0) as f64);
    let ((mx, my), (bx, by)) = (f(m), f(b));
    let d = 2.0 * (mx * by - my * bx);
    if d == 0.0 {
        return vec![a, m, b];
    }
    let (m2, b2) = (mx * mx + my * my, bx * bx + by * by);
    let (cx, cy) = ((by * m2 - my * b2) / d, (mx * b2 - bx * m2) / d);
    let r = cx.hypot(cy);
    let tau = std::f64::consts::TAU;
    let a0 = (-cy).atan2(-cx);
    let mut sweep = ((by - cy).atan2(bx - cx) - a0).rem_euclid(tau);
    if d < 0.0 {
        sweep -= tau;
    }
    let step = (4000.0 / r.max(1.0)).sqrt().min(tau / 128.0);
    let n = (sweep.abs() / step).ceil().clamp(2.0, 4096.0) as usize;
    let mut out = vec![a];
    out.extend((1..n).map(|i| {
        let t = a0 + sweep * i as f64 / n as f64;
        a + Pt::new(
            (cx + r * t.cos()).round() as i64,
            (cy + r * t.sin()).round() as i64,
        )
    }));
    out.push(b);
    out
}

fn outline_edges(b: &Board) -> Vec<(Pt, Pt)> {
    let mut out = Vec::new();
    let ring = |r: &[Pt], out: &mut Vec<(Pt, Pt)>| {
        out.extend((0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])));
    };
    for d in board_edge(b) {
        match &d.kind {
            DrawingKind::Seg(s) => out.extend(flatten(s).windows(2).map(|w| (w[0], w[1]))),
            DrawingKind::Circle { c, r } => {
                let at = |x, y| *c + Pt::new(x, y);
                let (a, b) = (at(r.0, 0), at(-r.0, 0));
                for mid in [at(0, r.0), at(0, -r.0)] {
                    let half = flatten(&Seg::Arc { a, mid, b });
                    out.extend(half.windows(2).map(|w| (w[0], w[1])));
                }
            }
            DrawingKind::Poly(p) => {
                ring(&p.outer, &mut out);
                p.holes.iter().for_each(|h| ring(h, &mut out));
            }
            DrawingKind::Text { .. } => {}
        }
    }
    out
}

fn board_shapes(b: &Board, cu: &[LayerId]) -> Vec<Shape> {
    let all: Vec<usize> = (0..cu.len()).collect();
    let mut out = Vec::new();
    for f in b.footprints.values() {
        for pad in &f.footprint.pads {
            let bare = bare_hole(pad);
            let hole_only = pad.drill.as_ref().filter(|_| bare).map(|d| drilled(pad, d));
            let pad = hole_only.as_ref().unwrap_or(pad);
            let (hx, hy) = (pad.size.x.0 / 2, pad.size.y.0 / 2);
            let (local, r) = match &pad.shape {
                PadShape::Round | PadShape::Oval => {
                    let r = hx.min(hy);
                    (vec![Pt::new(r - hx, r - hy), Pt::new(hx - r, hy - r)], r)
                }
                PadShape::Polygon(p) if !p.is_empty() => (p.clone(), 0),
                _ => (
                    vec![
                        Pt::new(-hx, -hy),
                        Pt::new(hx, -hy),
                        Pt::new(hx, hy),
                        Pt::new(-hx, hy),
                    ],
                    0,
                ),
            };
            let world = |p| place(place(p, pad.at, pad.rot, false), f.at, f.rot, f.back);
            let layers: Vec<usize> = if pad.drill.is_some() {
                all.clone()
            } else {
                all.iter()
                    .filter(|&&i| {
                        let l = match cu[i] {
                            F_CU if f.back => B_CU,
                            B_CU if f.back => F_CU,
                            l => l,
                        };
                        pad.layers.contains(&l)
                    })
                    .copied()
                    .collect()
            };
            if let Some(d) = &pad.drill {
                let (hx, hy) = (d.size.x.0 / 2, d.size.y.0 / 2);
                let r = hx.min(hy);
                let ends = [Pt::new(r - hx, r - hy), Pt::new(hx - r, hy - r)];
                // The hole of a non-plated pad may be larger than its copper; tracks keep away from it too.
                let layers = if d.plated { vec![] } else { all.clone() };
                out.push(hole(ends.map(world).to_vec(), r as f64, layers));
            }
            if layers.is_empty() {
                continue;
            }
            let npth = pad.drill.as_ref().is_some_and(|d| !d.plated);
            out.push(Shape {
                pts: local.into_iter().map(world).collect(),
                r: r as f64,
                layers,
                net: f.nets.get(&pad.number).filter(|_| !bare).cloned(),
                kind: Kind::Copper,
                anchors: if npth {
                    vec![]
                } else {
                    vec![world(Pt::default())]
                },
                pad: !npth,
                goal: !npth,
            });
        }
    }
    for t in b.tracks.values() {
        let Some(l) = cu.iter().position(|l| *l == t.layer) else {
            continue;
        };
        out.extend(
            flatten(&t.seg)
                .windows(2)
                .map(|w| track_shape(w[0], w[1], l, t)),
        );
    }
    for v in b.vias.values() {
        out.extend(via_shapes(v, cu));
    }
    for z in b
        .zones
        .values()
        .filter(|z| z.keepout && z.outline.len() > 2)
    {
        out.push(Shape {
            pts: z.outline.clone(),
            r: 0.0,
            layers: all
                .iter()
                .filter(|&&i| z.layers.contains(&cu[i]))
                .copied()
                .collect(),
            net: None,
            kind: Kind::Keepout,
            anchors: vec![],
            pad: false,
            goal: false,
        });
    }
    for a in art(b) {
        let Some(l) = cu.iter().position(|l| *l == a.layer) else {
            continue;
        };
        let part = |pts: Vec<Pt>| Shape {
            pts,
            r: a.r,
            layers: vec![l],
            net: a.net.clone(),
            kind: Kind::Copper,
            anchors: vec![],
            pad: false,
            goal: false,
        };
        if a.closed || a.pts.len() == 1 {
            out.push(part(a.pts));
        } else {
            out.extend(a.pts.windows(2).map(|w| part(w.to_vec())));
        }
    }
    out.extend(outline_edges(b).into_iter().map(|(a, b)| Shape {
        pts: vec![a, b],
        r: 0.0,
        layers: all.clone(),
        net: None,
        kind: Kind::Copper,
        anchors: vec![],
        pad: false,
        goal: false,
    }));
    out
}
fn hole(pts: Vec<Pt>, r: f64, layers: Vec<usize>) -> Shape {
    Shape {
        pts,
        r,
        layers,
        net: None,
        kind: Kind::Hole,
        anchors: vec![],
        pad: false,
        goal: false,
    }
}
fn track_shape(a: Pt, b: Pt, layer: usize, t: &Track) -> Shape {
    Shape {
        pts: vec![a, b],
        r: t.width.0 as f64 / 2.0,
        layers: vec![layer],
        net: t.net.clone(),
        kind: Kind::Copper,
        anchors: vec![a, b],
        pad: false,
        goal: false,
    }
}
/// Copper and hole of the via.
fn via_shapes(v: &Via, cu: &[LayerId]) -> [Shape; 2] {
    let span = v.from.min(v.to)..=v.from.max(v.to);
    let copper = Shape {
        pts: vec![v.at],
        r: v.size.0 as f64 / 2.0,
        layers: (0..cu.len()).filter(|&i| span.contains(&cu[i])).collect(),
        net: v.net.clone(),
        kind: Kind::Copper,
        anchors: vec![v.at],
        pad: false,
        goal: false,
    };
    [copper, hole(vec![v.at], v.drill.0 as f64 / 2.0, vec![])]
}

/// Poured copper of a net on one layer. It joins the copper it touches, but it is no obstacle: it is poured
/// again after routing and then pulls back from the new tracks.
#[derive(Clone)]
struct Fill {
    net: NetName,
    layer: usize,
    poly: Poly,
}
impl Fill {
    fn rings(&self) -> impl Iterator<Item = &Vec<Pt>> {
        std::iter::once(&self.poly.outer).chain(&self.poly.holes)
    }
    /// Calls `f` with every node inside the fill.
    fn nodes(&self, g: &Grid, f: &mut dyn FnMut(usize)) {
        let mut hits: Vec<Vec<f64>> = vec![Vec::new(); g.h as usize];
        for ring in self.rings() {
            for (i, a) in ring.iter().enumerate() {
                let b = ring[(i + 1) % ring.len()];
                let (a, b) = if a.y < b.y { (*a, b) } else { (b, *a) };
                for row in g.rows(a.y, b.y, 0.0) {
                    let y = g.min.y + Nm(row * g.cell);
                    if a.y <= y && y < b.y {
                        let t = (y - a.y).0 as f64 / (b.y - a.y).0 as f64;
                        hits[row as usize].push(a.x.0 as f64 + t * (b.x - a.x).0 as f64);
                    }
                }
            }
        }
        for (row, xs) in hits.iter_mut().enumerate() {
            xs.sort_by(f64::total_cmp);
            for w in xs.as_chunks::<2>().0 {
                let col = |x: f64| (x - g.min.x.0 as f64) / g.cell as f64;
                let (from, to) = (col(w[0]).ceil().max(0.0) as i64, col(w[1]).floor() as i64);
                (from..=to.min(g.w - 1)).for_each(|x| f(row * g.w as usize + x as usize));
            }
        }
    }
    fn touches(&self, s: &Shape) -> bool {
        let covers =
            |p| in_ring(p, &self.poly.outer) && !self.poly.holes.iter().any(|h| in_ring(p, h));
        // Edges far from the shape are skipped: a pour has thousands.
        let Some((lo, hi)) = bounds(s) else {
            return false;
        };
        let r = Nm(s.r.ceil() as i64);
        let far = |a: Pt, b: Pt| {
            a.x.max(b.x) < lo.x - r
                || a.x.min(b.x) > hi.x + r
                || a.y.max(b.y) < lo.y - r
                || a.y.min(b.y) > hi.y + r
        };
        s.layers.contains(&self.layer)
            && (s.pts.iter().any(|p| covers(*p))
                || self.rings().any(|ring| {
                    (0..ring.len())
                        .map(|i| (ring[i], ring[(i + 1) % ring.len()]))
                        .any(|(a, b)| !far(a, b) && s.dist_seg(a, b) <= 0.0)
                }))
    }
}
fn fills(b: &Board, cu: &[LayerId], drc: &Drc) -> Vec<Fill> {
    let zones = (b.zones.values()).filter(|z| !z.keepout && z.filled_at.is_some());
    let mut out = Vec::new();
    let mut shapes: Option<Vec<Shape>> = None;
    for z in zones {
        let Some(net) = &z.net else { continue };
        for l in &z.layers {
            let Some(layer) = cu.iter().position(|c| c == l) else {
                continue;
            };
            let polys = z.fill.get(l).filter(|p| !p.is_empty()).cloned();
            // A plane that no copper of its net reaches is poured empty. It fills up with the first via.
            let polys = polys.unwrap_or_else(|| {
                let shapes = shapes.get_or_insert_with(|| board_shapes(b, cu));
                to_be_poured(b, z, *l, layer, shapes, drc)
            });
            out.extend(polys.into_iter().map(|poly| Fill {
                net: net.clone(),
                layer,
                poly,
            }));
        }
    }
    out
}
/// About what the zone will pour on the layer once its net gets there.
fn to_be_poured(
    b: &Board,
    z: &Zone,
    id: LayerId,
    layer: usize,
    shapes: &[Shape],
    drc: &Drc,
) -> Vec<Poly> {
    let bare = |outer: Vec<Pt>| Poly {
        outer,
        holes: vec![],
    };
    let first = |o: &&Zone| {
        o.layers.contains(&id) && (o.keepout || (o.net != z.net && o.priority >= z.priority))
    };
    let others = b.zones.values().filter(first);
    let mut cut: Vec<Poly> = others.map(|o| bare(o.outline.clone())).collect();
    let foreign = |s: &&Shape| {
        s.layers.contains(&layer) && (s.net.is_none() || s.net != z.net) && s.kind != Kind::Keepout
    };
    cut.extend(shapes.iter().filter(foreign).filter_map(|s| {
        let (lo, hi) = bounds(s)?;
        let need = drc.need(z.net.as_ref(), s.net.as_ref(), lo).0 as f64;
        let r = Nm((s.r + need + 10_000.0) as i64);
        let at = |x, y| Pt { x, y };
        Some(bare(vec![
            at(lo.x - r, lo.y - r),
            at(hi.x + r, lo.y - r),
            at(hi.x + r, hi.y + r),
            at(lo.x - r, hi.y + r),
        ]))
    }));
    ops::difference(&[bare(z.outline.clone())], &cut)
}
/// Takes new copper of other nets out of the fills, a little more than pouring again will.
fn cut_fills(fills: &mut Vec<Fill>, new: &[Shape], drc: &Drc) {
    let mut out = Vec::new();
    for f in fills.drain(..) {
        let cut: Vec<Poly> = new
            .iter()
            .filter(|s| s.layers.contains(&f.layer) && s.net.as_ref() != Some(&f.net))
            .filter_map(|s| {
                let (a, b) = (*s.pts.first()?, *s.pts.last()?);
                let (clear, areas) = drc.needs(Some(&f.net), s.net.as_ref());
                let clear = areas.iter().map(|a| a.1).fold(clear, Nm::max);
                let r = s.r + clear.0 as f64 + 10_000.0;
                let (dx, dy) = ((b.x - a.x).0 as f64, (b.y - a.y).0 as f64);
                let len = dx.hypot(dy);
                let (ux, uy) = if len > 0.0 {
                    (dx / len * r, dy / len * r)
                } else {
                    (r, 0.0)
                };
                let at = |p: Pt, on: f64, side: f64| {
                    let (x, y) = (ux * on - uy * side, uy * on + ux * side);
                    p + Pt::new(x.round() as i64, y.round() as i64)
                };
                Some(Poly {
                    outer: vec![
                        at(a, -1., -1.),
                        at(b, 1., -1.),
                        at(b, 1., 1.),
                        at(a, -1., 1.),
                    ],
                    holes: vec![],
                })
            })
            .collect();
        if cut.is_empty() {
            out.push(f);
            continue;
        }
        let left = ops::difference(std::slice::from_ref(&f.poly), &cut);
        out.extend(left.into_iter().map(|poly| Fill {
            poly,
            net: f.net.clone(),
            layer: f.layer,
        }));
    }
    *fills = out;
}
/// The net's own shapes and its fills (by index); `group` tells for the shapes, then the fills, which belong together.
fn groups<'a>(
    shapes: &'a [Shape],
    fills: &[Fill],
    net: &NetName,
) -> (Vec<&'a Shape>, Vec<usize>, Vec<usize>) {
    let own: Vec<&Shape> = shapes
        .iter()
        .filter(|s| s.net.as_ref() == Some(net))
        .collect();
    let on: Vec<usize> = (0..fills.len()).filter(|i| fills[*i].net == *net).collect();
    let mut group: Vec<usize> = (0..own.len() + on.len()).collect();
    let mut join = |i: usize, j: usize| {
        let (a, b) = (group[i], group[j]);
        if a != b {
            group.iter_mut().filter(|x| **x == a).for_each(|x| *x = b);
        }
    };
    let boxes: Vec<_> = own.iter().map(|s| bounds(s)).collect();
    let apart = |i: usize, j: usize| {
        let (Some((a, b)), Some((c, d))) = (boxes[i], boxes[j]) else {
            return true;
        };
        let r = Nm((own[i].r + own[j].r).ceil() as i64);
        a.x > d.x + r || c.x > b.x + r || a.y > d.y + r || c.y > b.y + r
    };
    for i in 0..own.len() {
        for j in 0..i {
            if !apart(i, j) && own[i].touches(own[j]) {
                join(i, j);
            }
        }
    }
    for (k, f) in on.iter().enumerate() {
        (0..own.len())
            .filter(|i| fills[*f].touches(own[*i]))
            .for_each(|i| join(i, own.len() + k));
    }
    (own, group, on)
}
fn pad_groups(own: &[&Shape], group: &[usize]) -> BTreeSet<usize> {
    let pads = own.iter().zip(group).filter(|x| x.0.goal);
    pads.map(|x| *x.1).collect()
}

struct Grid {
    cell: i64,
    /// Half of a diagonal step: margin for the worst point between two nodes.
    half_diag: f64,
    min: Pt,
    w: i64,
    h: i64,
    cu: Vec<LayerId>,
    inside: Vec<bool>,
    /// Per node, the index in `places` of the rule areas around it.
    ctx: Vec<usize>,
    /// One sample point for each combination of rule areas that a node and its neighbours lie in.
    places: Vec<Vec<Pt>>,
}
impl Grid {
    fn new(
        p: &Project,
        b: &Board,
        cu: Vec<LayerId>,
        cell: i64,
        cancel: &Cancel,
    ) -> Result<Grid, String> {
        let edges = outline_edges(b);
        let xs = || edges.iter().map(|e| e.0.x.0);
        let ys = || edges.iter().map(|e| e.0.y.0);
        let (Some(x0), Some(x1), Some(y0), Some(y1)) =
            (xs().min(), xs().max(), ys().min(), ys().max())
        else {
            return Err("the board has no outline; draw one or run board.outline first".into());
        };
        if cu.is_empty() {
            return Err("board has no copper layer".into());
        }
        // The nodes line up with as many pads as possible.
        let phase = |v0: i64, of: fn(Pt) -> Nm| {
            let mut count: BTreeMap<i64, usize> = BTreeMap::new();
            for f in b.footprints.values() {
                for pad in &f.footprint.pads {
                    let at = of(place(pad.at, f.at, f.rot, f.back)).0;
                    *count
                        .entry(at.saturating_sub(v0).rem_euclid(cell))
                        .or_default() += 1;
                }
            }
            let most = count.into_iter().max_by_key(|e| (e.1, Reverse(e.0)));
            v0 + most
                .map_or(0, |e| e.0)
                .min(x1.saturating_sub(x0).min(y1.saturating_sub(y0)))
        };
        let (x0, y0) = (phase(x0, |p| p.x), phase(y0, |p| p.y));
        let (w, h) = (
            x1.saturating_sub(x0) / cell + 1,
            y1.saturating_sub(y0) / cell + 1,
        );
        if w.saturating_mul(h).saturating_mul(cu.len() as i64) > MAX_NODES {
            return Err("board is too large for the routing grid".into());
        }
        let n = (w * h) as usize;
        let mut g = Grid {
            cell,
            half_diag: (cell as f64 * std::f64::consts::FRAC_1_SQRT_2).ceil(),
            min: Pt::new(x0, y0),
            w,
            h,
            cu,
            inside: Vec::with_capacity(n),
            ctx: vec![0; n],
            places: vec![vec![Pt::new(x0, y0)]],
        };
        let areas: Vec<&[Pt]> = p
            .rules
            .values()
            .filter_map(|r| match &r.scope {
                Scope::Area(ring) => Some(&ring[..]),
                _ => None,
            })
            .collect();
        let mut ids: BTreeMap<Vec<bool>, usize> = BTreeMap::new();
        let mut samples: Vec<Pt> = Vec::new();
        let mut region = vec![0; n];
        for y in 0..h {
            if cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            let row = g.pt((y * w) as usize).y;
            let hit: Vec<_> = edges
                .iter()
                .filter(|(a, b)| (a.y > row) != (b.y > row))
                .collect();
            for x in 0..w {
                let i = (y * w + x) as usize;
                let p = g.pt(i);
                let left = |e: &&&(Pt, Pt)| (cross(e.0, e.1, p) > 0) == (e.1.y > e.0.y);
                g.inside.push(hit.iter().filter(left).count() % 2 == 1);
                if !areas.is_empty() {
                    let key: Vec<bool> = areas.iter().map(|a| in_ring(p, a)).collect();
                    region[i] = *ids.entry(key).or_insert_with(|| {
                        samples.push(p);
                        samples.len() - 1
                    });
                }
            }
        }
        if samples.len() > 1 {
            g.places.clear();
            let mut sets: BTreeMap<BTreeSet<usize>, usize> = BTreeMap::new();
            for i in 0..n {
                let (x, y) = (i as i64 % w, i as i64 / w);
                let set: BTreeSet<usize> = (y - 1..=y + 1)
                    .flat_map(|v| (x - 1..=x + 1).map(move |u| (u, v)))
                    .filter(|&(u, v)| u >= 0 && v >= 0 && u < w && v < h)
                    .map(|(u, v)| region[(v * w + u) as usize])
                    .collect();
                g.ctx[i] = *sets.entry(set).or_insert_with_key(|set| {
                    g.places.push(set.iter().map(|r| samples[*r]).collect());
                    g.places.len() - 1
                });
            }
        } else if let Some(p) = samples.first() {
            g.places = vec![vec![*p]];
        }
        Ok(g)
    }
    fn plane(&self) -> usize {
        self.inside.len()
    }
    fn pt(&self, node: usize) -> Pt {
        let i = (node % (self.w * self.h) as usize) as i64;
        self.min + Pt::new(i % self.w * self.cell, i / self.w * self.cell)
    }
    /// Node next to the point, on the first layer.
    fn near(&self, x: i64, y: i64) -> usize {
        let i = |v: i64, o: i64, n: i64| (v.saturating_sub(o) / self.cell).clamp(0, n - 1);
        (i(y, self.min.y.0, self.h) * self.w + i(x, self.min.x.0, self.w)) as usize
    }
    /// Lines of nodes between two places, grown by `m`.
    fn span(&self, (a, b): (Nm, Nm), o: Nm, n: i64, m: f64) -> std::ops::RangeInclusive<i64> {
        let m = m.clamp(0.0, MAX_MARGIN) as i64 + self.cell;
        (a.0.saturating_sub(m).saturating_sub(o.0) / self.cell).max(0)
            ..=(b.0.saturating_add(m).saturating_sub(o.0) / self.cell).min(n - 1)
    }
    fn rows(&self, a: Nm, b: Nm, m: f64) -> std::ops::RangeInclusive<i64> {
        self.span((a, b), self.min.y, self.h, m)
    }
    fn cols(&self, a: Nm, b: Nm, m: f64) -> std::ops::RangeInclusive<i64> {
        self.span((a, b), self.min.x, self.w, m)
    }
    /// Nodes of one layer in the box, grown by `m`.
    fn window(&self, lo: Pt, hi: Pt, m: f64) -> impl Iterator<Item = usize> + use<> {
        let (w, cols) = (self.w, self.cols(lo.x, hi.x, m));
        self.rows(lo.y, hi.y, m)
            .flat_map(move |y| cols.clone().map(move |x| (y * w + x) as usize))
    }
}

/// Track width at a place: the preferred width, inside the allowed range.
fn width(l: &Limits) -> Nm {
    l.width
        .map_or(Nm(250_000), |(min, w, max)| w.min(max).max(min))
        .max(Nm(1))
}

/// Least width at a place, for the way out of fine-pitch pads.
fn neck(l: &Limits) -> Nm {
    l.width.map_or(width(l), |(min, ..)| min).max(Nm(1))
}

/// Rules of one net; each list has one entry per `Grid::places`, for the strictest of its areas.
#[derive(Default)]
struct NetRules {
    half: Vec<f64>,
    /// Half of the least width.
    neck: Vec<f64>,
    /// Size and drill.
    via: Vec<(Nm, Nm)>,
}
impl NetRules {
    fn new(g: &Grid, drc: &Drc, net: Option<&NetName>) -> Self {
        let (mut half, mut neck_half, mut via) = (Vec::new(), Vec::new(), Vec::new());
        for place in &g.places {
            let (mut w, mut size, mut drill, mut ring) = (Nm(1), Nm(1), Nm(1), Nm(0));
            let mut least = Nm(1);
            for &p in place {
                let l = drc.limits_for(net, g.cu[0], p);
                let v = l.via.unwrap_or((Nm(800_000), Nm(400_000)));
                (w, size, drill) = (w.max(width(&l)), size.max(v.0), drill.max(v.1));
                least = least.max(neck(&l));
                ring = ring.max(l.annular.unwrap_or_default());
            }
            half.push(w.0 as f64 / 2.0);
            neck_half.push(least.0 as f64 / 2.0);
            via.push((size.max(drill + ring + ring), drill));
        }
        NetRules {
            half,
            neck: neck_half,
            via,
        }
    }
    fn strictest(mut self, o: Self) -> Self {
        let max = |a: &mut Vec<f64>, b: Vec<f64>| {
            a.iter_mut().zip(b).for_each(|(a, b)| *a = a.max(b));
        };
        max(&mut self.half, o.half);
        max(&mut self.neck, o.neck);
        for (a, b) in self.via.iter_mut().zip(o.via) {
            *a = (a.0.max(b.0), a.1.max(b.1));
        }
        self
    }
}

/// Track being laid on one layer; it is split where the design rules change.
struct Line<'a> {
    net: &'a NetName,
    layer: LayerId,
    pts: Vec<Pt>,
    limits: Limits,
    /// Laid with the least width.
    neck: bool,
}
impl Line<'_> {
    fn push(&mut self, p: Pt, neck: bool, drc: &Drc, out: &mut Vec<Track>) {
        if let Some(&last) = self.pts.last().filter(|q| **q != p) {
            let mid = Pt::new((last.x + p.x).0 / 2, (last.y + p.y).0 / 2);
            let limits = drc.limits_for(Some(self.net), self.layer, mid);
            if limits != self.limits || neck != self.neck {
                self.flush(out);
                self.pts.push(last);
                (self.limits, self.neck) = (limits, neck);
            }
        }
        push_line(&mut self.pts, p);
    }
    fn flush(&mut self, out: &mut Vec<Track>) {
        let wide = if self.neck { neck } else { width };
        out.extend(self.pts.windows(2).map(|w| Track {
            net: Some(self.net.clone()),
            layer: self.layer,
            width: wide(&self.limits),
            seg: Seg::Line { a: w[0], b: w[1] },
            locked: false,
        }));
        self.pts.clear();
    }
}
/// Adds the point; merges segments that go in the same direction.
fn push_line(line: &mut Vec<Pt>, p: Pt) {
    if line.last() == Some(&p) {
        return;
    }
    if let [.., a, b] = line[..]
        && cc_geom::strictly_inside(b, a, p)
    {
        line.pop();
    }
    line.push(p);
}

/// One attempt: the copper, and the reason for each pad that stayed open.
type Outcome<'a> = (
    BTreeMap<&'a NetName, auto::Wire>,
    BTreeMap<(NetName, Pt), String>,
);

/// Copper layers of the board, from the front to the back.
fn copper_layers(b: &Board) -> Vec<LayerId> {
    let cu = b.layers.iter().filter(|l| l.kind == LayerKind::Copper);
    let all: BTreeSet<LayerId> = cu.map(|l| l.id).filter(|l| *l <= B_CU).collect();
    all.into_iter().collect()
}
/// Connections that are open when `new` joins the board without `gone`; the pours make way for the new copper.
fn count_open(
    p: &Project,
    gone: &(Vec<TrackId>, Vec<ViaId>),
    new: (&[Track], &[Via]),
    c: &Cancel,
) -> usize {
    let Some(mut b) = p.board.clone() else {
        return 0;
    };
    let cu = copper_layers(&b);
    gone.0.iter().for_each(|id| drop(b.tracks.remove(id)));
    gone.1.iter().for_each(|id| drop(b.vias.remove(id)));
    let mut poured = fills(&b, &cu, &Drc::new(p));
    let only = Board {
        layers: b.layers.clone(),
        tracks: (0..).map(TrackId).zip(new.0.iter().cloned()).collect(),
        vias: (0..).map(ViaId).zip(new.1.iter().cloned()).collect(),
        ..Default::default()
    };
    let new = board_shapes(&only, &cu);
    cut_fills(&mut poured, &new, &Drc::new(p));
    let mut all = board_shapes(&b, &cu);
    all.extend(new);
    let nets: BTreeSet<&NetName> = b
        .footprints
        .values()
        .flat_map(|f| f.nets.values())
        .collect();
    let open = |n: &&NetName| {
        if c.is_cancelled() {
            return 0;
        }
        let (own, group, _) = groups(&all, &poured, n);
        pad_groups(&own, &group).len().saturating_sub(1)
    };
    nets.iter().map(open).sum()
}

/// The first of the grids that the board and its net classes fit on.
fn pick_grid(
    p: &Project,
    b: &Board,
    cu: &[LayerId],
    cells: &[i64],
    drc: &Drc,
    nets: &[&NetName],
    c: &Cancel,
) -> Result<Grid, String> {
    if nets.len() >= usize::from(u16::MAX) {
        return Err("the board has too many nets to route at once".into());
    }
    let mut grid = Err(String::new());
    for cell in cells {
        grid = Grid::new(p, b, cu.to_vec(), *cell, c);
        let maps = |g: &Grid| g.plane() * cu.len() * auto::count_classes(p, drc, g, nets);
        let size = grid.as_ref().map_or(0, |g| maps(g) as i64);
        if c.is_cancelled() || (grid.is_ok() && size <= MAX_CELLS) {
            break;
        }
        if size > 3 * MAX_CELLS {
            grid = Err("board is too large for a routing grid with this many net classes".into());
        }
    }
    grid
}

/// Routes, with pairs and lengths as asked for.
fn finish(p: &Project, r: &RouteRequest, progress: &mut dyn FnMut(f32), c: &Cancel) -> RouteResult {
    let mut res = attempt(p, r, &Plan::default(), &mut |v| progress(v * 0.9), c);
    if res.pairs > 0 && !res.open.is_empty() && !c.is_cancelled() {
        res = around_pairs(p, r, res, c);
    }
    if !c.is_cancelled() {
        lengths::tune_all(p, &mut res, c);
    }
    res
}
/// The nets that the request asks for.
fn scope<'a>(p: &'a Project, r: &'a RouteRequest) -> impl Iterator<Item = &'a NetName> {
    let all = p.board.iter().flat_map(|b| b.footprints.values());
    all.flat_map(|f| f.nets.values())
        .filter(|n| match &r.scope {
            RouteScope::All => true,
            RouteScope::Nets(want) => want.contains(n),
        })
}
/// How one attempt treats the differential pairs.
#[derive(Default)]
struct Plan {
    /// Copper that the pairs leave room for. It is not laid.
    avoid: interactive::Edit,
    /// Why no pair is laid as a pair.
    apart: Option<String>,
}

pub fn autoroute(
    p: &Project,
    r: &RouteRequest,
    progress: &mut dyn FnMut(f32),
    c: &Cancel,
) -> RouteResult {
    // A teardrop goes with its track, so it joins nothing: the caller makes them again.
    let teardrop = |z: &Zone| z.priority >= cc_drc::TEARDROP;
    let mut bare = None;
    if p.board.iter().any(|b| b.zones.values().any(teardrop)) {
        let mut q = p.clone();
        let zones = q.board.iter_mut().map(|b| &mut b.zones);
        zones.for_each(|all| all.retain(|_, z| !teardrop(z)));
        bare = Some(q);
    }
    let p = bare.as_ref().unwrap_or(p);
    if r.improve {
        return improve::improve(p, r, progress, c);
    }
    let mut res = finish(p, r, progress, c);
    if r.rip && !res.open.is_empty() && !c.is_cancelled() {
        res = improve::again(p, r, res, c);
    }
    if c.is_cancelled() {
        res.tracks.clear();
        res.vias.clear();
        res.removed = Default::default();
        if res.failed.is_empty() {
            let nets: BTreeSet<&NetName> = scope(p, r).collect();
            let nets = nets.into_iter().map(|n| (n.clone(), "cancelled".into()));
            res.failed.extend(nets);
        }
    }
    progress(1.0);
    res
}
/// The pairs were laid first and may block other nets. Lays them again beside the ways that those nets need, and as
/// single tracks if that does not help.
fn around_pairs(p: &Project, r: &RouteRequest, first: RouteResult, c: &Cancel) -> RouteResult {
    let run = |plan: &Plan| attempt(p, r, plan, &mut |_| {}, c);
    let apart = "as a pair they would leave other nets open".to_string();
    let plain = run(&Plan {
        apart: Some(apart),
        ..Default::default()
    });
    let mut best = first;
    if c.is_cancelled() || plain.open.len() >= best.open.len() {
        return best;
    }
    let mut nets: BTreeSet<NetName> = best.open.iter().map(|o| o.net.clone()).collect();
    for _ in 0..3 {
        let on = |n: &Option<NetName>| n.as_ref().is_some_and(|n| nets.contains(n));
        let avoid = interactive::Edit {
            tracks: plain
                .tracks
                .iter()
                .filter(|t| on(&t.net))
                .cloned()
                .collect(),
            vias: plain.vias.iter().filter(|v| on(&v.net)).cloned().collect(),
            ..Default::default()
        };
        let next = run(&Plan {
            avoid,
            ..Default::default()
        });
        if c.is_cancelled() {
            return next;
        }
        nets.extend(next.open.iter().map(|o| o.net.clone()));
        if next.open.len() < best.open.len() {
            best = next;
        }
        if best.open.len() <= plain.open.len() {
            return best;
        }
    }
    plain
}
fn attempt(
    p: &Project,
    r: &RouteRequest,
    plan: &Plan,
    progress: &mut dyn FnMut(f32),
    c: &Cancel,
) -> RouteResult {
    let mut res = RouteResult::default();
    let mut pins: BTreeMap<NetName, Vec<Pt>> = BTreeMap::new();
    let mut names: BTreeMap<Pt, String> = BTreeMap::new();
    for f in p.board.iter().flat_map(|b| b.footprints.values()) {
        for pad in &f.footprint.pads {
            let at = place(pad.at, f.at, f.rot, f.back);
            if !r.area.is_empty() && !in_ring(at, &r.area) {
                continue;
            }
            names
                .entry(at)
                .or_insert_with(|| format!("{}.{}", f.designator, pad.number));
            if let Some(n) = f.nets.get(&pad.number) {
                pins.entry(n.clone()).or_default().push(at);
            }
        }
    }
    if let RouteScope::Nets(want) = &r.scope {
        for n in want.iter().collect::<BTreeSet<_>>() {
            if !pins.contains_key(n) {
                res.failed.push((
                    n.clone(),
                    "no pad on the board is connected to this net".into(),
                ));
            }
        }
        pins.retain(|n, _| want.contains(n));
    }
    pins.retain(|_, v| v.len() > 1);
    let Some(board) = &p.board else {
        return res;
    };
    let cu = copper_layers(board);
    let mut poured = fills(board, &cu, &Drc::new(p));
    let mut with_pairs = p.clone();
    for (a, b) in pairs::find(p, &pins) {
        let count = |n: &NetName| {
            let all = board.footprints.values().flat_map(|f| {
                let on = f.footprint.pads.iter();
                on.filter(|p| f.nets.get(&p.number) == Some(n))
            });
            (pins.get(n).map_or(0, Vec::len), all.count())
        };
        let shapes = board_shapes(board, &cu);
        if [&a, &b]
            .iter()
            .all(|n| why::islands(&shapes, &poured, n).is_empty())
        {
            continue;
        }
        let laid = match &plan.apart {
            Some(why) => Err(why.clone()),
            _ if [&a, &b].iter().any(|n| count(n).0 != count(n).1) => {
                Err("only one of them, or a part of them, is to be routed".into())
            }
            _ => {
                let (nets, avoid) = ((&a, &b), &plan.avoid);
                let whole = pairs::lay(&mut with_pairs, nets, &cu, avoid, c);
                whole.or_else(|why| {
                    let has = |t: &Track| t.net.as_ref().is_some_and(|n| *n == a || *n == b);
                    if board.tracks.values().any(has) || c.is_cancelled() {
                        return Err(why);
                    }
                    match pairs::loose(&mut with_pairs, nets, &cu, avoid, c) {
                        Ok((tracks, vias, note)) => {
                            res.messages.push(note);
                            Ok((tracks, vias))
                        }
                        Err(more) => {
                            let fits = pairs::widest(&with_pairs, nets, &cu, c);
                            let fits = fits.map(|f| format!("; {f}")).unwrap_or_default();
                            Err(format!(
                                "{why}; with single tracks at the ends: {more}{fits}"
                            ))
                        }
                    }
                })
            }
        };
        match laid {
            Ok((tracks, vias)) => {
                res.pairs += 1;
                res.tracks.extend(tracks);
                res.vias.extend(vias);
            }
            Err(why) => {
                let (a, b) = (&a.0, &b.0);
                let m = format!("{a} and {b} are routed as separate tracks, not as a pair: {why}");
                res.messages.push(m);
            }
        }
    }
    let p = &with_pairs;
    let Some(board) = &p.board else {
        return res;
    };
    let drc = Drc::new(p);
    let mut base = board_shapes(board, &cu);
    if !r.area.is_empty() {
        for s in &mut base {
            s.goal &= s.anchors.iter().any(|a| in_ring(*a, &r.area));
        }
    }
    if !res.tracks.is_empty() {
        let at = |t: &Track| cu.iter().position(|l| *l == t.layer);
        let one = |t: &Track| Some((flatten(&t.seg), at(t)?));
        let new = res.tracks.iter().filter_map(|t| Some((one(t)?, t)));
        let mut new: Vec<Shape> = new
            .map(|((s, l), t)| track_shape(s[0], s[1], l, t))
            .collect();
        new.extend(res.vias.iter().flat_map(|v| via_shapes(v, &cu)));
        cut_fills(&mut poured, &new, &drc);
    }
    // Nets with a pour last, short nets first; the seed shifts the order a little.
    let order_by = |seed: u64| {
        let mut order: Vec<&NetName> = pins.keys().collect();
        order.sort_by_cached_key(|n| {
            let len = pins[*n].iter().map(|q| dist(pins[*n][0], *q) as u64).max();
            let mix = n.0.bytes().fold(seed ^ 0xcbf2_9ce4_8422_2325, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
            });
            let len = len.map(|l| l / 100 * (100 + mix % 30));
            (poured.iter().any(|f| f.net == **n), len, mix)
        });
        order
    };

    // Without fine-pitch parts a coarse grid is as good and much quicker; the fine one is there for what it misses.
    let mut fine = CELLS.to_vec();
    if let Some(cell) = escape::cell(board) {
        fine.insert(0, cell);
    }
    let mut tries: Vec<(&[i64], u64)> = if auto::fine_pads(p, &|_, _| auto::FINE_PITCH).is_empty() {
        vec![(&CELLS[2..], r.seed), (&CELLS, r.seed)]
    } else {
        vec![(&fine, r.seed)]
    };
    let planned = tries.len();
    let mut best: Option<((usize, usize), Outcome)> = None;
    let mut last = (0, r.seed);
    let (mut k, mut told) = (0, 0.0);
    while let Some(&(cells, seed)) = tries.get(k) {
        let order = order_by(seed);
        let g = match pick_grid(p, board, &cu, cells, &drc, &order, c) {
            Ok(g) => g,
            Err(e) => {
                for (net, at) in pins {
                    let pin = |p: &Pt| names.get(p).cloned();
                    res.open
                        .extend(at.iter().filter_map(pin).map(|pin| OpenPin {
                            net: net.clone(),
                            pin,
                            why: e.clone(),
                        }));
                    res.failed.push((net, e.clone()));
                }
                res.tracks.clear();
                res.vias.clear();
                return res;
            }
        };
        if (g.cell, seed) == last {
            break;
        }
        last = (g.cell, seed);
        k += 1;
        let mut router = auto::Router::new(
            p,
            &g,
            &drc,
            (&base, &poured),
            &order,
            (r.via_cost.max(1), r.via_in_pad),
            c,
        );
        let share = if k <= planned {
            0.9 / planned as f32
        } else {
            (1.0 - told) / 2.0
        };
        router.run(r.max_passes.max(1), &mut |v| progress(told + v * share));
        told += share;
        let clean = router.nets.iter().all(auto::Net::whole) || c.is_cancelled();
        let score = router.score();
        if k == tries.len() && k < planned + RETRIES && router.close() {
            tries.push((cells, seed.wrapping_add(1)));
        }
        if best.as_ref().is_none_or(|b| score < b.0) {
            let why = router.explain(&names);
            let done = (router.nets.into_iter()).filter_map(|n| Some((n.name, n.wire?)));
            best = Some((score, (done.collect(), why)));
        }
        if clean {
            break;
        }
    }
    let Some((_, (mut done, mut why))) = best else {
        return res;
    };

    // DRC has the last word. Every finding is about one or two items, so dropping one net of each new finding is enough.
    let mut trial = p.clone();
    let (mut tracks, mut vias) = (BTreeMap::new(), BTreeMap::new());
    if let Some(b) = &mut trial.board {
        // The engine pours again after routing: the old fills do not count.
        b.zones.values_mut().for_each(|z| z.filled_at = None);
        let (mut free_track, mut free_via) = (0.., 0..);
        let branches = done
            .iter()
            .flat_map(|(n, w)| w.branches.iter().enumerate().map(|b| (*n, b)));
        for (n, (branch, copper)) in branches {
            for (k, t) in copper.tracks.iter().enumerate() {
                let id = free_track.find(|i| !b.tracks.contains_key(&TrackId(*i)));
                let id = TrackId(id.unwrap_or_default());
                b.tracks.insert(id, t.clone());
                tracks.insert(id, (n, branch, k));
            }
            for v in &copper.vias {
                let id = free_via.find(|i| !b.vias.contains_key(&ViaId(*i)));
                let id = ViaId(id.unwrap_or_default());
                b.vias.insert(id, v.clone());
                vias.insert(id, (n, branch));
            }
        }
    }
    let mut found = match c.is_cancelled() {
        true => Vec::new(),
        false => Drc::new(&trial).check(c),
    };
    // The search checks the short ends on the pads against fixed copper only: two wide ends side by side can meet.
    for _ in 0..3 {
        let mut narrowed = false;
        for f in found.iter().filter(|f| f.code == "clearance") {
            let Some(b) = &mut trial.board else { break };
            let slim = f.subjects.iter().filter_map(|i| {
                let Item::Track(id) = i else { return None };
                let (n, branch, k) = *tracks.get(id)?;
                let t = b.tracks.get(id)?;
                let Seg::Line { a, b } = t.seg else {
                    return None;
                };
                let mid = Pt::new((a.x + b.x).0 / 2, (a.y + b.y).0 / 2);
                let least = neck(&drc.limits_for(Some(n), t.layer, mid));
                (least < t.width).then_some((dist(a, b) as i64, *id, (n, branch, k), least))
            });
            let Some((_, id, (n, branch, k), least)) = slim.min() else {
                continue;
            };
            let copy = done.get_mut(n).and_then(|w| w.branches.get_mut(branch));
            let copy = copy.and_then(|b| b.tracks.get_mut(k));
            for t in b.tracks.get_mut(&id).into_iter().chain(copy) {
                t.width = least;
            }
            narrowed = true;
        }
        if !narrowed || c.is_cancelled() {
            break;
        }
        found = Drc::new(&trial).check(c);
    }
    if c.is_cancelled() {
        // The check is incomplete: nothing can be vouched for.
        let nets = pins.into_keys().map(|n| (n, "cancelled".into()));
        res.failed.extend(nets);
        res.tracks.clear();
        res.vias.clear();
        return res;
    }
    let mut dropped: BTreeMap<&NetName, (BTreeSet<usize>, String)> = BTreeMap::new();
    let mut bad = Vec::new();
    for f in found {
        if pairs::RULES.contains(&f.code.as_str()) {
            // `lengths` comes later.
            res.messages
                .extend((f.code != "length").then_some(f.message));
            continue;
        }
        let ours: BTreeSet<(&NetName, usize)> = f
            .subjects
            .iter()
            .filter_map(|i| match i {
                Item::Track(id) => tracks.get(id).map(|t| (t.0, t.1)),
                Item::Via(id) => vias.get(id).copied(),
                _ => None,
            })
            .collect();
        bad.push((ours, f.message));
    }
    // First those that leave no choice: they may settle others too.
    bad.sort_by_key(|b| b.0.len());
    for (ours, message) in bad {
        let gone = |b: &(&NetName, usize)| dropped.get(b.0).is_some_and(|d| d.0.contains(&b.1));
        if let Some((n, branch)) = ours.last().filter(|_| !ours.iter().any(gone)) {
            let why = || (BTreeSet::new(), format!("DRC: {message}"));
            dropped.entry(n).or_insert_with(why).0.insert(*branch);
        }
    }
    for (n, (branches, _)) in &dropped {
        done.entry(n).and_modify(|w| w.cut(branches));
    }
    let shapes: Vec<Shape> = done.values().flat_map(|w| w.shapes(&cu)).collect();
    cut_fills(&mut poured, &shapes, &drc);
    let all: Vec<Shape> = base.iter().cloned().chain(shapes).collect();
    for (n, at) in &pins {
        let open: Vec<Pt> = (why::islands(&all, &poured, n).into_iter())
            .flatten()
            .map(|p| p.0)
            .collect();
        let mut seen = BTreeSet::new();
        for at in &open {
            let why = why.remove(&(n.clone(), *at));
            let why = why.or_else(|| dropped.get(n).map(|d| d.1.clone()));
            let pin = names.get(at).cloned().unwrap_or_default();
            if seen.insert(pin.clone()) {
                res.open.push(OpenPin {
                    net: n.clone(),
                    pin,
                    why: why.unwrap_or_else(|| "new tracks cut its zone apart".into()),
                });
            }
        }
        let first = res.open.len() - seen.len();
        if let Some(o) = res.open.get(first) {
            let why = match seen.len() {
                k if k < at.len() => {
                    format!("{k} of {} pins stay open, {}: {}", at.len(), o.pin, o.why)
                }
                _ => o.why.clone(),
            };
            res.failed.push((n.clone(), why));
        }
    }
    for w in done.into_values() {
        for b in w.branches {
            res.tracks.extend(b.tracks);
            res.vias.extend(b.vias);
        }
    }
    progress(1.0);
    res
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests {
    use super::*;
    const TWO: &[LayerId] = &[F_CU, B_CU];

    /// (net, x mm, y mm, width mm, height mm, layers)
    type TestPad<'a> = (&'a str, f64, f64, f64, f64, &'a [LayerId]);
    fn board(pads: &[TestPad]) -> Project {
        let mut b = Board::default();
        for id in TWO {
            b.layers.push(Layer {
                id: *id,
                name: format!("{}", id.0),
                kind: LayerKind::Copper,
                thickness: Nm(35_000),
                epsilon_r: None,
            });
        }
        b.outline.push(Drawing {
            layer: EDGE,
            width: Nm(100_000),
            kind: DrawingKind::Poly(Poly {
                outer: vec![
                    Pt::mm(0., 0.),
                    Pt::mm(20., 0.),
                    Pt::mm(20., 10.),
                    Pt::mm(0., 10.),
                ],
                holes: vec![],
            }),
        });
        for (i, (net, x, y, w, h, layers)) in pads.iter().enumerate() {
            let pad = Pad {
                margin: Default::default(),
                number: "1".into(),
                at: Pt::default(),
                rot: Angle(0),
                size: Pt::mm(*w, *h),
                shape: PadShape::Rect,
                drill: None,
                layers: layers.to_vec(),
            };
            b.footprints.insert(
                FootprintId(i as u128 + 1),
                Placed {
                    symbol: None,
                    designator: format!("P{i}"),
                    footprint: Footprint {
                        pads: vec![pad],
                        ..Default::default()
                    },
                    at: Pt::mm(*x, *y),
                    rot: Angle(0),
                    back: false,
                    locked: false,
                    nets: [("1".to_string(), NetName(net.to_string()))].into(),
                    not_fitted: false,
                    value: String::new(),
                },
            );
        }
        Project {
            board: Some(b),
            ..Default::default()
        }
    }
    pub fn run(p: &Project) -> RouteResult {
        autoroute(p, &RouteRequest::default(), &mut |_| {}, &Cancel::default())
    }
    const F: &[LayerId] = &[F_CU];

    #[test]
    fn two_pads_connect_at_exact_centers() {
        let r = run(&board(&[
            ("A", 3.1, 5.07, 1., 1., F),
            ("A", 15.33, 7., 1., 1., F),
        ]));
        assert!(r.failed.is_empty() && r.vias.is_empty(), "{r:?}");
        let ends: Vec<Pt> = r.tracks.iter().flat_map(|t| flatten(&t.seg)).collect();
        assert!(ends.contains(&Pt::mm(3.1, 5.07)) && ends.contains(&Pt::mm(15.33, 7.)));
        assert!(r.tracks.len() < 8);
    }
    #[test]
    fn wall_is_crossed_with_vias() {
        let r = run(&board(&[
            ("A", 3., 5., 1., 1., F),
            ("A", 17., 5., 1., 1., F),
            ("W", 10., 5., 1., 10., F),
        ]));
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!(r.vias.len(), 2);
        for t in r.tracks.iter().filter(|t| t.layer == F_CU) {
            let e = flatten(&t.seg);
            let gap = e
                .iter()
                .map(|p| (p.x.to_mm() - 10.).abs())
                .fold(9., f64::min);
            assert!(gap >= 0.5 + 0.2 + 0.125 - 1e-9);
        }
    }
    #[test]
    fn impossible_net_fails_and_others_stay() {
        let r = run(&board(&[
            ("A", 3., 5., 1., 1., F),
            ("A", 17., 5., 1., 1., F),
            ("W", 10., 5., 1., 10., TWO),
            ("B", 3., 2., 1., 1., F),
            ("B", 6., 2., 1., 1., F),
        ]));
        assert_eq!(r.failed.len(), 1);
        assert_eq!(r.failed[0].0, NetName("A".into()));
        assert!(!r.tracks.is_empty());
        assert!(r.tracks.iter().all(|t| t.net == Some(NetName("B".into()))));
    }
    #[test]
    fn same_seed_same_result_and_nets_keep_clearance() {
        let p = board(&[
            ("A", 3., 5., 1., 1., F),
            ("A", 17., 5., 1., 1., F),
            ("B", 10., 2., 1., 1., F),
            ("B", 10., 8., 1., 1., F),
            ("A", 5., 8., 1., 1., F),
        ]);
        let (a, b) = (run(&p), run(&p));
        assert_eq!((&a.tracks, &a.vias), (&b.tracks, &b.vias));
        assert!(a.failed.is_empty(), "{:?}", a.failed);
        for t in &a.tracks {
            for u in a
                .tracks
                .iter()
                .filter(|u| u.net != t.net && u.layer == t.layer)
            {
                let (x, y) = (flatten(&t.seg), flatten(&u.seg));
                assert!(dist_seg_seg(x[0], x[1], y[0], y[1]) >= 449_999.0);
            }
        }
    }
    #[test]
    fn cancelled_run_reports_every_net() {
        let c = Cancel::default();
        c.cancel();
        let p = board(&[("A", 3., 5., 1., 1., F), ("A", 17., 5., 1., 1., F)]);
        let r = autoroute(&p, &RouteRequest::default(), &mut |_| {}, &c);
        assert_eq!(r.failed.len(), 1);
    }
    #[test]
    fn sample_board_routes_and_passes_drc() {
        let mut p = samples::divider();
        let r = run(&p);
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        let Some(b) = &mut p.board else { return };
        assert!(!r.tracks.is_empty());
        r.tracks
            .into_iter()
            .for_each(|t| drop(b.tracks.insert(TrackId::new(), t)));
        r.vias
            .into_iter()
            .for_each(|v| drop(b.vias.insert(ViaId::new(), v)));
        let bad = Drc::new(&p).check(&Cancel::default());
        assert!(bad.iter().all(|f| f.severity != Severity::Error), "{bad:?}");
        assert!(
            run(&p).tracks.is_empty(),
            "a routed board is not routed again"
        );
    }
    /// The board with the result on it, and the findings that were not there before.
    pub fn apply(p: &Project, r: &RouteResult) -> (Project, Vec<Finding>) {
        let mut q = p.clone();
        if let Some(b) = &mut q.board {
            b.zones.values_mut().for_each(|z| z.filled_at = None);
        }
        let key = |f: &Finding| (f.code.clone(), f.message.clone(), f.at);
        let check = |q: &Project| Drc::new(q).check(&Cancel::default());
        let old: BTreeSet<_> = check(&q).iter().map(key).collect();
        if let Some(b) = &mut q.board {
            for t in &r.tracks {
                b.tracks.insert(TrackId::new(), t.clone());
            }
            for v in &r.vias {
                b.vias.insert(ViaId::new(), v.clone());
            }
        }
        let mut new = check(&q);
        new.retain(|f| !old.contains(&key(f)));
        (q, new)
    }
    /// Fills are given by hand: this crate does not pour.
    #[test]
    fn a_poured_net_is_only_routed_where_its_zone_is_cut() {
        let run_with = |cross: bool, fill: Vec<Pt>| {
            let mut pads = vec![("G", 3., 5., 1., 1., TWO), ("G", 17., 5., 1., 1., TWO)];
            if cross {
                pads.extend([
                    ("S", 10., 1., 1., 1., &[B_CU][..]),
                    ("S", 10., 9., 1., 1., &[B_CU]),
                ]);
            }
            let mut p = board(&pads);
            let zone = Zone {
                net: Some(NetName("G".into())),
                layers: vec![B_CU],
                outline: fill.clone(),
                priority: 0,
                keepout: false,
                fill: [(
                    B_CU,
                    vec![Poly {
                        outer: fill,
                        holes: vec![],
                    }],
                )]
                .into(),
                filled_at: Some(1),
            };
            let b = p.board.as_mut().unwrap();
            b.zones.insert(ZoneId(1), zone);
            let r = run(&p);
            assert!(r.failed.is_empty(), "{:?}", r.failed);
            let on = |n: &str| {
                let own = r.tracks.iter().filter(|t| t.net == Some(NetName(n.into())));
                own.count()
            };
            (on("G"), on("S"))
        };
        let strip = || square(2., 4., 16., 2.);
        assert_eq!(run_with(false, strip()), (0, 0));
        // The fill misses the second pad.
        assert!(run_with(false, square(2., 4., 5., 2.)).0 > 0);
        // The track of S cuts the strip in two, so G needs a track after all.
        let (g, s) = run_with(true, strip());
        assert!(g > 0 && s > 0);
    }
    #[test]
    fn drawings_on_copper_are_in_the_way() {
        let mut p = board(&[("A", 3., 5., 1., 1., F), ("A", 17., 5., 1., 1., F)]);
        let line = Drawing {
            layer: F_CU,
            width: Nm::mm(0.2),
            kind: DrawingKind::Seg(Seg::Line {
                a: Pt::mm(10., 0.),
                b: Pt::mm(10., 10.),
            }),
        };
        let b = p.board.as_mut().unwrap();
        b.drawings.insert(ShapeId(1), line);
        let r = run(&p);
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!((r.vias.len(), apply(&p, &r).1), (2, vec![]));
        // Text blocks the same way.
        let d = p.board.as_mut().unwrap().drawings.get_mut(&ShapeId(1));
        d.unwrap().kind = DrawingKind::Text {
            at: Pt::mm(10., 5.),
            text: "I".into(),
            height: Nm::mm(9.5),
            rot: Angle(0),
        };
        let r = run(&p);
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!((r.vias.len(), apply(&p, &r).1), (2, vec![]));
        let net = NetName("A".into());
        let path = [Pt::mm(3., 8.), Pt::mm(17., 8.)];
        let e = interactive::push(&p, Some(&net), F_CU, &path, Nm::mm(0.25)).unwrap_err();
        assert!(e.contains("drawing on copper"), "{e}");
    }
    fn square(x: f64, y: f64, w: f64, h: f64) -> Vec<Pt> {
        [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
            .map(|(x, y)| Pt::mm(x, y))
            .to_vec()
    }
    fn rule(p: &mut Project, scope: Scope, limits: Limits) {
        let r = Rule {
            name: String::new(),
            scope,
            limits,
        };
        p.rules.insert(RuleId(p.rules.len() as u128 + 1), r);
    }
    fn keepout(p: &mut Project, layers: &[LayerId], outline: Vec<Pt>) {
        let z = Zone {
            net: None,
            layers: layers.to_vec(),
            outline,
            priority: 0,
            keepout: true,
            fill: Default::default(),
            filled_at: None,
        };
        let zones = &mut p.board.as_mut().unwrap().zones;
        zones.insert(ZoneId(zones.len() as u128 + 1), z);
    }
    fn drilled(p: &mut Project, id: u128, rot: i32, size: Pt, drill: Pt, plated: bool) {
        let f = p
            .board
            .as_mut()
            .unwrap()
            .footprints
            .get_mut(&FootprintId(id));
        let f = f.unwrap();
        f.rot = Angle(rot);
        f.footprint.pads[0].size = size;
        f.footprint.pads[0].shape = PadShape::Oval;
        f.footprint.pads[0].drill = Some(Drill {
            size: drill,
            plated,
        });
    }

    #[test]
    fn open_nodes_are_exactly_the_places_drc_accepts() {
        let mut p = board(&[
            ("A", 3., 5., 1., 1., F),
            ("A", 8., 5., 1., 1., TWO),
            ("B", 13., 5., 1., 1., TWO),
            ("B", 17., 3., 1., 1., &[B_CU]),
        ]);
        // A slot of the same net, a bare slot larger than its pad, a blind via, a keepout and a pair rule.
        drilled(&mut p, 2, 30_000, Pt::mm(2.4, 1.2), Pt::mm(2., 0.8), true);
        drilled(&mut p, 3, 90_000, Pt::mm(0.5, 0.5), Pt::mm(3., 1.), false);
        keepout(&mut p, &[B_CU], square(1., 7., 4., 2.));
        let via = Via {
            net: Some(NetName("A".into())),
            at: Pt::mm(10.5, 2.),
            size: Nm::mm(0.6),
            drill: Nm::mm(0.5),
            from: F_CU,
            to: LayerId(1),
            locked: false,
            finish: Default::default(),
        };
        p.board.as_mut().unwrap().vias.insert(ViaId(1), via);
        let (a, b) = (NetName("A".into()), NetName("B".into()));
        let far = Limits {
            clearance: Some(Nm::mm(0.7)),
            ..Default::default()
        };
        rule(&mut p, Scope::Pair(b, a.clone()), far.clone());
        for area in [false, true] {
            if area {
                rule(&mut p, Scope::Area(square(6., 0., 5., 6.)), far.clone());
            }
            let c = Cancel::default();
            let b = p.board.as_ref().unwrap();
            let g = Grid::new(&p, b, TWO.to_vec(), 250_000, &c).unwrap();
            let (drc, shapes) = (Drc::new(&p), board_shapes(b, &g.cu));
            let rules = NetRules::new(&g, &drc, Some(&a));
            let s = auto::Router::new(&p, &g, &drc, (&shapes, &[]), &[&a], (10, false), &c);
            let clean = |r: RouteResult| apply(&p, &r).1.is_empty();
            for i in (0..g.plane()).step_by(3) {
                let (size, drill) = rules.via[g.ctx[i]];
                let v = Via {
                    net: Some(a.clone()),
                    at: g.pt(i),
                    size,
                    drill,
                    from: F_CU,
                    to: B_CU,
                    locked: false,
                    finish: Default::default(),
                };
                let ok = clean(RouteResult {
                    vias: vec![v],
                    ..Default::default()
                });
                let open = s.via_open(i);
                // DRC allows a via in the net's own surface pad; the router does not.
                let in_pad = shapes[0].dist_seg(g.pt(i), g.pt(i)) < size.0 as f64 / 2.0;
                assert!(!(open && in_pad));
                assert!(
                    open == (ok && !in_pad) || (area && !open),
                    "via at {:?}: {open}",
                    g.pt(i)
                );
                let l = i % 2;
                let j = i + 1 + g.w as usize;
                if j < g.plane() && s.track_open(l * g.plane() + i) {
                    let t = Track {
                        net: Some(a.clone()),
                        layer: g.cu[l],
                        width: Nm(250_000),
                        seg: Seg::Line {
                            a: g.pt(i),
                            b: g.pt(j),
                        },
                        locked: false,
                    };
                    let ok = clean(RouteResult {
                        tracks: vec![t],
                        ..Default::default()
                    });
                    assert!(ok || !s.track_open(l * g.plane() + j), "{:?}", g.pt(i));
                }
            }
        }
    }
    #[test]
    fn via_keeps_the_annular_ring() {
        let mut p = board(&[
            ("A", 3., 5., 1., 1., F),
            ("A", 17., 5., 1., 1., F),
            ("W", 10., 5., 1., 10., F),
        ]);
        let small = Limits {
            via: Some((Nm::mm(0.5), Nm::mm(0.4))),
            ..Default::default()
        };
        rule(&mut p, Scope::All, small);
        let r = run(&p);
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert!(r.vias.iter().all(|v| v.size == Nm::mm(0.66)));
        assert_eq!((r.vias.len(), apply(&p, &r).1), (2, vec![]));
    }
    #[test]
    fn vias_of_one_path_keep_the_hole_spacing() {
        // Thin copper walls that alternate between the layers ask for vias very close to each other.
        let names = ["W0", "W1", "W2", "W3", "W4", "W5"];
        let walls: Vec<_> = (0..6usize)
            .map(|i| {
                let side: &[LayerId] = if i % 2 == 0 { F } else { &[B_CU] };
                (names[i], 6.125 + 0.75 * i as f64, 5., 0.1, 10., side)
            })
            .collect();
        let mut pads = vec![("A", 3., 5., 1., 1., F), ("A", 17., 5., 1., 1., F)];
        pads.extend(walls);
        let mut p = board(&pads);
        let tiny = Limits {
            clearance: Some(Nm(1_000)),
            width: Some((Nm(1_000), Nm(1_000), Nm(1_000))),
            via: Some((Nm(560_000), Nm(550_000))),
            annular: Some(Nm(0)),
            ..Default::default()
        };
        rule(&mut p, Scope::All, tiny);
        let r = run(&p);
        assert_eq!(apply(&p, &r).1, vec![]);
        assert!(r.failed.iter().all(|f| !f.1.starts_with("DRC")), "{r:?}");
        assert!(r.failed.is_empty() && r.vias.len() >= 6, "{r:?}");
    }
    #[test]
    fn limits_are_read_where_the_track_runs() {
        let mut p = board(&[
            ("A", 3., 5., 1., 1., F),
            ("A", 17., 5., 0.3, 0.3, F),
            ("B", 17., 5.6, 0.3, 0.3, F),
            ("B", 17., 4.4, 0.3, 0.3, F),
        ]);
        let set = |c, w| Limits {
            clearance: Some(Nm::mm(c)),
            width: Some((Nm::mm(w), Nm::mm(w), Nm::mm(w))),
            ..Default::default()
        };
        rule(&mut p, Scope::All, set(0.5, 1.));
        rule(
            &mut p,
            Scope::Area(square(14., 2., 5.5, 6.)),
            set(0.15, 0.2),
        );
        let r = run(&p);
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        let widths: BTreeSet<_> = r.tracks.iter().map(|t| t.width).collect();
        assert_eq!(widths, [Nm::mm(0.2), Nm::mm(1.)].into());
        assert_eq!(apply(&p, &r).1, vec![]);
    }
    #[test]
    fn wide_ends_on_neighbouring_pads_neck_down() {
        // Tracks of 1.5 mm on pads 1.7 mm apart leave 0.2 mm; the rule asks for 0.3 mm.
        let power = Limits {
            clearance: Some(Nm::mm(0.3)),
            width: Some((Nm::mm(0.8), Nm::mm(1.5), Nm::mm(4.))),
            ..Default::default()
        };
        for k in 0..5 {
            let (x, y) = (8.1 + 0.05 * k as f64, 4.25);
            let mut p = board(&[
                ("G", x + 1.7, y, 1.08, 4.6, F),
                ("A", 2., 4., 2., 2., F),
                ("G", x + 1.7, 8.5, 2., 2., F),
                ("B", 18., 4., 2., 2., F),
            ]);
            let f = p
                .board
                .as_mut()
                .unwrap()
                .footprints
                .values_mut()
                .next()
                .unwrap();
            for (n, net, dx) in [("2", "A", -1.7), ("3", "B", 1.7)] {
                let mut pad = f.footprint.pads[0].clone();
                (pad.number, pad.at) = (n.into(), Pt::mm(dx, 0.));
                f.footprint.pads.push(pad);
                f.nets.insert(n.into(), NetName(net.into()));
            }
            rule(&mut p, Scope::All, power.clone());
            let r = run(&p);
            assert_eq!(r.failed, vec![], "{k}");
            assert_eq!(apply(&p, &r).1, vec![], "{k}");
            assert!(r.tracks.iter().any(|t| t.width == Nm::mm(1.5)));
        }
    }
    #[test]
    fn net_that_still_breaks_a_rule_is_dropped_with_a_reason() {
        // The strip lies between two grid columns, so the search does not see it.
        let mut p = board(&[
            ("A", 3., 5., 1., 1., F),
            ("A", 17., 5., 1., 1., F),
            ("B", 3., 2., 1., 1., F),
            ("B", 6., 2., 1., 1., F),
        ]);
        let far = Limits {
            clearance: Some(Nm::mm(6.)),
            ..Default::default()
        };
        rule(&mut p, Scope::Area(square(10.03, 0., 0.04, 10.)), far);
        let r = run(&p);
        assert_eq!(r.failed.len(), 1, "{r:?}");
        assert_eq!(r.failed[0].0, NetName("A".into()));
        assert!(r.failed[0].1.starts_with("DRC: "), "{:?}", r.failed);
        assert!(
            !r.tracks.is_empty()
                && r.tracks
                    .iter()
                    .all(|t| t.net != Some(r.failed[0].0.clone()))
        );
        assert_eq!(apply(&p, &r).1, vec![]);
    }

    /// 30 parts, 116 pads and 40 nets on two layers: 8 SO-8, 4 pin headers and 18 chip parts.
    pub fn dense() -> Project {
        let mut p = board(&[]);
        let b = p.board.as_mut().unwrap();
        b.outline[0].kind = DrawingKind::Poly(Poly {
            outer: square(0., 0., 62., 52.),
            holes: vec![],
        });
        let mut pins: Vec<(u128, String)> = Vec::new();
        for i in 0..30u32 {
            let (w, h, hole, at): (f64, f64, bool, Vec<(f64, f64)>) = match i % 15 {
                0 | 4 | 8 | 12 => {
                    let row = |x: f64| (0..4).map(move |k| (x, f64::from(k) * 1.27 - 1.905));
                    (1.5, 0.6, false, row(-2.7).chain(row(2.7)).collect())
                }
                2 | 10 => {
                    let row = (0..4).map(|k| (0., f64::from(k) * 2.54 - 3.81));
                    (1.7, 1.7, true, row.collect())
                }
                _ => (0.8, 0.9, false, vec![(-0.8, 0.), (0.8, 0.)]),
            };
            let id = u128::from(i) + 1;
            let mut pads = Vec::new();
            for (k, (x, y)) in at.into_iter().enumerate() {
                let slot = if k == 0 { 1.2 } else { 1.0 };
                pins.push((id, format!("{}", k + 1)));
                pads.push(Pad {
                    margin: Default::default(),
                    number: format!("{}", k + 1),
                    at: Pt::mm(x, y),
                    rot: Angle(0),
                    size: Pt::mm(w, h),
                    shape: if hole { PadShape::Oval } else { PadShape::Rect },
                    drill: hole.then(|| Drill {
                        size: Pt::mm(slot, 1.0),
                        plated: true,
                    }),
                    layers: vec![F_CU],
                });
            }
            let placed = Placed {
                symbol: None,
                designator: format!("X{id}"),
                footprint: Footprint {
                    pads,
                    ..Default::default()
                },
                at: Pt::mm(6. + 10. * f64::from(i % 6), 6. + 10. * f64::from(i / 6)),
                rot: Angle(if i % 4 == 1 { 90_000 } else { 0 }),
                back: i % 15 == 7,
                locked: false,
                nets: Default::default(),
                not_fitted: false,
                value: String::new(),
            };
            b.footprints.insert(FootprintId(id), placed);
        }
        assert_eq!((b.footprints.len(), pins.len()), (30, 116));
        // Fixed shuffle: nets run across the whole board.
        let mut x = 7u64;
        for i in (1..pins.len()).rev() {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            pins.swap(i, (x >> 33) as usize % (i + 1));
        }
        for (i, (id, pad)) in pins.into_iter().enumerate() {
            let f = b.footprints.get_mut(&FootprintId(id)).unwrap();
            f.nets.insert(pad, NetName(format!("N{:02}", i % 40)));
        }
        keepout(&mut p, TWO, square(29., 24., 4., 4.));
        let fine = Limits {
            clearance: Some(Nm::mm(0.15)),
            width: Some((Nm::mm(0.15), Nm::mm(0.15), Nm::mm(1.))),
            ..Default::default()
        };
        rule(&mut p, Scope::Area(square(1., 1., 10., 10.)), fine);
        p
    }
    #[test]
    fn dense_board_routes_without_new_findings() {
        let p = dense();
        let start = std::time::Instant::now();
        let r = run(&p);
        let time = start.elapsed();
        let (_, new) = apply(&p, &r);
        println!(
            "dense board: {time:.2?}, {}/40 nets, {} tracks, {} vias, failed: {:?}",
            40 - r.failed.len(),
            r.tracks.len(),
            r.vias.len(),
            r.failed
        );
        assert_eq!(new, vec![]);
        assert!(r.failed.is_empty());
    }
}
