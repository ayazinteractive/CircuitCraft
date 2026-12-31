//! Autorouter and interactive routing.
use cc_drc::{Copper, Drc};
use cc_geom::{dist, dist_pt_seg, dist_seg_seg, in_ring, place};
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

/// Copper shape: 1 point is a circle, 2 points a capsule, more a filled polygon; inflated by `r`.
#[derive(Clone)]
struct Shape {
    pts: Vec<Pt>,
    r: f64,
    layers: Vec<usize>,
    net: Option<NetName>,
    clearance: f64,
    drilled: bool,
    /// Exact connection points; empty for obstacle shapes.
    anchors: Vec<Pt>,
    pad: bool,
}
impl Shape {
    fn edges(&self) -> impl Iterator<Item = (Pt, Pt)> + '_ {
        let n = self.pts.len();
        (0..n).map(move |i| (self.pts[i], self.pts[(i + 1) % n]))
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
    let to_m = ((my - cy).atan2(mx - cx) - a0).rem_euclid(tau);
    let mut sweep = ((by - cy).atan2(bx - cx) - a0).rem_euclid(tau);
    if to_m > sweep {
        sweep -= tau;
    }
    let mut out = vec![a];
    for i in 1..32 {
        let t = a0 + sweep * f64::from(i) / 32.0;
        out.push(a + Pt::new((cx + r * t.cos()) as i64, (cy + r * t.sin()) as i64));
    }
    out.push(b);
    out
}

fn outline_edges(b: &Board) -> Vec<(Pt, Pt)> {
    let mut out = Vec::new();
    let ring = |r: &[Pt], out: &mut Vec<(Pt, Pt)>| {
        out.extend((0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])));
    };
    for d in &b.outline {
        match &d.kind {
            DrawingKind::Seg(s) => out.extend(flatten(s).windows(2).map(|w| (w[0], w[1]))),
            DrawingKind::Circle { c, r } => {
                let pts: Vec<Pt> = (0..64)
                    .map(|i| {
                        let t = f64::from(i) * std::f64::consts::TAU / 64.0;
                        let r = r.0 as f64;
                        *c + Pt::new((r * t.cos()) as i64, (r * t.sin()) as i64)
                    })
                    .collect();
                ring(&pts, &mut out);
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

fn board_shapes(b: &Board, cu: &[LayerId], clear: &dyn Fn(Option<&NetName>) -> f64) -> Vec<Shape> {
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
                PadShape::Rect | PadShape::RoundRect { .. } => (
                    vec![
                        Pt::new(-hx, -hy),
                        Pt::new(hx, -hy),
                        Pt::new(hx, hy),
                        Pt::new(-hx, hy),
                    ],
                    0,
                ),
                PadShape::Polygon(p) => (p.clone(), 0),
            };
            let world = |p| place(place(p, pad.at, pad.rot, false), f.at, f.rot, f.back);
            let layers: Vec<usize> = if pad.drill.is_some() {
                all.clone()
            } else {
                all.iter()
                    .filter(|&&i| {
                        // On the back the layer order is reversed.
                        let i = if f.back { cu.len() - 1 - i } else { i };
                        pad.layers.contains(&cu[i])
                    })
                    .copied()
                    .collect()
            };
            if layers.is_empty() || local.is_empty() {
                continue;
            }
            let npth = pad.drill.as_ref().is_some_and(|d| !d.plated);
            let net = f.nets.get(&pad.number).filter(|_| !npth).cloned();
            out.push(Shape {
                pts: local.into_iter().map(world).collect(),
                r: r as f64,
                layers,
                clearance: clear(net.as_ref()),
                net,
                drilled: pad.drill.is_some(),
                anchors: vec![world(Pt::default())],
                pad: true,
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
                .map(|w| track_shape(w[0], w[1], l, t, clear(t.net.as_ref()))),
        );
    }
    for v in b.vias.values() {
        out.push(via_shape(v, cu.len(), clear(v.net.as_ref())));
    }
    for z in b
        .zones
        .values()
        .filter(|z| z.keepout && !z.outline.is_empty())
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
            clearance: 0.0,
            drilled: false,
            anchors: vec![],
            pad: false,
        });
    }
    out
}
fn track_shape(a: Pt, b: Pt, layer: usize, t: &Track, clearance: f64) -> Shape {
    Shape {
        pts: vec![a, b],
        r: t.width.0 as f64 / 2.0,
        layers: vec![layer],
        net: t.net.clone(),
        clearance,
        drilled: false,
        anchors: vec![a, b],
        pad: false,
    }
}
fn via_shape(v: &Via, layers: usize, clearance: f64) -> Shape {
    Shape {
        pts: vec![v.at],
        r: v.size.0 as f64 / 2.0,
        layers: (0..layers).collect(),
        net: v.net.clone(),
        clearance,
        drilled: true,
        anchors: vec![v.at],
        pad: false,
    }
}

