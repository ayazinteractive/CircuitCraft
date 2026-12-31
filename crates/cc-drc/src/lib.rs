//! The single owner of the clearance rule.
use cc_geom::{cross, dist, dist_pt_seg, dist_seg_seg, in_ring, ops, place};
use cc_model::*;
use rstar::{
    AABB, RTree,
    primitives::{GeomWithData, Rectangle},
};
use std::collections::{BTreeMap, HashMap};

mod area;
mod art;
mod courtyard;
pub mod impedance;
mod nets;
mod print;
mod teardrop;
mod thermal;
use area::{Area, Solid, Spots, strictest};
pub use art::{Art, art};
pub use cc_fab::common::{bare_hole, drilled};
pub use nets::{PAIR_FANOUT, PAIR_GAP_TOLERANCE, PAIR_UNCOUPLED};
pub use print::{SILK_HEIGHT, SILK_PEN};
pub use teardrop::TEARDROP;
pub use thermal::THERMAL_GAP;

/// Floating-point margin: the exact limit passes, 1 nm less fails.
const EPS: f64 = 1e-3;
/// Least material that must stay between the edges of two holes.
pub const HOLE_GAP: Nm = Nm(250_000);

#[derive(Clone, Copy, Debug)]
pub enum Copper<'a> {
    Track(&'a Track),
    Via(&'a Via),
    Pad(FootprintId, &'a str),
}

/// Core (point, polyline or closed polygon) + radius.
struct Shape {
    pts: Vec<Pt>,
    closed: bool,
    r: f64,
    /// Copper layers: 0 (F_CU) ..= 31 (B_CU).
    mask: u32,
    net: Option<NetName>,
    lo: [f64; 2],
    hi: [f64; 2],
}
impl Shape {
    fn new(pts: Vec<Pt>, closed: bool, r: f64, mask: u32, net: Option<NetName>) -> Self {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in &pts {
            for (i, v) in [p.x.0 as f64, p.y.0 as f64].into_iter().enumerate() {
                lo[i] = lo[i].min(v - r);
                hi[i] = hi[i].max(v + r);
            }
        }
        Shape {
            pts,
            closed,
            r,
            mask,
            net,
            lo,
            hi,
        }
    }
    fn edges(&self) -> impl Iterator<Item = (Pt, Pt)> + '_ {
        let n = self.pts.len();
        let count = if self.closed || n == 1 {
            n
        } else {
            n.max(1) - 1
        };
        (0..count).map(move |i| (self.pts[i], self.pts[(i + 1) % n]))
    }
    /// Copper-to-copper distance; 0 or less means contact.
    fn gap(&self, o: &Shape) -> f64 {
        let r = self.r + o.r;
        if let ([a], [b]) = (&self.pts[..], &o.pts[..]) {
            return dist(*a, *b) - r;
        }
        let inside =
            |s: &Shape, t: &Shape| s.closed && t.pts.first().is_some_and(|p| in_ring(*p, &s.pts));
        if inside(self, o) || inside(o, self) {
            return -r;
        }
        self.edges()
            .map(|(a, b)| o.seg_dist(a, b))
            .fold(f64::MAX, f64::min)
            - r
    }
    fn seg_dist(&self, a: Pt, b: Pt) -> f64 {
        self.edges()
            .map(|(c, d)| {
                if a == b {
                    dist_pt_seg(a, c, d)
                } else if c == d {
                    dist_pt_seg(c, a, b)
                } else {
                    dist_seg_seg(a, b, c, d)
                }
            })
            .fold(f64::MAX, f64::min)
    }
    fn center(&self) -> Pt {
        mid(self.lo, self.hi)
    }
    /// Centre of the intersection of two boxes (of the gap if they are apart).
    fn meet(&self, lo: [f64; 2], hi: [f64; 2]) -> Pt {
        mid(
            [self.lo[0].max(lo[0]), self.lo[1].max(lo[1])],
            [self.hi[0].min(hi[0]), self.hi[1].min(hi[1])],
        )
    }
    /// Does the copper enter the polygon? Touching the edge is not entering.
    fn enters(&self, area: &Shape) -> bool {
        if (0..2).any(|i| self.lo[i] > area.hi[i] || self.hi[i] < area.lo[i]) {
            return false;
        }
        let gap = self.gap(area);
        // For a polygon without a radius, distance cannot tell touching from overlapping: check the area of the intersection.
        gap < -EPS
            || (gap <= EPS && self.closed && self.r == 0.0 && {
                let poly = |s: &Shape| {
                    [Poly {
                        outer: s.pts.clone(),
                        holes: vec![],
                    }]
                };
                let me = poly(self);
                !ops::difference(&me, &ops::difference(&me, &poly(area))).is_empty()
            })
    }
}
fn corners(a: Pt, b: Pt) -> ([f64; 2], [f64; 2]) {
    let f = |v: Nm| v.0 as f64;
    (
        [f(a.x.min(b.x)), f(a.y.min(b.y))],
        [f(a.x.max(b.x)), f(a.y.max(b.y))],
    )
}
fn ring_edges(v: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    (0..v.len()).map(|i| (v[i], v[(i + 1) % v.len()]))
}
fn mid(lo: [f64; 2], hi: [f64; 2]) -> Pt {
    Pt::new(
        ((lo[0] + hi[0]) / 2.0).round() as i64,
        ((lo[1] + hi[1]) / 2.0).round() as i64,
    )
}
fn bit(l: LayerId) -> u32 {
    1u32.checked_shl(u32::from(l.0)).unwrap_or(0)
}

/// The first point is repeated at the end.
fn circle(c: Pt, r: Nm) -> Vec<Pt> {
    let at = |x, y| c + Pt::new(x, y);
    let (a, b) = (at(r.0, 0), at(-r.0, 0));
    let mut out = flatten(&Seg::Arc {
        a,
        mid: at(0, r.0),
        b,
    });
    out.pop();
    out.extend(flatten(&Seg::Arc {
        a: b,
        mid: at(0, -r.0),
        b: a,
    }));
    out
}

fn track_shape(t: &Track) -> Shape {
    let r = t.width.0 as f64 / 2.0;
    Shape::new(flatten(&t.seg), false, r, bit(t.layer), t.net.clone())
}
fn via_shape(v: &Via) -> Shape {
    let (a, b) = (v.from.min(v.to).0, v.from.max(v.to).0);
    let mask = (a..=b.min(31)).fold(0, |m, l| m | bit(LayerId(l)));
    Shape::new(
        vec![v.at],
        false,
        v.size.0 as f64 / 2.0,
        mask,
        v.net.clone(),
    )
}
fn pad_shape(f: &Placed, p: &Pad) -> Shape {
    // Copper keeps away from a bare hole whatever its net.
    if let Some(d) = p.drill.as_ref().filter(|_| bare_hole(p)) {
        let mut hole = hole_shape(f, p, d);
        hole.net = None;
        return hole;
    }
    copper_shape(f, p)
}
fn copper_shape(f: &Placed, p: &Pad) -> Shape {
    let (hx, hy) = (p.size.x.0 / 2, p.size.y.0 / 2);
    let rect = |r: i64| {
        let (x, y) = (hx - r, hy - r);
        vec![
            Pt::new(-x, -y),
            Pt::new(x, -y),
            Pt::new(x, y),
            Pt::new(-x, y),
        ]
    };
    let (pts, closed, r) = match &p.shape {
        PadShape::Round if p.size.x == p.size.y => {
            (vec![Pt::default()], false, p.size.x.0 as f64 / 2.0)
        }
        PadShape::Round | PadShape::Oval => {
            let d = p.size.x.0.min(p.size.y.0);
            let e = Pt::new((p.size.x.0 - d) / 2, (p.size.y.0 - d) / 2);
            (vec![Pt::default() - e, e], false, d as f64 / 2.0)
        }
        PadShape::RoundRect { radius } => {
            let r = radius.0.clamp(0, hx.min(hy).max(0));
            (rect(r), true, r as f64)
        }
        PadShape::Polygon(v) if !v.is_empty() => (v.clone(), true, 0.0),
        PadShape::Rect | PadShape::Polygon(_) => (rect(0), true, 0.0),
    };
    let pts = pts
        .into_iter()
        .map(|q| place(place(q, p.at, p.rot, false), f.at, f.rot, f.back))
        .collect();
    let mask = if p.drill.is_some() {
        u32::MAX
    } else {
        p.layers.iter().fold(0, |m, l| {
            m | match *l {
                F_CU if f.back => bit(B_CU),
                B_CU if f.back => bit(F_CU),
                l => bit(l),
            }
        })
    };
    Shape::new(pts, closed, r, mask, f.nets.get(&p.number).cloned())
}

/// `hi` wins where it is set, `lo` fills the gaps.
fn merge(hi: &Limits, lo: &Limits) -> Limits {
    Limits {
        clearance: hi.clearance.or(lo.clearance),
        width: hi.width.or(lo.width),
        via: hi.via.or(lo.via),
        annular: hi.annular.or(lo.annular),
        pair_gap: hi.pair_gap.or(lo.pair_gap),
        length: hi.length.or(lo.length),
        mask: hi.mask.or(lo.mask),
    }
}
fn finding(code: &str, message: String, at: Pt, subjects: Vec<Item>) -> Finding {
    Finding {
        code: code.into(),
        severity: Severity::Error,
        message,
        at: Some(at),
        subjects,
    }
}

/// Pad hole; covers oval holes too.
fn hole_shape(f: &Placed, p: &Pad, d: &Drill) -> Shape {
    copper_shape(f, &drilled(p, d))
}

type Node = GeomWithData<Rectangle<[f64; 2]>, usize>;
/// Edge of a fill: index in `Pours::list`, polygon in that fill, both ends.
type EdgeNode = GeomWithData<Rectangle<[f64; 2]>, (usize, usize, Pt, Pt)>;

/// Copper of the filled zones; each (zone, layer) is one index.
struct Pours<'a> {
    list: Vec<(ZoneId, u32, &'a Option<NetName>, &'a [Poly])>,
    /// The box around each of them: most are teardrops, far from nearly everything.
    bounds: Vec<([f64; 2], [f64; 2])>,
    tree: RTree<EdgeNode>,
}
impl<'a> Pours<'a> {
    fn new(b: &'a Board) -> Self {
        let list: Vec<_> = b
            .zones
            .iter()
            .filter(|(_, z)| !z.keepout && z.filled_at.is_some())
            .flat_map(|(id, z)| {
                z.fill
                    .iter()
                    .map(move |(l, polys)| (*id, bit(*l), &z.net, &polys[..]))
            })
            .collect();
        let mut nodes = Vec::new();
        for (k, (_, _, _, polys)) in list.iter().enumerate() {
            let rings = polys.iter().enumerate().flat_map(|(j, p)| {
                let all = std::iter::once(&p.outer).chain(&p.holes);
                all.map(move |r| (j, r))
            });
            for (j, ring) in rings {
                nodes.extend(ring_edges(ring).map(|(a, b)| {
                    let (lo, hi) = corners(a, b);
                    EdgeNode::new(Rectangle::from_corners(lo, hi), (k, j, a, b))
                }));
            }
        }
        let bounds = list.iter().map(|(_, _, _, polys)| {
            let corners = polys.iter().flat_map(|p| &p.outer);
            corners.fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| {
                let (x, y) = (p.x.0 as f64, p.y.0 as f64);
                ([lo[0].min(x), lo[1].min(y)], [hi[0].max(x), hi[1].max(y)])
            })
        });
        Pours {
            bounds: bounds.collect(),
            list,
            tree: RTree::bulk_load(nodes),
        }
    }
    fn near(
        &self,
        (lo, hi): ([f64; 2], [f64; 2]),
        k: f64,
    ) -> impl Iterator<Item = (usize, usize, Pt, Pt)> + '_ {
        let window = AABB::from_corners([lo[0] - k, lo[1] - k], [hi[0] + k, hi[1] + k]);
        self.tree
            .locate_in_envelope_intersecting(&window)
            .map(|n| n.data)
    }
    /// Could copper of the fill lie closer than `k` to the window?
    fn reaches(&self, fill: usize, (lo, hi): ([f64; 2], [f64; 2]), k: f64) -> bool {
        let (from, to) = self.bounds[fill];
        (0..2).all(|i| lo[i] - k <= to[i] && hi[i] + k >= from[i])
    }
    /// Fills and their polygons whose copper covers p. The even-odd rule leaves holes out by itself.
    fn covering(&self, p: Pt) -> Vec<(usize, usize)> {
        let (x, y) = (p.x.0 as f64, p.y.0 as f64);
        let mut inside: BTreeMap<(usize, usize), bool> = BTreeMap::new();
        for (k, j, a, b) in self.near(([x, y], [f64::MAX, y]), 0.0) {
            if ray_hits(p, a, b) {
                *inside.entry((k, j)).or_default() ^= true;
            }
        }
        inside.into_iter().filter(|e| e.1).map(|e| e.0).collect()
    }
}
/// Does the ray from p towards +x cross ab? Exact integer test.
fn ray_hits(p: Pt, a: Pt, b: Pt) -> bool {
    (a.y > p.y) != (b.y > p.y) && ((cross(a, b, p) > 0) == (b.y > a.y))
}

