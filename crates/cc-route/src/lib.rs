//! Autorouter and interactive routing.
use cc_drc::{Drc, art};
use cc_geom::{cross, dist, dist_pt_seg, dist_seg_seg, in_ring, ops, place};
pub mod interactive;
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
}
impl Default for RouteRequest {
    fn default() -> Self {
        RouteRequest {
            scope: RouteScope::All,
            seed: 1,
            via_cost: 10,
            max_passes: 20,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct RouteResult {
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    pub failed: Vec<(NetName, String)>,
}

const CELL: i64 = 250_000;
/// Half of a diagonal step: margin for the worst point between two nodes.
const HALF_DIAG: f64 = 176_777.0;
const MAX_NODES: i64 = 4_000_000;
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
    let drawings = b.outline.iter().chain(b.drawings.values());
    for d in drawings.filter(|d| d.layer == EDGE) {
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
                net: f.nets.get(&pad.number).cloned(),
                kind: Kind::Copper,
                anchors: if npth {
                    vec![]
                } else {
                    vec![world(Pt::default())]
                },
                pad: !npth,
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
fn fills(b: &Board, cu: &[LayerId]) -> Vec<Fill> {
    let zones = b
        .zones
        .values()
        .filter(|z| !z.keepout && z.filled_at.is_some());
    let mut out = Vec::new();
    for z in zones {
        for (l, polys) in &z.fill {
            if let (Some(net), Some(layer)) = (&z.net, cu.iter().position(|c| c == l)) {
                out.extend(polys.iter().map(|p| Fill {
                    net: net.clone(),
                    layer,
                    poly: p.clone(),
                }));
            }
        }
    }
    out
}
/// Takes new copper of other nets out of the fills, a little more than pouring again will.
fn cut_fills(fills: &mut Vec<Fill>, new: &[Shape], net: &NetName, drc: &Drc) {
    let mut out = Vec::new();
    for f in fills.drain(..) {
        if f.net == *net {
            out.push(f);
            continue;
        }
        let cut: Vec<Poly> = new
            .iter()
            .filter(|s| s.layers.contains(&f.layer))
            .filter_map(|s| {
                let (a, b) = (*s.pts.first()?, *s.pts.last()?);
                let (clear, areas) = drc.needs(Some(&f.net), Some(net));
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
/// The net's own shapes with the group each belongs to; existing copper and fills join groups.
fn groups<'a>(shapes: &'a [Shape], fills: &[Fill], net: &NetName) -> (Vec<&'a Shape>, Vec<usize>) {
    let own: Vec<&Shape> = shapes
        .iter()
        .filter(|s| s.net.as_ref() == Some(net))
        .collect();
    let mut group: Vec<usize> = (0..own.len()).collect();
    let mut join = |i: usize, j: usize| {
        let (a, b) = (group[i], group[j]);
        if a != b {
            group.iter_mut().filter(|x| **x == a).for_each(|x| *x = b);
        }
    };
    for i in 0..own.len() {
        for j in 0..i {
            if own[i].touches(own[j]) {
                join(i, j);
            }
        }
    }
    for f in fills.iter().filter(|f| f.net == *net) {
        let on: Vec<usize> = (0..own.len()).filter(|i| f.touches(own[*i])).collect();
        on.windows(2).for_each(|w| join(w[0], w[1]));
    }
    (own, group)
}
fn pad_groups(own: &[&Shape], group: &[usize]) -> BTreeSet<usize> {
    let pads = own.iter().zip(group).filter(|x| x.0.pad);
    pads.map(|x| *x.1).collect()
}

struct Grid {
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
    fn new(p: &Project, b: &Board, cu: Vec<LayerId>, cancel: &Cancel) -> Result<Grid, String> {
        let edges = outline_edges(b);
        let xs = || edges.iter().map(|e| e.0.x.0);
        let ys = || edges.iter().map(|e| e.0.y.0);
        let (Some(x0), Some(x1), Some(y0), Some(y1)) =
            (xs().min(), xs().max(), ys().min(), ys().max())
        else {
            return Err("board has no outline".into());
        };
        if cu.is_empty() {
            return Err("board has no copper layer".into());
        }
        let (w, h) = (
            x1.saturating_sub(x0) / CELL + 1,
            y1.saturating_sub(y0) / CELL + 1,
        );
        if w.saturating_mul(h).saturating_mul(cu.len() as i64) > MAX_NODES {
            return Err("board is too large for the routing grid".into());
        }
        let n = (w * h) as usize;
        let mut g = Grid {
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
        self.min + Pt::new(i % self.w * CELL, i / self.w * CELL)
    }
    /// Node next to the point, on the first layer.
    fn near(&self, x: i64, y: i64) -> usize {
        let i = |v: i64, o: i64, n: i64| (v.saturating_sub(o) / CELL).clamp(0, n - 1);
        (i(y, self.min.y.0, self.h) * self.w + i(x, self.min.x.0, self.w)) as usize
    }
    /// Nodes of one layer in the box, grown by `m`.
    fn window(&self, lo: Pt, hi: Pt, m: f64) -> impl Iterator<Item = usize> + use<> {
        let m = m.clamp(0.0, MAX_MARGIN) as i64 + CELL;
        let w = self.w;
        let a = |v: Nm, o: Nm| (v.0.saturating_sub(m).saturating_sub(o.0) / CELL).max(0);
        let b = |v: Nm, o: Nm, n| (v.0.saturating_add(m).saturating_sub(o.0) / CELL).min(n - 1);
        let (x0, x1) = (a(lo.x, self.min.x), b(hi.x, self.min.x, w));
        let (y0, y1) = (a(lo.y, self.min.y), b(hi.y, self.min.y, self.h));
        (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| (y * w + x) as usize))
    }
}

/// Track width at a place: the preferred width, inside the allowed range.
fn width(l: &Limits) -> Nm {
    l.width
        .map_or(Nm(250_000), |(min, w, max)| w.min(max).max(min))
        .max(Nm(1))
}

/// Rules of one net; each list has one entry per `Grid::places`, for the strictest of its areas.
struct NetRules {
    half: Vec<f64>,
    /// Size and drill.
    via: Vec<(Nm, Nm)>,
}
impl NetRules {
    fn new(g: &Grid, drc: &Drc, net: &NetName) -> Self {
        let (mut half, mut via) = (Vec::new(), Vec::new());
        for place in &g.places {
            let (mut w, mut size, mut drill, mut ring) = (Nm(1), Nm(1), Nm(1), Nm(0));
            for &p in place {
                let l = drc.limits_for(Some(net), g.cu[0], p);
                let v = l.via.unwrap_or((Nm(800_000), Nm(400_000)));
                (w, size, drill) = (w.max(width(&l)), size.max(v.0), drill.max(v.1));
                ring = ring.max(l.annular.unwrap_or_default());
            }
            half.push(w.0 as f64 / 2.0);
            via.push((size.max(drill + ring + ring), drill));
        }
        NetRules { half, via }
    }
}

struct Search<'a> {
    g: &'a Grid,
    /// Obstacles and the index of their clearance table.
    foreign: Vec<(&'a Shape, usize)>,
    /// Clearance to one other net, per `Grid::places`.
    needs: Vec<Vec<f64>>,
    rules: &'a NetRules,
    track_blocked: Vec<bool>,
    via_blocked: Vec<bool>,
    /// Factor on the track length, per layer.
    cost: Vec<u64>,
}
impl<'a> Search<'a> {
    fn new(
        g: &'a Grid,
        shapes: &'a [Shape],
        net: &NetName,
        rules: &'a NetRules,
        drc: &Drc,
        cancel: &Cancel,
    ) -> Self {
        let n = g.plane();
        let mut s = Search {
            g,
            foreign: Vec::new(),
            needs: vec![vec![0.0; g.places.len()]],
            rules,
            track_blocked: (0..n * g.cu.len()).map(|i| !g.inside[i % n]).collect(),
            via_blocked: g.inside.iter().map(|x| !x).collect(),
            cost: vec![1; g.cu.len()],
        };
        let mut tables: BTreeMap<Option<&NetName>, usize> = BTreeMap::new();
        for sh in shapes.iter().filter(|s| s.net.as_ref() != Some(net)) {
            let table = if sh.kind == Kind::Keepout {
                0
            } else {
                *tables.entry(sh.net.as_ref()).or_insert_with(|| {
                    let need = |p: &Pt| drc.need(Some(net), sh.net.as_ref(), *p).0 as f64;
                    let max = |ps: &Vec<Pt>| ps.iter().map(need).fold(0.0, f64::max);
                    s.needs.push(g.places.iter().map(max).collect());
                    s.needs.len() - 1
                })
            };
            s.foreign.push((sh, table));
        }
        let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
        let half = max(&rules.half);
        let radius = |v: Nm| v.0 as f64 / 2.0;
        let size = max(&rules.via.iter().map(|v| radius(v.0)).collect::<Vec<_>>());
        for &(sh, table) in &s.foreign {
            if cancel.is_cancelled() {
                break;
            }
            let Some((lo, hi)) = bounds(sh) else {
                continue;
            };
            let reach = sh.r
                + match sh.kind {
                    Kind::Hole if sh.layers.is_empty() => HOLE_GAP + size,
                    Kind::Hole => max(&s.needs[table]).max(HOLE_GAP) + size.max(half + HALF_DIAG),
                    _ => max(&s.needs[table]) + size.max(half + HALF_DIAG),
                };
            for i in g.window(lo, hi, reach) {
                let p = g.pt(i);
                let d = sh.dist_seg(p, p);
                let (c, half) = (s.need(i, sh, table), rules.half[g.ctx[i]]);
                let via = rules.via[g.ctx[i]];
                s.via_blocked[i] |= d < match sh.kind {
                    Kind::Hole => HOLE_GAP + radius(via.1),
                    _ => c + radius(via.0),
                };
                if d < (c + half).hypot(HALF_DIAG) {
                    for l in &sh.layers {
                        s.track_blocked[l * n + i] = true;
                    }
                }
            }
        }
        s
    }
    /// Clearance to the shape for copper at node `i`: the strictest of the rules at both places.
    fn need(&self, i: usize, sh: &Shape, table: usize) -> f64 {
        let (g, t) = (self.g, &self.needs[table]);
        let here = t[g.ctx[i]];
        let (1.., Some((lo, hi))) = (t.len() - 1, bounds(sh)) else {
            return here;
        };
        let p = g.pt(i);
        let (x, y) = (p.x.max(lo.x).min(hi.x).0, p.y.max(lo.y).min(hi.y).0);
        let there = here.max(t[g.ctx[g.near(x, y)]]);
        if sh.pad {
            // DRC often reads the rule of a pad at its centre.
            let mid = |a: Nm, b: Nm| a.0 / 2 + b.0 / 2;
            return there.max(t[g.ctx[g.near(mid(lo.x, hi.x), mid(lo.y, hi.y))]]);
        }
        there
    }
    /// Forbids vias around the hole of a new via at `node`; `keep` leaves the node itself usable.
    fn block_holes(&mut self, node: usize, keep: bool) {
        let g = self.g;
        let (i, r) = (node % g.plane(), |v: (Nm, Nm)| v.1.0 as f64 / 2.0);
        let gap = HOLE_GAP + r(self.rules.via[g.ctx[i]]);
        let most = self.rules.via.iter().map(|v| r(*v)).fold(0.0, f64::max);
        let at = g.pt(i);
        for j in g.window(at, at, gap + most) {
            let near = dist(at, g.pt(j)) < gap + r(self.rules.via[g.ctx[j]]);
            self.via_blocked[j] |= near && !(keep && i == j);
        }
    }
    /// First via of the path that has another one too close to it.
    fn crowded_via(&self, path: &[usize]) -> Option<usize> {
        let g = self.g;
        let n = g.plane();
        let vias: Vec<usize> = path
            .windows(2)
            .filter(|w| w[0] / n != w[1] / n)
            .map(|w| w[1] % n)
            .collect();
        let drill = |i: usize| self.rules.via[g.ctx[i]].1.0 as f64;
        vias.iter().enumerate().find_map(|(k, &a)| {
            let close =
                |&b: &usize| dist(g.pt(a), g.pt(b)) < HOLE_GAP + (drill(a) + drill(b)) / 2.0;
            vias[k + 1..].iter().any(close).then_some(a)
        })
    }
    /// Clear nodes around an off-grid connection point.
    fn access(&self, p: Pt, layer: usize) -> Vec<usize> {
        let g = self.g;
        let (cx, cy) = (
            (p.x.0 - g.min.x.0).div_euclid(CELL),
            (p.y.0 - g.min.y.0).div_euclid(CELL),
        );
        let mut out = Vec::new();
        for y in cy.max(0)..=(cy + 1).min(g.h - 1) {
            for x in cx.max(0)..=(cx + 1).min(g.w - 1) {
                let i = (y * g.w + x) as usize;
                let q = g.pt(i);
                let hw = self.rules.half[g.ctx[i]];
                let clear = !self.track_blocked[layer * g.plane() + i]
                    && self.foreign.iter().all(|&(s, table)| {
                        !s.layers.contains(&layer)
                            || s.dist_seg(p, q) >= self.need(i, s, table) + hw
                    });
                if clear {
                    out.push(layer * g.plane() + i);
                }
            }
        }
        out
    }
    /// Cheapest path (list of nodes) from the tree to one of the targets.
    fn path(
        &self,
        from: &BTreeMap<usize, Pt>,
        to: &BTreeMap<usize, Pt>,
        via_cost: u32,
        cancel: &Cancel,
    ) -> Option<Vec<usize>> {
        let (g, n) = (self.g, self.g.plane());
        let xy = |i: usize| ((i % n) as i64 % g.w, (i % n) as i64 / g.w);
        let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for &t in to.keys() {
            let (x, y) = xy(t);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let h = |i: usize| {
            let (x, y) = xy(i);
            let dx = (x0 - x).max(x - x1).max(0);
            let dy = (y0 - y).max(y - y1).max(0);
            (10 * dx.max(dy) + 4 * dx.min(dy)) as u64
        };
        let total = n * g.cu.len();
        let mut cost = vec![u64::MAX; total];
        let mut prev = vec![(usize::MAX, 8u8); total];
        let mut heap = BinaryHeap::new();
        for &s in from.keys() {
            cost[s] = 0;
            heap.push(Reverse((h(s), s, 0u64)));
        }
        let mut pops = 0u32;
        while let Some(Reverse((_, i, c))) = heap.pop() {
            pops = pops.wrapping_add(1);
            if pops.is_multiple_of(4096) && cancel.is_cancelled() {
                return None;
            }
            if c > cost[i] {
                continue;
            }
            if to.contains_key(&i) {
                let mut out = vec![i];
                let mut k = i;
                while prev[k].0 != usize::MAX {
                    k = prev[k].0;
                    out.push(k);
                }
                out.reverse();
                return Some(out);
            }
            let (x, y) = xy(i);
            let last = prev[i].1;
            let mut relax = |j: usize, step: u64, dir: u8| {
                let nc = c + step;
                if nc < cost[j] {
                    cost[j] = nc;
                    prev[j] = (i, dir);
                    heap.push(Reverse((nc + h(j), j, nc)));
                }
            };
            for (d, &(dx, dy)) in DIRS.iter().enumerate() {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= g.w || ny >= g.h {
                    continue;
                }
                let j = i / n * n + (ny * g.w + nx) as usize;
                if self.track_blocked[j] {
                    continue;
                }
                let turn = if last == 8 || last == d as u8 { 0 } else { 5 };
                let step = if dx * dy == 0 { 10 } else { 14 } * self.cost[i / n];
                relax(j, step + turn, d as u8);
            }
            if !self.via_blocked[i % n] {
                for l in (0..g.cu.len()).filter(|l| *l != i / n) {
                    let j = l * n + i % n;
                    if !self.track_blocked[j] {
                        relax(j, u64::from(via_cost) * 10, 8);
                    }
                }
            }
        }
        None
    }
}

type Routed = (Vec<Track>, Vec<Via>);
type Pass<'a> = (BTreeMap<&'a NetName, Routed>, Vec<(NetName, String)>);

fn route_net(
    g: &Grid,
    (shapes, fills): (&[Shape], &[Fill]),
    net: &NetName,
    rules: &NetRules,
    drc: &Drc,
    via_cost: u32,
    cancel: &Cancel,
) -> Result<Routed, String> {
    // Pads already joined by existing copper count as one piece.
    let (own, group) = groups(shapes, fills, net);
    let with_pad = pad_groups(&own, &group);
    let (mut tracks, mut vias) = (Vec::new(), Vec::new());
    if with_pad.len() < 2 {
        return Ok((tracks, vias));
    }
    let mut s = Search::new(g, shapes, net, rules, drc, cancel);
    // Tracks stay off inner planes of other nets while there is another way: they would cut the plane.
    for f in fills.iter().filter(|f| f.net != *net) {
        if f.layer > 0 && f.layer + 1 < g.cu.len() {
            s.cost[f.layer] = 4;
        }
    }
    let n = g.plane();
    let mut parts: Vec<BTreeMap<usize, Pt>> = Vec::new();
    for c in with_pad {
        let mut nodes = BTreeMap::new();
        for sh in own.iter().zip(&group).filter(|x| *x.1 == c).map(|x| x.0) {
            for (&a, &l) in sh
                .anchors
                .iter()
                .flat_map(|a| sh.layers.iter().map(move |l| (a, l)))
            {
                for node in s.access(a, l) {
                    nodes.entry(node).or_insert(a);
                }
            }
        }
        if nodes.is_empty() {
            return Err("no way out of the pad: the clearance rules block its surroundings".into());
        }
        parts.push(nodes);
    }
    let mut tree = parts.remove(0);
    while !parts.is_empty() {
        let targets: BTreeMap<usize, Pt> = parts.iter().flatten().map(|(k, v)| (*k, *v)).collect();
        let mut tries = 0;
        let path = loop {
            let Some(path) = s.path(&tree, &targets, via_cost, cancel) else {
                return Err(if cancel.is_cancelled() {
                    "cancelled".into()
                } else {
                    "no path found that meets the clearance rules".into()
                });
            };
            match s.crowded_via(&path) {
                None => break path,
                Some(_) if tries == 64 => {
                    return Err("no path found that keeps the hole spacing between its vias".into());
                }
                Some(node) => s.block_holes(node, true),
            }
            tries += 1;
        };
        let (first, last) = (path[0], path[path.len() - 1]);
        let mut layer = first / n;
        let mut line = Line {
            net,
            drc,
            layer: g.cu[layer],
            pts: vec![tree[&first]],
            limits: Limits::default(),
        };
        for &k in &path {
            let p = g.pt(k);
            if k / n != layer {
                line.flush(&mut tracks);
                layer = k / n;
                line.layer = g.cu[layer];
                let (size, drill) = rules.via[g.ctx[k % n]];
                vias.push(Via {
                    net: Some(net.clone()),
                    at: p,
                    size,
                    drill,
                    from: g.cu[0],
                    to: g.cu[g.cu.len() - 1],
                    locked: false,
                });
                s.block_holes(k, false);
                // The via reaches every layer, so later branches can leave from it on any of them.
                let nodes = (0..g.cu.len()).map(|l| l * n + k % n);
                tree.extend(nodes.filter(|&j| !s.track_blocked[j]).map(|j| (j, p)));
            }
            line.push(p, &mut tracks);
        }
        line.push(targets[&last], &mut tracks);
        line.flush(&mut tracks);
        let hit = parts
            .iter()
            .position(|p| p.contains_key(&last))
            .unwrap_or(0);
        tree.extend(parts.remove(hit));
        tree.extend(path.iter().map(|&k| (k, g.pt(k))));
    }
    Ok((tracks, vias))
}
/// Track being laid on one layer; it is split where the design rules change.
struct Line<'a> {
    net: &'a NetName,
    drc: &'a Drc,
    layer: LayerId,
    pts: Vec<Pt>,
    limits: Limits,
}
impl Line<'_> {
    fn push(&mut self, p: Pt, out: &mut Vec<Track>) {
        if let Some(&last) = self.pts.last().filter(|q| **q != p) {
            let mid = Pt::new((last.x + p.x).0 / 2, (last.y + p.y).0 / 2);
            let limits = self.drc.limits_for(Some(self.net), self.layer, mid);
            if limits != self.limits {
                self.flush(out);
                self.pts.push(last);
                self.limits = limits;
            }
        }
        push_line(&mut self.pts, p);
    }
    fn flush(&mut self, out: &mut Vec<Track>) {
        out.extend(self.pts.windows(2).map(|w| Track {
            net: Some(self.net.clone()),
            layer: self.layer,
            width: width(&self.limits),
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

pub fn autoroute(
    p: &Project,
    r: &RouteRequest,
    progress: &mut dyn FnMut(f32),
    c: &Cancel,
) -> RouteResult {
    let mut res = RouteResult::default();
    let mut pins: BTreeMap<NetName, Vec<Pt>> = BTreeMap::new();
    for f in p.board.iter().flat_map(|b| b.footprints.values()) {
        for pad in &f.footprint.pads {
            if let Some(n) = f.nets.get(&pad.number) {
                let at = place(pad.at, f.at, f.rot, f.back);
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
    let mut cu: Vec<LayerId> = board
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Copper && l.id <= B_CU)
        .map(|l| l.id)
        .collect();
    cu.sort();
    cu.dedup();
    let g = match Grid::new(p, board, cu, c) {
        Ok(g) => g,
        Err(e) => {
            res.failed.extend(pins.into_keys().map(|n| (n, e.clone())));
            return res;
        }
    };
    let drc = Drc::new(p);
    let base = board_shapes(board, &g.cu);
    let poured = fills(board, &g.cu);
    let rules: BTreeMap<&NetName, NetRules> = pins
        .keys()
        .map(|n| (n, NetRules::new(&g, &drc, n)))
        .collect();
    // Short nets first; the seed breaks ties.
    let mut order: Vec<&NetName> = pins.keys().collect();
    order.sort_by_cached_key(|n| {
        let len = pins[*n].iter().map(|q| dist(pins[*n][0], *q) as u64).max();
        let mix = n.0.bytes().fold(r.seed ^ 0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
        (len, mix)
    });

    let has_fill = |n: &NetName| poured.iter().any(|f| f.net == *n);

    let mut best: Option<Pass> = None;
    let mut seen = BTreeSet::new();
    let passes = r.max_passes.max(1);
    for pass in 0..passes {
        if !seen.insert(order.clone()) || (pass > 0 && c.is_cancelled()) {
            break;
        }
        let mut shapes = base.clone();
        let mut fills = poured.clone();
        let mut done: BTreeMap<&NetName, Routed> = BTreeMap::new();
        let mut failed: Vec<(NetName, String)> = Vec::new();
        // The tracks of this pass may cut a pour in two, so nets with one get a second turn at the end.
        let again = order.iter().filter(|n| has_fill(n));
        for (i, &n) in order.iter().chain(again).enumerate() {
            if failed.iter().any(|f| f.0 == *n) {
                continue;
            }
            let routed = if c.is_cancelled() {
                Err("cancelled".to_string())
            } else {
                route_net(
                    &g,
                    (&shapes, &fills),
                    n,
                    &rules[n],
                    &drc,
                    r.via_cost.max(1),
                    c,
                )
            };
            match routed {
                Ok((ts, vs)) => {
                    let from = shapes.len();
                    for t in &ts {
                        if let (Seg::Line { a, b }, Some(l)) =
                            (&t.seg, g.cu.iter().position(|l| *l == t.layer))
                        {
                            shapes.push(track_shape(*a, *b, l, t));
                        }
                    }
                    shapes.extend(vs.iter().flat_map(|v| via_shapes(v, &g.cu)));
                    cut_fills(&mut fills, &shapes[from..], n, &drc);
                    let old = done.entry(n).or_default();
                    old.0.extend(ts);
                    old.1.extend(vs);
                }
                Err(e) => failed.push((n.clone(), e)),
            }
            let part = ((i + 1) as f32 / order.len() as f32).min(1.0);
            progress((pass as f32 + part) / passes as f32);
        }
        for &n in order.iter().filter(|n| has_fill(n)) {
            let (own, group) = groups(&shapes, &fills, n);
            if pad_groups(&own, &group).len() > 1 && !failed.iter().any(|f| f.0 == *n) {
                let why = "new tracks cut its zone apart; fill the zones and route it again";
                failed.push((n.clone(), why.into()));
            }
        }
        // Nets that failed go first in the next pass; the rest are ripped up and rerouted.
        order.sort_by_key(|n| !failed.iter().any(|f| f.0 == **n));
        let clean = failed.is_empty();
        if best.as_ref().is_none_or(|b| failed.len() < b.1.len()) {
            best = Some((done, failed));
        }
        if clean {
            break;
        }
    }
    let Some((done, failed)) = best else {
        return res;
    };
    res.failed.extend(failed);

    // DRC has the last word. Every finding is about one or two items, so dropping one net of each new finding is enough.
    let mut trial = p.clone();
    let (mut tracks, mut vias) = (BTreeMap::new(), BTreeMap::new());
    if let Some(b) = &mut trial.board {
        // The engine pours again after routing: the old fills do not count.
        b.zones.values_mut().for_each(|z| z.filled_at = None);
        let (mut free_track, mut free_via) = (0.., 0..);
        for (&n, (ts, vs)) in &done {
            for t in ts {
                let id = free_track.find(|i| !b.tracks.contains_key(&TrackId(*i)));
                let id = TrackId(id.unwrap_or_default());
                b.tracks.insert(id, t.clone());
                tracks.insert(id, n);
            }
            for v in vs {
                let id = free_via.find(|i| !b.vias.contains_key(&ViaId(*i)));
                let id = ViaId(id.unwrap_or_default());
                b.vias.insert(id, v.clone());
                vias.insert(id, n);
            }
        }
    }
    let found = Drc::new(&trial).check(c);
    if c.is_cancelled() {
        // The check is incomplete: nothing can be vouched for.
        let nets = done.into_keys().map(|n| (n.clone(), "cancelled".into()));
        res.failed.extend(nets);
        return res;
    }
    let mut dropped: BTreeMap<&NetName, String> = BTreeMap::new();
    for f in found {
        let nets: BTreeSet<&NetName> = f
            .subjects
            .iter()
            .filter_map(|i| match i {
                Item::Track(id) => tracks.get(id).copied(),
                Item::Via(id) => vias.get(id).copied(),
                _ => None,
            })
            .collect();
        if let Some(n) = nets
            .last()
            .filter(|_| nets.iter().all(|n| !dropped.contains_key(n)))
        {
            dropped.insert(n, format!("DRC: {}", f.message));
        }
    }
    for (n, (ts, vs)) in done {
        if let Some(why) = dropped.remove(n) {
            res.failed.push((n.clone(), why));
        } else {
            res.tracks.extend(ts);
            res.vias.extend(vs);
        }
    }
    progress(1.0);
    res
}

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
                },
            );
        }
        Project {
            board: Some(b),
            ..Default::default()
        }
    }
    fn run(p: &Project) -> RouteResult {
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
    fn apply(p: &Project, r: &RouteResult) -> (Project, Vec<Finding>) {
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
            let g = Grid::new(&p, b, TWO.to_vec(), &c).unwrap();
            let (drc, shapes) = (Drc::new(&p), board_shapes(b, &g.cu));
            let rules = NetRules::new(&g, &drc, &a);
            let s = Search::new(&g, &shapes, &a, &rules, &drc, &c);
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
                };
                let ok = clean(RouteResult {
                    vias: vec![v],
                    ..Default::default()
                });
                let open = !s.via_blocked[i];
                assert!(
                    open == ok || (area && !open),
                    "via at {:?}: {open}",
                    g.pt(i)
                );
                let l = i % 2;
                let j = i + 1 + g.w as usize;
                if j < g.plane() && !s.track_blocked[l * g.plane() + i] {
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
                    assert!(ok || s.track_blocked[l * g.plane() + j], "{:?}", g.pt(i));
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
        rule(&mut p, Scope::Area(square(10.05, 0., 0.15, 10.)), far);
        let r = run(&p);
        assert_eq!(r.failed.len(), 1);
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
    fn dense() -> Project {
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