struct Grid {
    min: Pt,
    w: i64,
    h: i64,
    cu: Vec<LayerId>,
    /// Distance from the node to the board edge; negative outside the board.
    edge: Vec<f64>,
    edges: Vec<(Pt, Pt)>,
}
impl Grid {
    fn new(b: &Board, cu: Vec<LayerId>) -> Result<Grid, String> {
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
        let (w, h) = ((x1 - x0) / CELL + 1, (y1 - y0) / CELL + 1);
        if w.saturating_mul(h).saturating_mul(cu.len() as i64) > MAX_NODES {
            return Err("board is too large for the routing grid".into());
        }
        let mut g = Grid {
            min: Pt::new(x0, y0),
            w,
            h,
            cu,
            edge: vec![],
            edges,
        };
        g.edge = (0..(w * h) as usize)
            .map(|i| {
                let p = g.pt(i);
                let mut inside = false;
                let mut d = f64::MAX;
                for &(a, b) in &g.edges {
                    d = d.min(dist_pt_seg(p, a, b));
                    if (a.y > p.y) != (b.y > p.y) && (cc_geom::cross(a, b, p) > 0) == (b.y > a.y) {
                        inside = !inside;
                    }
                }
                if inside { d } else { -1.0 }
            })
            .collect();
        Ok(g)
    }
    fn plane(&self) -> usize {
        self.edge.len()
    }
    fn pt(&self, node: usize) -> Pt {
        let i = (node % (self.w * self.h) as usize) as i64;
        self.min + Pt::new(i % self.w * CELL, i / self.w * CELL)
    }
}

struct NetRules {
    clearance: f64,
    width: Nm,
    via: (Nm, Nm),
}