/// Worst place of a pair: (gap, required, position). The smallest gap is not enough because the rule depends on position.
type Worst<K> = BTreeMap<K, (f64, Nm, Pt)>;
fn record<K: Ord>(worst: &mut Worst<K>, key: K, gap: f64, need: Nm, at: Pt) {
    // A short is worse than any clearance shortfall.
    let rank = |g: f64, n: Nm| (g > EPS, g - n.0 as f64);
    if gap <= EPS || rank(gap, need).1 < -EPS {
        let e = worst.entry(key).or_insert((gap, need, at));
        if rank(gap, need) < rank(e.0, e.1) {
            *e = (gap, need, at);
        }
    }
}
fn copper_finding(
    (gap, need, at): (f64, Nm, Pt),
    a: &Option<NetName>,
    b: &Option<NetName>,
    subjects: Vec<Item>,
) -> Option<Finding> {
    let name = |n: &Option<NetName>| n.as_ref().map_or("-".to_string(), |n| n.0.clone());
    let (a, b) = (name(a), name(b));
    if gap <= EPS {
        let m = format!("Short circuit: {a} and {b}");
        Some(finding("short", m, at, subjects))
    } else if gap + EPS < need.0 as f64 {
        let m = format!(
            "Clearance {:.4} mm, at least {:.4} mm required: {a} and {b}",
            gap / 1e6,
            need.to_mm(),
        );
        Some(finding("clearance", m, at, subjects))
    } else {
        None
    }
}
fn edge_finding((gap, need, at): (f64, Nm, Pt), subjects: Vec<Item>) -> Option<Finding> {
    let m = format!(
        "Distance to board edge {:.4} mm, at least {:.4} mm required",
        gap / 1e6,
        need.to_mm()
    );
    (gap + EPS < need.0 as f64).then(|| finding("edge-clearance", m, at, subjects))
}

pub struct Drc {
    project: Project,
    shapes: Vec<(Item, Shape)>,
    tree: RTree<Node>,
    edges: Vec<(Pt, Pt)>,
    /// A loose end of the board edge. Then there is no inside, and `edges` is empty.
    loose: Option<Pt>,
    keepouts: Vec<(ZoneId, Shape)>,
    /// Net rules, with class rules below them.
    nets: HashMap<NetName, Limits>,
    /// Width and via that only new copper of the net gets.
    soft: HashMap<NetName, Limits>,
    areas: Vec<Area>,
    pairs: Vec<(NetName, NetName, Nm)>,
    /// All-scope rules, with the defaults below them.
    base: Limits,
    /// Margin of the search box: the largest clearance in the project.
    reach: f64,
    /// Every hole on the board; filled in when it is first asked for.
    holes: std::cell::OnceCell<Vec<Shape>>,
}
impl Drc {
    pub fn new(p: &Project) -> Self {
        let mut base = Limits::default();
        let mut nets: HashMap<NetName, Limits> = HashMap::new();
        let mut soft: HashMap<NetName, Limits> = HashMap::new();
        let (mut areas, mut pairs) = (Vec::new(), Vec::new());
        for r in p.rules.values() {
            match &r.scope {
                Scope::All => base = merge(&base, &r.limits),
                Scope::Area(ring) if ring.len() > 2 => areas.push(Area::new(ring, &r.limits)),
                Scope::Area(_) => {}
                Scope::Net(n) => {
                    let e = nets.entry(n.clone()).or_default();
                    *e = merge(e, &r.limits);
                }
                Scope::Pair(a, b) => {
                    pairs.extend(r.limits.clearance.map(|c| (a.clone(), b.clone(), c)))
                }
            }
        }
        for c in p.classes.values() {
            for n in &c.nets {
                let e = nets.entry(n.clone()).or_default();
                *e = merge(e, &c.firm());
                if c.soft_width || c.soft_via {
                    let usual = Limits {
                        width: c.limits.width.filter(|_| c.soft_width),
                        via: c.limits.via.filter(|_| c.soft_via),
                        ..Default::default()
                    };
                    let e = soft.entry(n.clone()).or_default();
                    *e = merge(e, &usual);
                }
            }
        }
        base = merge(
            &base,
            &Limits {
                clearance: Some(Nm(200_000)),
                width: Some((Nm(150_000), Nm(250_000), Nm(5_000_000))),
                via: Some((Nm(800_000), Nm(400_000))),
                annular: Some(Nm(130_000)),
                pair_gap: Some(Nm(200_000)),
                length: None,
                mask: Some(Nm(100_000)),
            },
        );
        let reach = nets
            .values()
            .chain(areas.iter().map(|a| &a.limits))
            .chain([&base])
            .filter_map(|l| l.clearance)
            .chain(pairs.iter().map(|x| x.2))
            .max()
            .unwrap_or_default()
            .0 as f64;

        let (mut shapes, mut edges, mut keepouts) = (Vec::new(), Vec::new(), Vec::new());
        let mut ends: Vec<Pt> = Vec::new();
        if let Some(b) = &p.board {
            for (id, z) in &b.zones {
                if z.keepout && z.outline.len() > 2 {
                    let mask = z.layers.iter().fold(0, |m, l| m | bit(*l));
                    keepouts.push((*id, Shape::new(z.outline.clone(), true, 0.0, mask, None)));
                }
            }
            for (id, t) in &b.tracks {
                shapes.push((Item::Track(*id), track_shape(t)));
            }
            for (id, v) in &b.vias {
                shapes.push((Item::Via(*id), via_shape(v)));
            }
            for (id, f) in &b.footprints {
                for pad in &f.footprint.pads {
                    shapes.push((Item::Pad(*id, pad.number.clone()), pad_shape(f, pad)));
                }
            }
            shapes.extend(art(b).into_iter().map(|a| (a.item.clone(), a.shape())));
            for d in board_edge(b) {
                match &d.kind {
                    DrawingKind::Seg(s) => {
                        let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = s;
                        ends.extend([*a, *b]);
                        edges.extend(flatten(s).windows(2).map(|w| (w[0], w[1])))
                    }
                    DrawingKind::Circle { c, r } => {
                        edges.extend(circle(*c, *r).windows(2).map(|w| (w[0], w[1])))
                    }
                    DrawingKind::Poly(p) => {
                        for ring in std::iter::once(&p.outer).chain(&p.holes) {
                            edges.extend(ring_edges(ring));
                        }
                    }
                    DrawingKind::Text { .. } => {}
                }
            }
        }
        // Ends this close are one corner, as in the outputs.
        // shortcut: compares every end with every other, needs an index for edges of many thousand pieces
        let near = |a: &Pt, b: &Pt| dist(*a, *b) <= 10_000.0;
        let alone = |(i, a): &(usize, &Pt)| {
            let mut others = ends.iter().enumerate().filter(|(k, _)| k != i);
            !others.any(|(_, b)| near(a, b))
        };
        let loose = ends.iter().enumerate().find(alone).map(|x| *x.1);
        if loose.is_some() {
            edges.clear();
        }
        let tree = RTree::bulk_load(
            shapes
                .iter()
                .enumerate()
                .map(|(i, (_, s))| Node::new(Rectangle::from_corners(s.lo, s.hi), i))
                .collect(),
        );
        Drc {
            project: p.clone(),
            shapes,
            tree,
            edges,
            loose,
            keepouts,
            nets,
            soft,
            areas,
            pairs,
            base,
            reach,
            holes: Default::default(),
        }
    }

    /// What would the item collide with if it were on the board? Empty = clean.
    /// Ignores zone fills: they are poured again when the board changes and pull back from the item.
    pub fn clearance(&self, item: Copper) -> Vec<Finding> {
        let one = |s: Shape| {
            let mut out = self.hits(&s, None);
            out.extend(self.keepout_hits(&s, None));
            out
        };
        match item {
            Copper::Track(t) => one(track_shape(t)),
            Copper::Via(v) => one(via_shape(v)),
            Copper::Pad(id, number) => {
                let placed = self
                    .project
                    .board
                    .as_ref()
                    .and_then(|b| b.footprints.get(&id));
                placed
                    .into_iter()
                    .flat_map(|f| f.footprint.pads.iter().map(move |p| (f, p)))
                    .filter(|(_, p)| p.number == number)
                    .flat_map(|(f, p)| {
                        let s = pad_shape(f, p);
                        if bare_hole(p) {
                            self.hits(&s, None)
                        } else {
                            one(s)
                        }
                    })
                    .filter(|f| !f.subjects.contains(&Item::Footprint(id)))
                    .collect()
            }
        }
    }

    /// The errors that a track or a via of the board has with everything but the poured copper.
    pub fn faults(&self, item: &Item) -> Vec<Finding> {
        let Some(b) = &self.project.board else {
            return Vec::new();
        };
        match item {
            Item::Track(id) => {
                let Some(t) = b.tracks.get(id) else {
                    return Vec::new();
                };
                let mut out = self.clearance(Copper::Track(t));
                self.check_width(item, t, &mut out);
                out
            }
            Item::Via(id) => {
                let Some(v) = b.vias.get(id) else {
                    return Vec::new();
                };
                let mut out = self.clearance(Copper::Via(v));
                self.check_size(item, v, &mut out);
                self.check_ring(
                    v.net.as_ref(),
                    v.from,
                    v.at,
                    v.size - v.drill,
                    item,
                    &mut out,
                );
                let hole = via_shape(&Via {
                    size: v.drill,
                    ..v.clone()
                });
                let gap = HOLE_GAP.0 as f64;
                let near = |(i, o): &(Item, Shape)| {
                    i != item && hole.mask & o.mask != 0 && hole.gap(o) + EPS < gap
                };
                out.extend(holes(b).into_iter().filter(near).map(|(other, _)| {
                    let m = format!(
                        "The hole is closer than {} mm to another one",
                        HOLE_GAP.to_mm()
                    );
                    finding("hole-to-hole", m, v.at, vec![item.clone(), other])
                }));
                out
            }
            _ => Vec::new(),
        }
    }
    /// `own`: its index on the board; if given, each pair is reported once.
    /// The item itself is skipped because it has the same net (or both have none).
    fn hits(&self, s: &Shape, own: Option<usize>) -> Vec<Finding> {
        let mut out = Vec::new();
        if s.mask == 0 || s.pts.is_empty() {
            return out;
        }
        let k = self.reach;
        let window = AABB::from_corners([s.lo[0] - k, s.lo[1] - k], [s.hi[0] + k, s.hi[1] + k]);
        let subjects = |other: Option<&Item>| -> Vec<Item> {
            let me = own.map(|i| self.shapes[i].0.clone());
            me.into_iter().chain(other.cloned()).collect()
        };
        for node in self.tree.locate_in_envelope_intersecting(&window) {
            let (item, o) = &self.shapes[node.data];
            if own.is_some_and(|i| node.data <= i) || s.mask & o.mask == 0 || s.net == o.net {
                continue;
            }
            // Copper drawn in a footprint may join its own pads: that is what a net tie is.
            let same_part = |i: usize| match (&self.shapes[i].0, item) {
                (Item::Footprint(a), Item::Pad(b, _) | Item::Footprint(b))
                | (Item::Pad(a, _), Item::Footprint(b)) => a == b,
                _ => false,
            };
            if own.is_some_and(same_part) {
                continue;
            }
            let gap = s.gap(o);
            if gap >= k {
                continue;
            }
            let spots = self.spots(s.net.as_ref(), o.net.as_ref());
            let mut worst = Worst::new();
            record(&mut worst, (), gap, spots.floor(), s.meet(o.lo, o.hi));
            for (gap, need, at) in
                self.region_gaps(&spots, &Solid::Shape(s), &Solid::Shape(o), true)
            {
                record(&mut worst, (), gap, need, at);
            }
            out.extend(
                worst
                    .into_values()
                    .filter_map(|w| copper_finding(w, &s.net, &o.net, subjects(Some(item)))),
            );
        }
        if let Some(gap) = self.edge_gap(s) {
            let spots = self.spots(s.net.as_ref(), None);
            let mut worst = Worst::new();
            record(&mut worst, (), gap, spots.floor(), s.center());
            // For the board edge, only the place of the copper counts.
            let edges = Solid::Edges(&self.edges);
            for (gap, need, at) in self.region_gaps(&spots, &Solid::Shape(s), &edges, false) {
                record(&mut worst, (), gap, need, at);
            }
            out.extend(
                worst
                    .into_values()
                    .filter_map(|w| edge_finding(w, subjects(None))),
            );
        }
        out
    }

    /// Does the via keep every clearance and the hole spacing, and stay off all pads?
    /// Like `clearance` it ignores zone fills.
    pub fn room_for_via(&self, v: &Via) -> bool {
        let s = via_shape(v);
        let window = AABB::from_corners(s.lo, s.hi);
        let on_pad = self
            .tree
            .locate_in_envelope_intersecting(&window)
            .map(|n| &self.shapes[n.data])
            .any(|(i, o)| matches!(i, Item::Pad(..)) && s.mask & o.mask != 0 && s.gap(o) <= EPS);
        if on_pad || !self.clearance(Copper::Via(v)).is_empty() {
            return false;
        }
        let hole = via_shape(&Via {
            size: v.drill,
            ..v.clone()
        });
        let holes = self.holes.get_or_init(|| {
            let b = self.project.board.as_ref();
            b.map(|b| holes(b).into_iter().map(|h| h.1).collect())
                .unwrap_or_default()
        });
        holes
            .iter()
            .all(|o| hole.mask & o.mask == 0 || hole.gap(o) + EPS >= HOLE_GAP.0 as f64)
    }

    fn keepout_hits(&self, s: &Shape, item: Option<&Item>) -> Vec<Finding> {
        self.keepouts
            .iter()
            .filter(|(_, k)| s.mask & k.mask != 0 && s.enters(k))
            .map(|(id, k)| {
                let subjects = item.cloned().into_iter().chain([Item::Zone(*id)]);
                let m = "Copper inside a keepout zone".to_string();
                finding("keepout", m, s.meet(k.lo, k.hi), subjects.collect())
            })
            .collect()
    }

    fn on_board(&self, p: Pt) -> bool {
        self.edges.iter().filter(|e| ray_hits(p, e.0, e.1)).count() % 2 == 1
    }

    /// Distance to the board edge; 0 outside the board. None if no edge is drawn.
    fn edge_gap(&self, s: &Shape) -> Option<f64> {
        let p = *s.pts.first()?;
        let d = self
            .edges
            .iter()
            .map(|&(a, b)| s.seg_dist(a, b))
            .fold(f64::MAX, f64::min);
        (!self.edges.is_empty()).then(|| {
            if self.on_board(p) {
                (d - s.r).max(0.0)
            } else {
                0.0
            }
        })
    }

    fn pair_clearance(&self, a: Option<&NetName>, b: Option<&NetName>) -> Option<Nm> {
        let (a, b) = (a?, b?);
        let same = |p: &&(NetName, NetName, Nm)| (&p.0, &p.1) == (a, b) || (&p.0, &p.1) == (b, a);
        self.pairs.iter().find(same).map(|p| p.2)
    }

    /// Clearance these two nets must keep if both are at point `at`.
    pub fn need(&self, a: Option<&NetName>, b: Option<&NetName>, at: Pt) -> Nm {
        if let Some(c) = self.pair_clearance(a, b) {
            return c;
        }
        let one = |n| self.limits_for(n, F_CU, at).clearance.unwrap_or_default();
        one(a).max(one(b))
    }

    /// The limits outside every area, net and class, with the defaults filled in.
    pub fn board_limits(&self) -> &Limits {
        &self.base
    }
    /// Every field is set on return (with defaults); `length` has no default. Where areas overlap, the strictest holds.
    /// The preferred width and the via are what new copper gets, so they may be larger than what `check` asks for.
    pub fn limits_for(&self, net: Option<&NetName>, _layer: LayerId, at: Pt) -> Limits {
        let mut out = self.allowed(net, at);
        // Only a value of the net itself or of an earlier class goes before the usual one of its class.
        let own = |n| (self.soft.get(n), self.nets.get(n));
        if let Some((Some(usual), firm)) = net.map(own) {
            if let (Some(u), Some(w)) = (usual.width, &mut out.width)
                && firm.is_none_or(|f| f.width.is_none())
            {
                w.1 = u.1.clamp(w.0, w.2);
            }
            if let (Some(u), Some(v)) = (usual.via, &mut out.via)
                && firm.is_none_or(|f| f.via.is_none())
            {
                *v = (v.0.max(u.0), v.1.max(u.1));
            }
        }
        out
    }
    /// What copper of this net is checked with at this place.
    fn allowed(&self, net: Option<&NetName>, at: Pt) -> Limits {
        let own = net.and_then(|n| self.nets.get(n)).cloned();
        let area = self
            .areas
            .iter()
            .filter(|a| in_ring(at, &a.ring))
            .fold(Limits::default(), |l, a| strictest(&l, &a.limits));
        merge(&merge(&own.unwrap_or_default(), &area), &self.base)
    }

    pub fn check(&self, cancel: &Cancel) -> Vec<Finding> {
        art::merge_findings(self.check_all(cancel))
    }
    fn check_all(&self, cancel: &Cancel) -> Vec<Finding> {
        let mut out = Vec::new();
        if let Some(at) = self.loose {
            let m = "The board edge is not closed here, so distances to it are not checked";
            out.push(finding("open-edge", m.into(), at, vec![]));
        }
        for (i, (_, s)) in self.shapes.iter().enumerate() {
            if cancel.is_cancelled() {
                return out;
            }
            out.extend(self.hits(s, Some(i)));
        }
        let Some(b) = &self.project.board else {
            return out;
        };
        self.check_keepouts(b, &mut out);
        self.check_pours(b, cancel, &mut out);
        check_holes(b, cancel, &mut out);
        courtyard::check(b, cancel, &mut out);
        self.check_pairs(cancel, &mut out);
        self.check_lengths(b, &mut out);
        self.check_print(b, cancel, &mut out);
        if cancel.is_cancelled() {
            return out;
        }
        for (id, v) in &b.vias {
            self.check_size(&Item::Via(*id), v, &mut out);
        }
        for (id, t) in &b.tracks {
            self.check_width(&Item::Track(*id), t, &mut out);
        }
        for (id, v) in &b.vias {
            let (net, item) = (v.net.as_ref(), Item::Via(*id));
            self.check_ring(net, v.from, v.at, v.size - v.drill, &item, &mut out);
        }
        for (id, f) in &b.footprints {
            for p in &f.footprint.pads {
                if let Some(d) = p.drill.as_ref().filter(|d| d.plated) {
                    let diff = (p.size.x - d.size.x).min(p.size.y - d.size.y);
                    let at = place(p.at, f.at, f.rot, f.back);
                    let item = Item::Pad(*id, p.number.clone());
                    let net = f.nets.get(&p.number);
                    self.check_ring(net, F_CU, at, diff, &item, &mut out);
                }
            }
        }
        out
    }