struct Search<'a> {
    g: &'a Grid,
    foreign: Vec<&'a Shape>,
    rules: &'a NetRules,
    track_blocked: Vec<bool>,
    via_blocked: Vec<bool>,
}
impl<'a> Search<'a> {
    fn new(g: &'a Grid, shapes: &'a [Shape], net: &NetName, rules: &'a NetRules) -> Self {
        let n = g.plane();
        let (hw, vr) = (rules.width.0 as f64 / 2.0, rules.via.0.0 as f64 / 2.0);
        let mut track_blocked = vec![false; n * g.cu.len()];
        let mut via_blocked = vec![false; n];
        for i in 0..n {
            via_blocked[i] = g.edge[i] < rules.clearance + vr;
            if g.edge[i] < (rules.clearance + hw).hypot(HALF_DIAG) {
                (0..g.cu.len()).for_each(|l| track_blocked[l * n + i] = true);
            }
        }
        for s in shapes {
            let own = s.net.as_ref() == Some(net);
            if own && !s.drilled {
                continue;
            }
            let c = rules.clearance.max(s.clearance);
            let (track, via) = ((c + hw).hypot(HALF_DIAG), c + vr);
            let m = (track.max(via) + s.r) as i64 + CELL;
            let lo = |v: Option<i64>, o: i64| ((v.unwrap_or(o) - m - o) / CELL).max(0);
            let hi = |v: Option<i64>, o: i64, n: i64| ((v.unwrap_or(o) + m - o) / CELL).min(n - 1);
            let xs = || s.pts.iter().map(|p| p.x.0);
            let ys = || s.pts.iter().map(|p| p.y.0);
            for y in lo(ys().min(), g.min.y.0)..=hi(ys().max(), g.min.y.0, g.h) {
                for x in lo(xs().min(), g.min.x.0)..=hi(xs().max(), g.min.x.0, g.w) {
                    let i = (y * g.w + x) as usize;
                    let p = g.pt(i);
                    let d = s.dist_seg(p, p);
                    via_blocked[i] |= d < via;
                    if !own && d < track {
                        s.layers
                            .iter()
                            .for_each(|l| track_blocked[l * n + i] = true);
                    }
                }
            }
        }
        Search {
            g,
            foreign: shapes
                .iter()
                .filter(|s| s.net.as_ref() != Some(net))
                .collect(),
            rules,
            track_blocked,
            via_blocked,
        }
    }
    /// Clear nodes around an off-grid connection point.
    fn access(&self, p: Pt, layer: usize) -> Vec<usize> {
        let g = self.g;
        let hw = self.rules.width.0 as f64 / 2.0;
        let (cx, cy) = (
            (p.x.0 - g.min.x.0).div_euclid(CELL),
            (p.y.0 - g.min.y.0).div_euclid(CELL),
        );
        let mut out = Vec::new();
        for y in cy.max(0)..=(cy + 1).min(g.h - 1) {
            for x in cx.max(0)..=(cx + 1).min(g.w - 1) {
                let i = (y * g.w + x) as usize;
                let q = g.pt(i);
                let clear = !self.track_blocked[layer * g.plane() + i]
                    && self.foreign.iter().all(|s| {
                        !s.layers.contains(&layer)
                            || s.dist_seg(p, q) >= self.rules.clearance.max(s.clearance) + hw
                    })
                    && g.edges
                        .iter()
                        .all(|e| dist_seg_seg(p, q, e.0, e.1) >= self.rules.clearance + hw);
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
            if pops % 4096 == 0 && cancel.is_cancelled() {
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
                relax(j, if dx * dy == 0 { 10 } else { 14 } + turn, d as u8);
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

fn route_net(
    g: &Grid,
    shapes: &[Shape],
    net: &NetName,
    rules: &NetRules,
    via_cost: u32,
    cancel: &Cancel,
) -> Result<Routed, String> {
    // Pads already joined by existing copper count as one piece.
    let own: Vec<&Shape> = shapes
        .iter()
        .filter(|s| s.net.as_ref() == Some(net))
        .collect();
    let mut group: Vec<usize> = (0..own.len()).collect();
    for i in 0..own.len() {
        for j in 0..i {
            if group[i] != group[j] && own[i].touches(own[j]) {
                let (a, b) = (group[i], group[j]);
                group.iter_mut().filter(|x| **x == a).for_each(|x| *x = b);
            }
        }
    }
    let with_pad: BTreeSet<usize> = (0..own.len())
        .filter(|&i| own[i].pad)
        .map(|i| group[i])
        .collect();
    let (mut tracks, mut vias) = (Vec::new(), Vec::new());
    if with_pad.len() < 2 {
        return Ok((tracks, vias));
    }
    let s = Search::new(g, shapes, net, rules);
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
        let Some(path) = s.path(&tree, &targets, via_cost, cancel) else {
            return Err(if cancel.is_cancelled() {
                "cancelled".into()
            } else {
                "no path found that meets the clearance rules".into()
            });
        };
        let (first, last) = (path[0], path[path.len() - 1]);
        let n = g.plane();
        let mut layer = first / n;
        let mut line = vec![tree[&first]];
        let mut flush = |line: &mut Vec<Pt>, layer: usize| {
            for w in line.windows(2) {
                tracks.push(Track {
                    net: Some(net.clone()),
                    layer: g.cu[layer],
                    width: rules.width,
                    seg: Seg::Line { a: w[0], b: w[1] },
                    locked: false,
                });
            }
            line.clear();
        };
        for &k in &path {
            let p = g.pt(k);
            if k / n != layer {
                flush(&mut line, layer);
                layer = k / n;
                vias.push(Via {
                    net: Some(net.clone()),
                    at: p,
                    size: rules.via.0,
                    drill: rules.via.1,
                    from: g.cu[0],
                    to: g.cu[g.cu.len() - 1],
                    locked: false,
                });
            }
            push_line(&mut line, p);
        }
        push_line(&mut line, targets[&last]);
        flush(&mut line, layer);
        let hit = parts
            .iter()
            .position(|p| p.contains_key(&last))
            .unwrap_or(0);
        tree.extend(parts.remove(hit));
        tree.extend(path.iter().map(|&k| (k, g.pt(k))));
    }
    Ok((tracks, vias))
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
    let cu: Vec<LayerId> = board
        .layers
        .iter()
        .filter(|l| l.kind == LayerKind::Copper)
        .map(|l| l.id)
        .collect();
    let g = match Grid::new(board, cu) {
        Ok(g) => g,
        Err(e) => {
            res.failed.extend(pins.into_keys().map(|n| (n, e.clone())));
            return res;
        }
    };
    let drc = Drc::new(p);
    let limits = |n: Option<&NetName>| drc.limits_for(n, g.cu[0], g.min);
    let clear = |n: Option<&NetName>| limits(n).clearance.unwrap_or(Nm(200_000)).0 as f64;
    let base = board_shapes(board, &g.cu, &clear);
    let rules: BTreeMap<&NetName, NetRules> = pins
        .keys()
        .map(|n| {
            let l = limits(Some(n));
            let rule = NetRules {
                clearance: clear(Some(n)),
                width: l.width.map_or(Nm(250_000), |w| w.1),
                via: l.via.unwrap_or((Nm(800_000), Nm(400_000))),
            };
            (n, rule)
        })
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

    let mut best: Option<(BTreeMap<&NetName, Routed>, Vec<(NetName, String)>)> = None;
    let mut seen = BTreeSet::new();
    let passes = r.max_passes.max(1);
    for pass in 0..passes {
        if !seen.insert(order.clone()) || (pass > 0 && c.is_cancelled()) {
            break;
        }
        let mut shapes = base.clone();
        let mut done = BTreeMap::new();
        let mut failed = Vec::new();
        for (i, &n) in order.iter().enumerate() {
            let routed = if c.is_cancelled() {
                Err("cancelled".to_string())
            } else {
                route_net(&g, &shapes, n, &rules[n], r.via_cost, c)
            };
            match routed {
                Ok((ts, vs)) => {
                    for t in &ts {
                        if let (Seg::Line { a, b }, Some(l)) =
                            (&t.seg, g.cu.iter().position(|l| *l == t.layer))
                        {
                            shapes.push(track_shape(*a, *b, l, t, rules[n].clearance));
                        }
                    }
                    shapes.extend(
                        vs.iter()
                            .map(|v| via_shape(v, g.cu.len(), rules[n].clearance)),
                    );
                    done.insert(n, (ts, vs));
                }
                Err(e) => failed.push((n.clone(), e)),
            }
            progress((pass as f32 + (i + 1) as f32 / order.len() as f32) / passes as f32);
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

    // DRC has the last word: nets are added one by one, and those that violate a rule are dropped.
    let mut checked = p.clone();
    for (n, (ts, vs)) in done {
        let mut trial = checked.clone();
        if let Some(b) = &mut trial.board {
            for t in &ts {
                b.tracks.insert(TrackId::new(), t.clone());
            }
            for v in &vs {
                b.vias.insert(ViaId::new(), v.clone());
            }
        }
        let drc = Drc::new(&trial);
        let bad = ts
            .iter()
            .map(Copper::Track)
            .chain(vs.iter().map(Copper::Via))
            .flat_map(|x| drc.clearance(x))
            .find(|f| f.severity == Severity::Error);
        if let Some(f) = bad {
            res.failed.push((n.clone(), format!("DRC: {}", f.message)));
            continue;
        }
        checked = trial;
        res.tracks.extend(ts);
        res.vias.extend(vs);
    }
    progress(1.0);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    const TWO: &[LayerId] = &[F_CU, B_CU];

    /// (net, x mm, y mm, width mm, height mm, layers)
    fn board(pads: &[(&str, f64, f64, f64, f64, &[LayerId])]) -> Project {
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
}