    fn check_size(&self, item: &Item, v: &Via, out: &mut Vec<Finding>) {
        if let Some((size, drill)) = self.allowed(v.net.as_ref(), v.at).via
            && (v.size < size || v.drill < drill)
        {
            let m = format!(
                "Via {} / {} mm (size / drill), at least {} / {} mm required",
                v.size.to_mm(),
                v.drill.to_mm(),
                size.to_mm(),
                drill.to_mm()
            );
            out.push(finding("via-size", m, v.at, vec![item.clone()]));
        }
    }
    fn check_width(&self, item: &Item, t: &Track, out: &mut Vec<Finding>) {
        let s = track_shape(t);
        if let Some((min, _, max)) = self.width_for(t.net.as_ref(), &s)
            && (t.width < min || t.width > max)
        {
            let m = format!(
                "Track width {} mm, allowed {} - {} mm",
                t.width.to_mm(),
                min.to_mm(),
                max.to_mm()
            );
            out.push(finding("track-width", m, s.center(), vec![item.clone()]));
        }
    }
    fn check_ring(
        &self,
        net: Option<&NetName>,
        layer: LayerId,
        at: Pt,
        diff: Nm,
        item: &Item,
        out: &mut Vec<Finding>,
    ) {
        if let Some(min) = self.limits_for(net, layer, at).annular
            && diff.0 < 2 * min.0
        {
            let m = format!(
                "Annular ring {} mm, at least {} mm required",
                diff.to_mm() / 2.0,
                min.to_mm()
            );
            out.push(finding("annular-ring", m, at, vec![item.clone()]));
        }
    }

    fn check_keepouts(&self, b: &Board, out: &mut Vec<Finding>) {
        if self.keepouts.is_empty() {
            return;
        }
        for (item, s) in &self.shapes {
            // Pads are handled one by one below: of two pads with the same number, one may be a bare hole.
            if !matches!(item, Item::Pad(..)) {
                out.extend(self.keepout_hits(s, Some(item)));
            }
        }
        for (id, f) in &b.footprints {
            for p in f.footprint.pads.iter().filter(|p| !bare_hole(p)) {
                let item = Item::Pad(*id, p.number.clone());
                out.extend(self.keepout_hits(&pad_shape(f, p), Some(&item)));
            }
        }
    }

    fn check_pours(&self, b: &Board, cancel: &Cancel, out: &mut Vec<Finding>) {
        let mut drops = Vec::new();
        for (id, z) in &b.zones {
            if !z.keepout && z.filled_at.is_none() && z.priority >= TEARDROP {
                drops.push(Item::Zone(*id));
            } else if !z.keepout && z.filled_at.is_none() {
                out.push(Finding {
                    severity: Severity::Warning,
                    ..finding(
                        "zone-unfilled",
                        "Zone is not filled or its fill is stale; its copper was not checked. Refill the zone".into(),
                        Shape::new(z.outline.clone(), true, 0.0, 0, None).center(),
                        vec![Item::Zone(*id)],
                    )
                });
            }
        }
        // One line for all of them: a board can have hundreds.
        if let Some(Item::Zone(id)) = drops.first() {
            let at = b.zones[id].outline.first().copied().unwrap_or_default();
            let m = format!(
                "{} teardrop(s) are not filled or stale; their copper was not checked. Refill the zones",
                drops.len()
            );
            out.push(Finding {
                severity: Severity::Warning,
                ..finding("zone-unfilled", m, at, drops)
            });
        }
        let pours = Pours::new(b);
        if pours.list.is_empty() {
            return;
        }
        let mut contacts: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
        for (i, (item, s)) in self.shapes.iter().enumerate() {
            if cancel.is_cancelled() {
                return;
            }
            let Some(&first) = s.pts.first() else {
                continue;
            };
            let foreign = |k: usize| {
                let (_, mask, net, _) = pours.list[k];
                s.mask & mask != 0 && s.net != *net
            };
            let same = |k: usize| s.net.is_some() && s.mask & pours.list[k].1 != 0 && !foreign(k);
            let near = |k: &usize| foreign(*k) && pours.reaches(*k, (s.lo, s.hi), self.reach);
            let spots: BTreeMap<usize, Spots> = (0..pours.list.len())
                .filter(near)
                .map(|k| (k, self.spots(s.net.as_ref(), pours.list[k].2.as_ref())))
                .collect();
            let floor = |k: &usize| spots.get(k).map_or(Nm(0), Spots::floor);
            // Nothing further away than the largest clearance of these nets is a finding.
            let reach = spots.keys().map(floor).max().unwrap_or_default().0 as f64;
            let mut worst = Worst::new();
            let mut touched = std::collections::BTreeSet::new();
            for (k, j) in pours.covering(first) {
                if foreign(k) {
                    record(&mut worst, k, -s.r, floor(&k), first);
                } else if same(k) {
                    touched.insert((k, j));
                }
            }
            for (k, j, a, b) in pours.near((s.lo, s.hi), reach) {
                if !foreign(k) && (!same(k) || touched.contains(&(k, j))) {
                    continue;
                }
                let covered = s.closed && in_ring(a, &s.pts);
                let gap = if covered { 0.0 } else { s.seg_dist(a, b) } - s.r;
                if same(k) {
                    if gap <= EPS {
                        touched.insert((k, j));
                    }
                    continue;
                }
                if gap <= reach {
                    let (lo, hi) = corners(a, b);
                    let at = s.meet(lo, hi);
                    record(&mut worst, k, gap, floor(&k), at);
                }
            }
            for (&k, spots) in &spots {
                let fill = Solid::Fill(&pours, k);
                for (gap, need, at) in self.region_gaps(spots, &Solid::Shape(s), &fill, true) {
                    record(&mut worst, k, gap, need, at);
                }
            }
            for piece in touched {
                contacts.entry(piece).or_default().push(i);
            }
            out.extend(worst.into_iter().filter_map(|(k, w)| {
                let (id, _, net, _) = pours.list[k];
                copper_finding(w, &s.net, net, vec![item.clone(), Item::Zone(id)])
            }));
        }
        self.check_thermals(&pours, &contacts, cancel, out);

        let foreign = |i: usize, k: usize| {
            let ((_, m, n, _), (_, l, o, _)) = (pours.list[i], pours.list[k]);
            m & l != 0 && n != o
        };
        let net = |k: usize| pours.list[k].2.as_ref();
        // For each fill the foreign ones that come near it, with what they have to keep.
        let pairs: Vec<BTreeMap<usize, Spots>> = (0..pours.list.len())
            .map(|i| {
                let near =
                    |k: &usize| foreign(i, *k) && pours.reaches(*k, pours.bounds[i], self.reach);
                let later = (i + 1..pours.list.len()).filter(near);
                later.map(|k| (k, self.spots(net(i), net(k)))).collect()
            })
            .collect();
        let floors: Vec<BTreeMap<usize, Nm>> = pairs
            .iter()
            .map(|m| m.iter().map(|(k, s)| (*k, s.floor())).collect())
            .collect();
        let reach: Vec<f64> = floors
            .iter()
            .map(|m| m.values().max().map_or(0.0, |v| v.0 as f64))
            .collect();
        let edge_need: Vec<Nm> = (0..pours.list.len())
            .map(|k| self.spots(net(k), None).floor())
            .collect();
        let mut worst = Worst::new();
        let mut edge = Worst::new();
        for (i, (_, _, _, polys)) in pours.list.iter().enumerate() {
            for poly in *polys {
                let Some(&p) = poly.outer.first() else {
                    continue;
                };
                for (k, _) in pours.covering(p) {
                    if foreign(i, k) {
                        record(&mut worst, (i.min(k), i.max(k)), 0.0, Nm(0), p);
                    }
                }
                if !self.edges.is_empty() && !self.on_board(p) {
                    record(&mut edge, i, 0.0, edge_need[i], p);
                }
            }
        }
        for node in pours.tree.iter() {
            if cancel.is_cancelled() {
                return;
            }
            let (i, _, a, b) = node.data;
            if floors[i].is_empty() {
                continue;
            }
            for (k, _, c, d) in pours.near(corners(a, b), reach[i]) {
                let Some(&need) = floors[i].get(&k) else {
                    continue;
                };
                let gap = dist_seg_seg(a, b, c, d);
                if gap <= reach[i] {
                    let (lo, hi) = corners(c, d);
                    let at = Shape::new(vec![a, b], false, 0.0, 0, None).meet(lo, hi);
                    record(&mut worst, (i, k), gap, need, at);
                }
            }
        }
        for &(a, b) in &self.edges {
            if cancel.is_cancelled() {
                return;
            }
            // A cutout in the middle of a fill is far from the fill's edge but still inside the copper.
            for (k, _) in pours.covering(a) {
                record(&mut edge, k, 0.0, edge_need[k], a);
            }
            for (k, _, c, d) in pours.near(corners(a, b), self.reach) {
                let gap = dist_seg_seg(a, b, c, d);
                if gap <= self.reach {
                    let (lo, hi) = corners(c, d);
                    let at = Shape::new(vec![a, b], false, 0.0, 0, None).meet(lo, hi);
                    record(&mut edge, k, gap, edge_need[k], at);
                }
            }
        }
        for (i, pairs) in pairs.iter().enumerate() {
            if cancel.is_cancelled() {
                return;
            }
            let fill = Solid::Fill(&pours, i);
            let edges = Solid::Edges(&self.edges);
            for (gap, need, at) in self.region_gaps(&self.spots(net(i), None), &fill, &edges, false)
            {
                record(&mut edge, i, gap, need, at);
            }
            for (&k, spots) in pairs {
                let other = Solid::Fill(&pours, k);
                for (gap, need, at) in self.region_gaps(spots, &fill, &other, true) {
                    record(&mut worst, (i, k), gap, need, at);
                }
            }
        }
        out.extend(worst.into_iter().filter_map(|((i, k), w)| {
            let ((a, _, n, _), (b, _, o, _)) = (pours.list[i], pours.list[k]);
            copper_finding(w, n, o, vec![Item::Zone(a), Item::Zone(b)])
        }));
        out.extend(
            edge.into_iter()
                .filter_map(|(k, w)| edge_finding(w, vec![Item::Zone(pours.list[k].0)])),
        );
    }
}

fn holes(b: &Board) -> Vec<(Item, Shape)> {
    let mut holes: Vec<(Item, Shape)> = Vec::new();
    for (id, v) in &b.vias {
        let hole = Via {
            size: v.drill,
            ..v.clone()
        };
        holes.push((Item::Via(*id), via_shape(&hole)));
    }
    for (id, f) in &b.footprints {
        for p in &f.footprint.pads {
            if let Some(d) = &p.drill {
                holes.push((Item::Pad(*id, p.number.clone()), hole_shape(f, p, d)));
            }
        }
    }
    holes
}
fn check_holes(b: &Board, cancel: &Cancel, out: &mut Vec<Finding>) {
    let holes = holes(b);
    let nodes = holes.iter().enumerate();
    let tree = RTree::bulk_load(
        nodes
            .map(|(i, (_, s))| Node::new(Rectangle::from_corners(s.lo, s.hi), i))
            .collect(),
    );
    let k = HOLE_GAP.0 as f64;
    for (i, (item, s)) in holes.iter().enumerate() {
        if cancel.is_cancelled() {
            return;
        }
        let window = AABB::from_corners([s.lo[0] - k, s.lo[1] - k], [s.hi[0] + k, s.hi[1] + k]);
        for node in tree.locate_in_envelope_intersecting(&window) {
            let (other, o) = &holes[node.data];
            // Blind/buried holes with no layer in common do not touch.
            if node.data <= i || s.mask & o.mask == 0 {
                continue;
            }
            let gap = s.gap(o);
            if gap + EPS < k {
                let m = format!(
                    "Hole-to-hole distance {:.4} mm, at least {} mm required",
                    gap.max(0.0) / 1e6,
                    HOLE_GAP.to_mm()
                );
                let subjects = vec![item.clone(), other.clone()];
                out.push(finding("hole-to-hole", m, s.meet(o.lo, o.hi), subjects));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn net(s: &str) -> Option<NetName> {
        Some(NetName(s.into()))
    }
    fn track(n: &str, a: Pt, b: Pt) -> Track {
        Track {
            net: net(n),
            layer: F_CU,
            width: Nm(200_000),
            seg: Seg::Line { a, b },
            locked: false,
        }
    }
    fn via(n: &str, at: Pt) -> Via {
        Via {
            net: net(n),
            at,
            size: Nm(800_000),
            drill: Nm(400_000),
            from: F_CU,
            to: B_CU,
            locked: false,
            finish: Default::default(),
        }
    }
    /// Track A from (0,0) to (10 mm,0), on a 40 mm square board.
    fn project() -> Project {
        let q = 20_000_000;
        let mut b = Board::default();
        b.tracks.insert(
            TrackId(1),
            track("A", Pt::new(0, 0), Pt::new(10_000_000, 0)),
        );
        b.outline.push(Drawing {
            layer: EDGE,
            width: Nm(0),
            kind: DrawingKind::Poly(Poly {
                outer: vec![
                    Pt::new(-q, -q),
                    Pt::new(q, -q),
                    Pt::new(q, q),
                    Pt::new(-q, q),
                ],
                holes: vec![],
            }),
        });
        Project {
            board: Some(b),
            ..Default::default()
        }
    }
    fn codes(f: Vec<Finding>) -> Vec<String> {
        f.into_iter().map(|f| f.code).collect()
    }
    fn limits(c: i64) -> Limits {
        Limits {
            clearance: Some(Nm(c)),
            ..Default::default()
        }
    }

    #[test]
    fn track_and_via_boundary() {
        let d = Drc::new(&project());
        let t = |n, y| {
            codes(d.clearance(Copper::Track(&track(
                n,
                Pt::new(0, y),
                Pt::new(9_000_000, y),
            ))))
        };
        assert!(t("B", 400_000).is_empty());
        assert_eq!(t("B", 399_999), ["clearance"]);
        assert_eq!(t("B", 200_000), ["short"]);
        assert!(t("A", 0).is_empty());
        let v = |y| codes(d.clearance(Copper::Via(&via("B", Pt::new(5_000_000, y)))));
        assert!(v(700_000).is_empty());
        assert_eq!(v(699_999), ["clearance"]);
        let mut back = track(
            "B",
            Pt::new(5_000_000, -1_000_000),
            Pt::new(5_000_000, 1_000_000),
        );
        assert_eq!(codes(d.clearance(Copper::Track(&back))), ["short"]);
        back.layer = B_CU;
        assert!(d.clearance(Copper::Track(&back)).is_empty());
    }

    #[test]
    fn rotated_pad_and_back_side() {
        let mut p = project();
        let pad = Pad {
            margin: Default::default(),
            number: "1".into(),
            at: Pt::new(0, 0),
            rot: Angle(90_000),
            size: Pt::new(2_000_000, 1_000_000),
            shape: PadShape::Rect,
            drill: None,
            layers: vec![F_CU],
        };
        // Once rotated, the half length in y is 1 mm: 1 + 0.2 + 0.1 = 1.3 mm.
        let mut run = |y, back| {
            let f = Placed {
                symbol: None,
                designator: "R1".into(),
                footprint: Footprint {
                    pads: vec![pad.clone()],
                    ..Default::default()
                },
                at: Pt::new(5_000_000, y),
                rot: Angle(0),
                back,
                locked: false,
                nets: [("1".to_string(), NetName("B".into()))].into(),
                not_fitted: false,
                value: String::new(),
            };
            p.board
                .as_mut()
                .unwrap()
                .footprints
                .insert(FootprintId(1), f);
            let d = Drc::new(&p);
            let c = codes(d.clearance(Copper::Pad(FootprintId(1), "1")));
            assert_eq!(c, codes(d.check(&Cancel::default())));
            c
        };
        assert!(run(1_300_000, false).is_empty());
        assert_eq!(run(1_299_999, false), ["clearance"]);
        assert_eq!(run(0, false), ["short"]);
        assert!(run(0, true).is_empty());
    }

    #[test]
    fn width_ring_edge_boundary() {
        let run = |w, drill, x| {
            let mut p = project();
            let b = p.board.as_mut().unwrap();
            b.tracks.get_mut(&TrackId(1)).unwrap().width = Nm(w);
            let mut v = via("B", Pt::new(x, 5_000_000));
            v.drill = Nm(drill);
            b.vias.insert(ViaId(1), v);
            codes(Drc::new(&p).check(&Cancel::default()))
        };
        assert!(run(150_000, 540_000, 19_400_000).is_empty());
        assert_eq!(run(149_999, 540_000, 0), ["track-width"]);
        assert_eq!(run(150_000, 540_001, 0), ["annular-ring"]);
        assert_eq!(run(150_000, 540_000, 19_400_001), ["edge-clearance"]);
        assert_eq!(run(150_000, 540_000, 30_000_000), ["edge-clearance"]);
    }

    #[test]
    fn limit_precedence() {
        let mut p = project();
        let get = |p: &Project| {
            Drc::new(p)
                .limits_for(net("A").as_ref(), F_CU, Pt::new(0, 0))
                .clearance
        };
        assert_eq!(get(&p), Some(Nm(200_000)));
        let rule = |p: &mut Project, id, scope, c| {
            let r = Rule {
                name: String::new(),
                scope,
                limits: limits(c),
            };
            p.rules.insert(RuleId(id), r);
        };
        rule(&mut p, 1, Scope::All, 1);
        assert_eq!(get(&p), Some(Nm(1)));
        let ring = vec![
            Pt::new(-9, -9),
            Pt::new(9, -9),
            Pt::new(9, 9),
            Pt::new(-9, 9),
        ];
        rule(&mut p, 2, Scope::Area(ring), 2);
        assert_eq!(get(&p), Some(Nm(2)));
        let class = NetClass {
            soft_width: false,
            soft_via: false,

            name: String::new(),
            nets: vec![NetName("A".into())],
            limits: limits(3),
            vias: Default::default(),
        };
        p.classes.insert(ClassId(1), class);
        assert_eq!(get(&p), Some(Nm(3)));
        rule(&mut p, 3, Scope::Net(NetName("A".into())), 4);
        assert_eq!(get(&p), Some(Nm(4)));
    }

    #[test]
    fn arc_track_follows_the_arc() {
        let mut t = track("B", Pt::default(), Pt::default());
        let r = 5_000_000;
        t.seg = Seg::Arc {
            a: Pt::new(r, 0),
            mid: Pt::new(0, r),
            b: Pt::new(-r, 0),
        };
        let s = track_shape(&t);
        assert!(
            s.pts
                .iter()
                .all(|p| p.y.0 >= 0 && (dist(*p, Pt::default()) - r as f64).abs() < 2.0)
        );
    }

    fn sq(x: i64, y: i64, h: i64) -> Vec<Pt> {
        [(-h, -h), (h, -h), (h, h), (-h, h)]
            .map(|(dx, dy)| Pt::new(x + dx, y + dy))
            .to_vec()
    }
    fn zone(n: Option<NetName>, fill: Vec<Poly>) -> Zone {
        Zone {
            net: n,
            layers: vec![F_CU],
            outline: sq(0, 0, 1_000_000),
            priority: 0,
            keepout: false,
            fill: [(F_CU, fill)].into(),
            filled_at: Some(1),
        }
    }
    fn poly(outer: Vec<Pt>, holes: Vec<Vec<Pt>>) -> Poly {
        Poly { outer, holes }
    }
    fn placed(x: i64, y: i64, pads: Vec<Pad>) -> Placed {
        Placed {
            symbol: None,
            designator: "J1".into(),
            footprint: Footprint {
                pads,
                ..Default::default()
            },
            at: Pt::new(x, y),
            rot: Angle(0),
            back: false,
            locked: false,
            nets: [("1".to_string(), NetName("B".into()))].into(),
            not_fitted: false,
            value: String::new(),
        }
    }
    fn pad(shape: PadShape, size: Pt, drill: Option<Drill>) -> Pad {
        Pad {
            margin: Default::default(),
            number: "1".into(),
            at: Pt::default(),
            rot: Angle(0),
            size,
            shape,
            drill,
            layers: vec![F_CU],
        }
    }
    fn check_with(edit: impl FnOnce(&mut Board)) -> Vec<String> {
        let mut p = project();
        let b = p.board.as_mut().unwrap();
        b.tracks.clear();
        edit(b);
        codes(Drc::new(&p).check(&Cancel::default()))
    }
    const MM: i64 = 1_000_000;

    #[test]
    fn pour_against_track_via_and_pad() {
        // Fill with 5 mm half size, and in its middle a hole with 2 mm half size.
        let run = |net_: Option<NetName>, edit: &dyn Fn(&mut Board)| {
            check_with(|b| {
                let f = poly(sq(0, 0, 5 * MM), vec![sq(0, 0, 2 * MM)]);
                b.zones.insert(ZoneId(1), zone(net_, vec![f]));
                edit(b);
            })
        };
        let v = |x| move |b: &mut Board| drop(b.vias.insert(ViaId(1), via("B", Pt::new(x, 0))));
        for n in [net("A"), None] {
            // Inside the hole: 2 - 0.4 - 0.2 = 1.4 mm.
            assert!(run(n.clone(), &v(1_400_000)).is_empty());
            assert_eq!(run(n.clone(), &v(1_400_001)), ["clearance"]);
            assert_eq!(run(n.clone(), &v(1_600_000)), ["short"]);
            assert_eq!(run(n.clone(), &v(3_500_000)), ["short"]);
            assert!(run(n.clone(), &v(5_600_000)).is_empty());
            assert_eq!(run(n, &v(5_599_999)), ["clearance"]);
        }
        assert!(run(net("B"), &v(3_500_000)).is_empty());
        let t = |y| {
            move |b: &mut Board| {
                let t = track("B", Pt::new(-MM, y), Pt::new(MM, y));
                b.tracks.insert(TrackId(2), t);
            }
        };
        assert!(run(net("A"), &t(1_700_000)).is_empty());
        assert_eq!(run(net("A"), &t(1_700_001)), ["clearance"]);
        assert_eq!(run(net("A"), &t(3_500_000)), ["short"]);
        let p = |x, h: i64| {
            move |b: &mut Board| {
                let q = pad(PadShape::Rect, Pt::new(2 * h, 2 * h), None);
                b.footprints.insert(FootprintId(1), placed(x, 0, vec![q]));
            }
        };
        assert!(run(net("A"), &p(1_300_000, 500_000)).is_empty());
        assert_eq!(run(net("A"), &p(1_300_001, 500_000)), ["clearance"]);
        assert_eq!(run(net("A"), &p(3_500_000, 500_000)), ["short"]);
        // The pad covers the whole fill.
        assert_eq!(run(net("A"), &p(0, 9 * MM)), ["short"]);
    }

    #[test]
    fn pour_against_pour_and_edge() {
        let run = |outer: Vec<Pt>, n: &str| {
            check_with(|b| {
                let f = poly(sq(0, 0, 5 * MM), vec![sq(0, 0, 2 * MM)]);
                b.zones.insert(ZoneId(1), zone(net("A"), vec![f]));
                b.zones
                    .insert(ZoneId(2), zone(net(n), vec![poly(outer, vec![])]));
            })
        };
        assert!(run(sq(0, 0, 1_800_000), "B").is_empty());
        assert_eq!(run(sq(0, 0, 1_800_001), "B"), ["clearance"]);
        assert_eq!(run(sq(0, 0, 2 * MM), "B"), ["short"]);
        assert_eq!(run(sq(3_500_000, 0, MM), "B"), ["short"]);
        assert!(run(sq(3_500_000, 0, MM), "A").is_empty());
        // The board edge is at 20 mm.
        assert!(run(sq(0, 10 * MM, 9_800_000 - 5 * MM), "A").is_empty());
        assert!(run(sq(0, 18_800_000, MM), "A").is_empty());
        assert_eq!(run(sq(0, 18_800_001, MM), "A"), ["edge-clearance"]);
        assert_eq!(run(sq(0, 30 * MM, MM), "A"), ["edge-clearance"]);
        // One piece breaks the clearance, the other lies fully inside: the short takes precedence.
        let both = check_with(|b| {
            let f = poly(sq(0, 0, 5 * MM), vec![]);
            b.zones.insert(ZoneId(1), zone(net("A"), vec![f]));
            let near = poly(sq(6_100_000, 0, MM), vec![]);
            let inside = poly(sq(0, 0, MM), vec![]);
            b.zones
                .insert(ZoneId(2), zone(net("B"), vec![near, inside]));
        });
        assert_eq!(both, ["short"]);
        // A board cutout inside the fill.
        let slot = |r| {
            check_with(|b| {
                let f = poly(sq(0, 0, 5 * MM), vec![sq(0, 0, 2 * MM)]);
                b.zones.insert(ZoneId(1), zone(net("A"), vec![f]));
                b.outline.push(Drawing {
                    layer: EDGE,
                    width: Nm(0),
                    kind: DrawingKind::Circle {
                        c: Pt::new(if r > MM { 0 } else { 3_500_000 }, 0),
                        r: Nm(r),
                    },
                });
            })
        };
        assert!(slot(1_800_000).is_empty());
        assert_eq!(slot(1_800_001), ["edge-clearance"]);
        assert_eq!(slot(100_000), ["edge-clearance"]);
    }

    #[test]
    fn unfilled_zone_warns_and_its_stale_copper_is_ignored() {
        let mut p = project();
        let mut z = zone(net("B"), vec![poly(sq(0, 0, 5 * MM), vec![])]);
        z.filled_at = None;
        let b = p.board.as_mut().unwrap();
        b.zones.insert(ZoneId(1), z.clone());
        let f = Drc::new(&p).check(&Cancel::default());
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(codes(f), ["zone-unfilled"]);
        z.keepout = true;
        z.layers = vec![B_CU];
        p.board.as_mut().unwrap().zones.insert(ZoneId(1), z);
        assert!(Drc::new(&p).check(&Cancel::default()).is_empty());
    }

    #[test]
    fn keepout_boundary() {
        // Keepout: F_CU only, a square with 1 mm half size.
        let run = |edit: &dyn Fn(&mut Board)| {
            check_with(|b| {
                let mut z = zone(None, vec![]);
                (z.keepout, z.filled_at) = (true, None);
                b.zones.insert(ZoneId(1), z);
                edit(b);
            })
        };
        let v = |x| run(&|b| drop(b.vias.insert(ViaId(1), via("B", Pt::new(x, 0)))));
        assert!(v(1_400_000).is_empty());
        assert_eq!(v(1_399_999), ["keepout"]);
        assert_eq!(v(0), ["keepout"]);
        let t = |y, layer| {
            run(&|b| {
                let mut t = track("B", Pt::new(-3 * MM, y), Pt::new(3 * MM, y));
                t.layer = layer;
                b.tracks.insert(TrackId(1), t);
            })
        };
        assert!(t(1_100_000, F_CU).is_empty());
        assert_eq!(t(1_099_999, F_CU), ["keepout"]);
        assert!(t(0, B_CU).is_empty());
        let p = |x, h: i64, shape: PadShape, drill: Option<Drill>| {
            run(&|b| {
                let q = pad(shape.clone(), Pt::new(2 * h, 2 * h), drill.clone());
                b.footprints.insert(FootprintId(1), placed(x, 0, vec![q]));
            })
        };
        assert!(p(1_500_000, 500_000, PadShape::Rect, None).is_empty());
        assert_eq!(p(1_499_999, 500_000, PadShape::Rect, None), ["keepout"]);
        for h in [500_000, MM, 2 * MM] {
            assert_eq!(p(0, h, PadShape::Rect, None), ["keepout"]);
        }
        // A mounting hole has no copper; a non-plated pad with a ring does.
        let npth = |d| {
            Some(Drill {
                size: Pt::new(d, d),
                plated: false,
            })
        };
        assert!(p(0, 500_000, PadShape::Round, npth(MM)).is_empty());
        assert_eq!(p(0, 500_000, PadShape::Round, npth(MM - 1)), ["keepout"]);

        // The query used by the router reports it too.
        let mut p = project();
        let mut z = zone(None, vec![]);
        (z.keepout, z.outline) = (true, sq(0, 5 * MM, MM));
        p.board.as_mut().unwrap().zones.insert(ZoneId(1), z);
        let d = Drc::new(&p);
        let q = |x| codes(d.clearance(Copper::Via(&via("B", Pt::new(x, 5 * MM)))));
        assert!(q(1_400_000).is_empty());
        assert_eq!(q(1_399_999), ["keepout"]);
    }

    #[test]
    fn hole_to_hole_boundary() {
        // Same net: only the hole rule applies, not clearance. 0.4 + 0.25 = 0.65 mm.
        let two = |x, from, to| {
            check_with(|b| {
                b.vias.insert(ViaId(1), via("B", Pt::default()));
                let mut v = via("B", Pt::new(x, 0));
                (v.from, v.to) = (from, to);
                b.vias.insert(ViaId(2), v);
            })
        };
        assert!(two(650_000, F_CU, B_CU).is_empty());
        assert_eq!(two(649_999, F_CU, B_CU), ["hole-to-hole"]);
        assert_eq!(two(0, F_CU, B_CU), ["hole-to-hole"]);
        let buried = check_with(|b| {
            for (id, from, to) in [(1, 0, 1), (2, 2, 3)] {
                let mut v = via("B", Pt::default());
                (v.from, v.to) = (LayerId(from), LayerId(to));
                b.vias.insert(ViaId(id), v);
            }
        });
        assert!(buried.is_empty());
        // The rotated oval hole reaches 1 mm in y: 1 + 0.2 + 0.25 = 1.45 mm.
        let oval = |y, plated| {
            check_with(|b| {
                let mut q = pad(
                    PadShape::Oval,
                    Pt::new(3 * MM, 2 * MM),
                    Some(Drill {
                        size: Pt::new(2 * MM, MM),
                        plated,
                    }),
                );
                q.rot = Angle(90_000);
                b.footprints.insert(FootprintId(1), placed(0, 0, vec![q]));
                b.vias.insert(ViaId(1), via("B", Pt::new(0, y)));
            })
        };
        for plated in [true, false] {
            assert!(oval(1_450_000, plated).is_empty());
            assert_eq!(oval(1_449_999, plated), ["hole-to-hole"]);
        }
    }

    #[test]
    fn via_size_boundary() {
        let run = |size, drill| {
            check_with(|b| {
                let mut v = via("B", Pt::default());
                (v.size, v.drill) = (Nm(size), Nm(drill));
                b.vias.insert(ViaId(1), v);
            })
        };
        assert!(run(800_000, 400_000).is_empty());
        assert_eq!(run(799_999, 400_000), ["via-size"]);
        assert_eq!(run(800_000, 399_999), ["via-size"]);
    }

    fn rule(p: &mut Project, scope: Scope, limits: Limits) {
        let id = RuleId(p.rules.len() as u128 + 1);
        let name = String::new();
        p.rules.insert(
            id,
            Rule {
                name,
                scope,
                limits,
            },
        );
    }
    fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Vec<Pt> {
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .map(|(x, y)| Pt::new(x, y))
            .to_vec()
    }
    fn check(p: &Project) -> Vec<String> {
        codes(Drc::new(p).check(&Cancel::default()))
    }
    fn pair_of(a: &str, b: &str) -> Scope {
        Scope::Pair(NetName(a.into()), NetName(b.into()))
    }

    #[test]
    fn strict_area_holds_on_a_short_stretch() {
        // The area is far from the centre of both tracks. Track B is above track A.
        let run = |area: Vec<Pt>, y| {
            let mut p = project();
            rule(&mut p, Scope::Area(area), limits(500_000));
            let t = track("B", Pt::new(0, y), Pt::new(10 * MM, y));
            let single = codes(Drc::new(&p).clearance(Copper::Track(&t)));
            p.board.as_mut().unwrap().tracks.insert(TrackId(2), t);
            assert_eq!(check(&p), single);
            single
        };
        // Only the lower half of A: its part inside is 0.1 mm further from B.
        let below = || rect(7 * MM, -MM, 7_100_000, 0);
        assert!(run(below(), 600_000).is_empty());
        assert_eq!(run(below(), 599_999), ["clearance"]);
        let both = || rect(7 * MM, -MM, 7_100_000, MM);
        assert!(run(both(), 700_000).is_empty());
        assert_eq!(run(both(), 699_999), ["clearance"]);
        // The rim of the area is 0.05 mm above the near rim of B: that part needs 0.5 mm.
        let above = rect(7 * MM, 600_000, 7_100_000, MM);
        assert!(run(above.clone(), 550_000).is_empty());
        assert_eq!(
            run(rect(7 * MM, 599_999, 7_100_000, MM), 550_000),
            ["clearance"]
        );
        // Touching the area is not entering it.
        assert!(run(rect(7 * MM, 500_000, 7_100_000, MM), 400_000).is_empty());
        assert!(run(rect(11 * MM, -MM, 12 * MM, MM), 400_000).is_empty());
    }

    #[test]
    fn loose_area_does_not_leak_out() {
        let run = |x0, y| {
            let mut p = project();
            rule(
                &mut p,
                Scope::Area(rect(6 * MM, -MM, 9 * MM, MM)),
                limits(100_000),
            );
            let t = track("B", Pt::new(x0, y), Pt::new(8 * MM, y));
            p.board.as_mut().unwrap().tracks.insert(TrackId(2), t);
            check(&p)
        };
        assert!(run(7 * MM, 300_000).is_empty());
        assert_eq!(run(7 * MM, 299_999), ["clearance"]);
        assert_eq!(run(5 * MM, 300_000), ["clearance"]);
        assert!(run(5 * MM, 400_000).is_empty());
        // A net rule comes before the area.
        let mut p = project();
        rule(
            &mut p,
            Scope::Area(rect(6 * MM, -MM, 9 * MM, MM)),
            limits(MM),
        );
        for n in ["A", "B"] {
            rule(&mut p, Scope::Net(NetName(n.into())), limits(200_000));
        }
        let t = track("B", Pt::new(0, 400_000), Pt::new(8 * MM, 400_000));
        p.board.as_mut().unwrap().tracks.insert(TrackId(2), t);
        assert!(check(&p).is_empty());
    }

    #[test]
    fn overlapping_areas_take_the_strictest() {
        let mut p = project();
        rule(
            &mut p,
            Scope::Area(rect(0, -MM, 9 * MM, MM)),
            limits(100_000),
        );
        rule(
            &mut p,
            Scope::Area(rect(5 * MM, -MM, 9 * MM, MM)),
            limits(300_000),
        );
        let at = |x| Drc::new(&p).limits_for(None, F_CU, Pt::new(x, 0)).clearance;
        assert_eq!((at(MM), at(6 * MM)), (Some(Nm(100_000)), Some(Nm(300_000))));
    }

    #[test]
    fn area_against_pour_and_edge() {
        // The fill starts at x = 2 mm; the area starts inside the fill, 0.3 mm further from the via.
        let run = |area: Vec<Pt>, x| {
            let mut p = project();
            rule(&mut p, Scope::Area(area), limits(500_000));
            let b = p.board.as_mut().unwrap();
            b.tracks.clear();
            let f = poly(rect(2 * MM, -5 * MM, 8 * MM, 5 * MM), vec![]);
            b.zones.insert(ZoneId(1), zone(net("A"), vec![f]));
            b.vias.insert(ViaId(1), via("B", Pt::new(x, 0)));
            check(&p)
        };
        let deep = rect(2_300_000, -MM, 3 * MM, MM);
        assert!(run(deep.clone(), 1_400_000).is_empty());
        assert_eq!(run(deep.clone(), 1_400_001), ["clearance"]);
        // Fill against fill.
        let fills = |x| {
            let mut p = project();
            rule(&mut p, Scope::Area(deep.clone()), limits(500_000));
            let b = p.board.as_mut().unwrap();
            b.tracks.clear();
            for (id, n, r) in [
                (1, "A", rect(2 * MM, -5 * MM, 8 * MM, 5 * MM)),
                (2, "B", rect(-5 * MM, -4 * MM, x, 4 * MM)),
            ] {
                b.zones
                    .insert(ZoneId(id), zone(net(n), vec![poly(r, vec![])]));
            }
            check(&p)
        };
        assert!(fills(1_800_000).is_empty());
        assert_eq!(fills(1_800_001), ["clearance"]);
        // Board edge at 20 mm: the end of a track inside an area.
        let edge = |x| {
            let mut p = project();
            rule(
                &mut p,
                Scope::Area(rect(18 * MM, -MM, 21 * MM, MM)),
                limits(500_000),
            );
            let t = track("A", Pt::new(0, 0), Pt::new(x, 0));
            p.board.as_mut().unwrap().tracks.insert(TrackId(1), t);
            check(&p)
        };
        assert!(edge(19_400_000).is_empty());
        assert_eq!(edge(19_400_001), ["edge-clearance"]);
    }

    #[test]
    fn an_open_board_edge_is_one_finding() {
        let mut p = project();
        let b = p.board.as_mut().unwrap();
        let line = |a, b| Drawing {
            kind: DrawingKind::Seg(Seg::Line { a, b }),
            layer: EDGE,
            width: Nm(100_000),
        };
        let c = rect(-20 * MM, -20 * MM, 20 * MM, 20 * MM);
        b.outline = (0..4).map(|i| line(c[i], c[(i + 1) % 4])).collect();
        b.tracks.insert(
            TrackId(1),
            track("A", Pt::new(0, 30 * MM), Pt::new(MM, 30 * MM)),
        );
        assert_eq!(check(&p), ["edge-clearance"]);
        p.board.as_mut().unwrap().outline.pop();
        assert_eq!(check(&p), ["open-edge"]);
    }

    #[test]
    fn a_soft_class_limits_nothing() {
        let mut p = project();
        let class = NetClass {
            name: "Power".into(),
            nets: vec![NetName("A".into())],
            limits: Limits {
                width: Some((Nm(MM / 10), Nm(MM), Nm(100 * MM))),
                via: Some((Nm(2 * MM), Nm(MM))),
                ..Default::default()
            },
            soft_width: true,
            soft_via: true,
            vias: Default::default(),
        };
        p.classes.insert(ClassId(1), class);
        let limits = Limits {
            width: Some((Nm(400_000), Nm(400_000), Nm(800_000))),
            via: Some((Nm(1_200_000), Nm(400_000))),
            ..Default::default()
        };
        let area = Scope::Area(rect(-100 * MM, -100 * MM, 100 * MM, 100 * MM));
        let net = NetName("A".into());
        let new = |p: &Project| Drc::new(p).limits_for(Some(&net), F_CU, Pt::default());
        // What new copper gets, inside what the board allows.
        let l = new(&p);
        assert_eq!(l.width, Some((Nm(150_000), Nm(MM), Nm(5 * MM))));
        assert_eq!(l.via, Some((Nm(2 * MM), Nm(MM))));
        assert!(
            !check(&p)
                .iter()
                .any(|c| c == "track-width" || c == "via-size")
        );
        // The width and the via on the board are below the area's.
        rule(&mut p, area, limits);
        let l = new(&p);
        assert_eq!(l.width, Some((Nm(400_000), Nm(800_000), Nm(800_000))));
        let found = check(&p);
        assert!(found.contains(&"track-width".to_string()), "{found:?}");
        p.classes.values_mut().for_each(|c| c.soft_width = false);
        assert!(!check(&p).contains(&"track-width".to_string()));
    }
    #[test]
    fn area_width_holds_where_the_track_passes() {
        let run = |area: Vec<Pt>, min, w| {
            let mut p = project();
            let l = Limits {
                width: Some((Nm(min), Nm(min), Nm(MM))),
                ..Default::default()
            };
            rule(&mut p, Scope::Area(area), l);
            let b = p.board.as_mut().unwrap();
            b.tracks.get_mut(&TrackId(1)).unwrap().width = Nm(w);
            check(&p)
        };
        let part = || rect(7 * MM, -MM, 7_100_000, MM);
        assert!(run(part(), 300_000, 300_000).is_empty());
        assert_eq!(run(part(), 300_000, 299_999), ["track-width"]);
        assert_eq!(run(part(), 300_000, MM + 1), ["track-width"]);
        // A narrow-track area covers only a part of the track: the rest needs the normal width.
        assert_eq!(run(part(), 100_000, 149_999), ["track-width"]);
        assert!(run(rect(-MM, -MM, 11 * MM, MM), 100_000, 100_000).is_empty());
        assert!(run(rect(11 * MM, -MM, 12 * MM, MM), 300_000, 200_000).is_empty());
    }

    /// Track A of `project` and tracks of net B, with a pair rule: gap 0.2 mm, clearance 0.1 mm.
    fn pair(tracks: Vec<Track>, edit: impl FnOnce(&mut Board)) -> Vec<Finding> {
        let mut p = project();
        let l = Limits {
            clearance: Some(Nm(100_000)),
            pair_gap: Some(Nm(200_000)),
            ..Default::default()
        };
        rule(&mut p, pair_of("B", "A"), l);
        let b = p.board.as_mut().unwrap();
        for (i, t) in tracks.into_iter().enumerate() {
            b.tracks.insert(TrackId(10 + i as u128), t);
        }
        edit(b);
        Drc::new(&p).check(&Cancel::default())
    }

    #[test]
    fn pair_gap_boundary() {
        let run = |y| {
            let t = track("B", Pt::new(0, y), Pt::new(10 * MM, y));
            codes(pair(vec![t], |_| {}))
        };
        assert!(run(400_000).is_empty());
        assert!(run(410_000).is_empty() && run(390_000).is_empty());
        assert_eq!(run(410_001), ["pair-gap"]);
        assert_eq!(run(389_999), ["pair-gap"]);
        // More than three gaps apart is not side by side: both nets run alone.
        assert_eq!(run(800_000), ["pair-gap"]);
        assert_eq!(run(800_001), ["pair-uncoupled", "pair-uncoupled"]);
        // The other layer does not count.
        let mut t = track("B", Pt::new(0, 0), Pt::new(10 * MM, 0));
        t.layer = B_CU;
        assert_eq!(codes(pair(vec![t], |_| {})).len(), 2);
        // Only one net is routed: nothing to compare yet.
        assert!(pair(vec![], |_| {}).is_empty());
    }

    #[test]
    fn pair_uncoupled_boundary_and_fanout() {
        let run = |x, edit: &dyn Fn(&mut Board)| {
            let t = track("B", Pt::new(0, 400_000), Pt::new(x, 400_000));
            pair(vec![t], edit)
        };
        assert!(run(5 * MM, &|_| {}).is_empty());
        let f = run(5 * MM - 1, &|_| {});
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].subjects, [Item::Track(TrackId(1))]);
        assert_eq!(codes(f), ["pair-uncoupled"]);
        // Two tracks in a row are one run.
        let split = |b: &mut Board| {
            b.tracks
                .insert(TrackId(1), track("A", Pt::default(), Pt::new(7 * MM, 0)));
            let rest = track("A", Pt::new(7 * MM, 0), Pt::new(10 * MM, 0));
            b.tracks.insert(TrackId(2), rest);
        };
        assert_eq!(run(5 * MM - 1, &split)[0].subjects.len(), 2);
        // A pad of net A with 0.5 mm half size at the end: 2.5 mm of the run is fan-out.
        let pad_at_end = |b: &mut Board| {
            let q = pad(PadShape::Rect, Pt::new(MM, MM), None);
            let mut f = placed(10 * MM, 0, vec![q]);
            f.nets = [("1".to_string(), NetName("A".into()))].into();
            b.footprints.insert(FootprintId(1), f);
        };
        assert!(run(2_500_000, &pad_at_end).is_empty());
        assert_eq!(codes(run(2_499_999, &pad_at_end)), ["pair-uncoupled"]);
    }

    #[test]
    fn pair_gap_on_arcs_and_corners() {
        let arc = |n: &str, r: i64| Track {
            seg: Seg::Arc {
                a: Pt::new(r, 0),
                mid: place(Pt::new(r, 0), Pt::default(), Angle(45_000), false),
                b: Pt::new(0, -r),
            },
            ..track(n, Pt::default(), Pt::default())
        };
        let run = |r| {
            let bent = pair(vec![arc("B", r)], |b| {
                b.tracks.insert(TrackId(1), arc("A", 5 * MM));
            });
            codes(bent)
        };
        assert!(run(5_400_000).is_empty());
        assert_eq!(run(5_415_000), ["pair-gap"]);
        // A 45 degree corner: the outer track is longer, which is not an uncoupled run.
        let off = 165_685; // 0.4 mm * tan(22.5 degrees)
        let bent = pair(
            vec![
                track("B", Pt::new(0, 400_000), Pt::new(10 * MM - off, 400_000)),
                track(
                    "B",
                    Pt::new(10 * MM - off, 400_000),
                    Pt::new(15 * MM - off, 5_400_000),
                ),
            ],
            |b| {
                let t = track("A", Pt::new(10 * MM, 0), Pt::new(15 * MM, 5 * MM));
                b.tracks.insert(TrackId(2), t);
            },
        );
        assert!(bent.is_empty(), "{bent:?}");
    }

    #[test]
    fn length_boundary() {
        // Net A is 10 mm long.
        let run = |scope: Option<Scope>, min, max| {
            let mut p = project();
            let l = Limits {
                length: Some((Nm(min), Nm(max))),
                ..Default::default()
            };
            match scope {
                Some(s) => rule(&mut p, s, l),
                None => {
                    let class = NetClass {
                        soft_width: false,
                        soft_via: false,

                        name: String::new(),
                        nets: vec![NetName("A".into()), NetName("unrouted".into())],
                        limits: l,
                        vias: Default::default(),
                    };
                    p.classes.insert(ClassId(1), class);
                }
            }
            check(&p)
        };
        for s in [
            None,
            Some(Scope::Net(NetName("A".into()))),
            Some(Scope::All),
        ] {
            assert!(run(s.clone(), 10 * MM, 10 * MM).is_empty());
            assert_eq!(run(s.clone(), 10 * MM + 1, 20 * MM), ["length"]);
            assert_eq!(run(s, 0, 10 * MM - 1), ["length"]);
        }
        let arc = Seg::Arc {
            a: Pt::new(MM, 0),
            mid: Pt::new(0, MM),
            b: Pt::new(-MM, 0),
        };
        let mut p = project();
        p.board
            .as_mut()
            .unwrap()
            .tracks
            .get_mut(&TrackId(1))
            .unwrap()
            .seg = arc;
        let pi = 3_141_593;
        for (min, max, bad) in [(pi - 1, pi, 0), (pi, pi + 9, 1), (0, pi - 1, 1)] {
            let l = Limits {
                length: Some((Nm(min), Nm(max))),
                ..Default::default()
            };
            p.rules.clear();
            rule(&mut p, Scope::All, l);
            assert_eq!(check(&p).len(), bad);
        }
    }

    #[test]
    fn pair_length_boundary() {
        // A is 10 mm, B is `len`; the net rule of A must not count.
        let run = |len, min, max| {
            let mut p = project();
            for (s, w) in [
                (pair_of("A", "B"), (Nm(min), Nm(max))),
                (Scope::Net(NetName("A".into())), (Nm(0), Nm(1))),
            ] {
                let l = Limits {
                    length: Some(w),
                    ..Default::default()
                };
                rule(&mut p, s, l);
            }
            let t = track("B", Pt::new(0, MM), Pt::new(len, MM));
            p.board.as_mut().unwrap().tracks.insert(TrackId(2), t);
            Drc::new(&p).check(&Cancel::default())
        };
        assert!(run(9 * MM, 9 * MM, 10 * MM).is_empty());
        let f = run(9 * MM - 1, 9 * MM, 10 * MM);
        // B is too short, and the two nets are further apart than max - min.
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].subjects, [Item::Net(NetName("B".into()))]);
        assert_eq!(f[1].subjects.len(), 2);
        // Too short, but the mismatch is exactly max - min.
        assert_eq!(run(9 * MM, 9 * MM + 1, 10 * MM + 1).len(), 1);
    }

    #[test]
    fn starved_thermal() {
        // A pad with 0.5 mm half size, a 0.25 mm gap, and spokes to the fill; a via also joins the fill.
        let run = |spokes: usize, with_via: bool| {
            let mut p = project();
            let b = p.board.as_mut().unwrap();
            b.tracks.clear();
            let gap = 750_000;
            let mut parts = vec![
                poly(sq(0, 0, 5 * MM), vec![sq(0, 0, gap)]),
                poly(sq(0, 0, 500_000), vec![]),
            ];
            let bars = [
                rect(0, -200_000, MM, 200_000),
                rect(-MM, -200_000, 0, 200_000),
                rect(-200_000, 0, 200_000, MM),
            ];
            parts.extend(bars.into_iter().take(spokes).map(|r| poly(r, vec![])));
            if spokes == 9 {
                parts = vec![poly(sq(0, 0, 5 * MM), vec![])];
            }
            b.zones
                .insert(ZoneId(1), zone(net("B"), ops::union(&parts)));
            let q = pad(PadShape::Rect, Pt::new(MM, MM), None);
            b.footprints.insert(FootprintId(1), placed(0, 0, vec![q]));
            if with_via {
                b.vias.insert(ViaId(1), via("B", Pt::new(3 * MM, 0)));
            }
            Drc::new(&p).check(&Cancel::default())
        };
        for n in [2, 3, 9] {
            assert!(run(n, true).is_empty(), "{n}");
            assert_eq!(codes(run(n, false)), ["starved-thermal"], "{n}");
        }
        for n in [0, 1] {
            let f = run(n, true);
            assert_eq!(f[0].severity, Severity::Warning);
            assert_eq!(codes(f), ["starved-thermal"]);
        }
    }

    /// Run with `cargo test --release -p cc-drc -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, only meaningful in release"]
    fn twenty_thousand_tracks_in_two_seconds() {
        let mut p = project();
        for (i, r) in [
            rect(0, 0, 30 * MM, 30 * MM),
            rect(50 * MM, 50 * MM, 60 * MM, 55 * MM),
        ]
        .into_iter()
        .enumerate()
        {
            rule(&mut p, Scope::Area(r), limits(150_000 + 100_000 * i as i64));
        }
        for i in 0..50 {
            let l = Limits {
                pair_gap: Some(Nm(200_000)),
                length: Some((Nm(0), Nm(i64::MAX))),
                ..Default::default()
            };
            rule(
                &mut p,
                pair_of(&format!("N{}", 2 * i), &format!("N{}", 2 * i + 1)),
                l,
            );
        }
        let b = p.board.as_mut().unwrap();
        b.tracks.clear();
        b.outline[0].kind = DrawingKind::Poly(poly(rect(-MM, -MM, 101 * MM, 101 * MM), vec![]));
        let mut holes = Vec::new();
        for i in 0..20_000i64 {
            let (x, y) = (i % 100 * MM, i / 100 * 500_000);
            let t = track(
                &format!("N{}", i / 100 % 100),
                Pt::new(x, y),
                Pt::new(x + MM, y),
            );
            b.tracks.insert(TrackId(i as u128), t);
            if i % 100 == 0 {
                holes.push(rect(-500_000, y - 100_001, 100_500_000, y + 100_001));
            }
        }
        for i in 0..2_000i64 {
            let at = Pt::new(i % 100 * MM + 500_000, i / 100 * 5 * MM);
            b.vias.insert(
                ViaId(i as u128),
                via(&format!("N{}", i / 100 * 10 % 100), at),
            );
        }
        let fill = holes.windows(2).map(|w| {
            poly(
                rect(0, w[0][2].y.0 + 50_000, 99 * MM, w[1][0].y.0 - 50_000),
                vec![],
            )
        });
        let z = zone(net("N0"), fill.collect());
        b.zones.insert(ZoneId(1), z);
        let t = std::time::Instant::now();
        let d = Drc::new(&p);
        let built = t.elapsed();
        let found = d.check(&Cancel::default()).len();
        let all = t.elapsed();
        let one = std::time::Instant::now();
        for t in p.board.as_ref().unwrap().tracks.values().take(1000) {
            d.clearance(Copper::Track(t));
        }
        println!(
            "new {built:?}, new + check {all:?}, {found} findings, one clearance query {:?}",
            one.elapsed() / 1000
        );
        assert!(all.as_secs_f64() < 2.0, "{all:?}");
    }
    #[test]
    fn a_bare_hole_is_no_copper_of_its_net() {
        let run = |size: i64, y| {
            check_with(|b| {
                let drill = Drill {
                    size: Pt::new(2 * MM, 2 * MM),
                    plated: false,
                };
                let q = pad(PadShape::Round, Pt::new(size, size), Some(drill));
                b.footprints.insert(FootprintId(1), placed(0, 0, vec![q]));
                let (a, z) = (Pt::new(-5 * MM, y), Pt::new(5 * MM, y));
                b.tracks.insert(TrackId(1), track("B", a, z));
            })
        };
        // The track is on the net the pad has. Hole 1 + clearance 0.2 + half the track.
        assert!(run(2 * MM, 1_300_000).is_empty());
        assert_eq!(run(2 * MM, 1_299_999).len(), 1);
        assert_eq!(run(MM, 1_299_999).len(), 1, "the drill counts");
        assert!(run(3 * MM, 1_299_999).is_empty(), "a ring is copper");
    }
}
