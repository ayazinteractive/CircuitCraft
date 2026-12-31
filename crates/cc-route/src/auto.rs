//! The search behind `autoroute`: negotiated congestion on a grid. Nets may share space at a price that rises
//! with every round; only nets that still share are routed again.
use super::*;
#[path = "why.rs"]
pub(super) mod why;
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Levels of a cell: can a track of the preferred width, of the least width, or one with room to spare run here?
const PREF: usize = 0;
const NECK: usize = 1;
const ROOM: usize = 2;
const VIA_BIT: u8 = 8;
/// Extra distance that tracks keep where it costs little.
const SPARE: f64 = 150_000.0;
/// Owner tags of a cell: free, or blocked for every net; other values are the only net that may enter.
const FREE: u16 = 0;
const SHARED: u16 = u16::MAX;
/// Nets searched side by side. Part of the result, so it does not follow the number of processors.
const BATCH: usize = 8;
const MAX_CLASSES: usize = 16;
/// Rounds without progress before the negotiation gives up.
const PATIENCE: u32 = 3;
/// Pads closer than this (centre to centre) are fine-pitch: tracks may neck down around them.
pub(super) const FINE_PITCH: f64 = 800_000.0;
/// Price of a turn by 45 degrees; 0.25 mm of track costs 10.
const TURN: u32 = 8;
/// Price of a via per unit of `RouteRequest::via_cost` in the negotiation; `tidy` takes 10.
const VIA: u32 = 14;
/// Net and layer of a pad, and the places just outside it where the pour reaches it.
type Spokes = (NetName, usize, Vec<Pt>);
/// Longest detour of a net that gives a pad its spokes back.
const SPOKE: f64 = 1e6;
/// Price of a node in `Router::shy`.
const SHY: u32 = 60;
/// Factor on tracks through a ball grid on the layer of another ring.
const WRONG: u32 = 8;
/// `Visit::dir` of a start node; higher values are a layer change.
const START: u8 = 8;

#[derive(Clone, Copy, Default)]
struct Cell {
    own: [u16; 3],
    /// Routed nets that need this place.
    used: [u16; 3],
}
/// Nets with the same rules; they share one map.
struct Class {
    rules: NetRules,
    /// Clearance to each table of other nets, per `Grid::places`.
    needs: Vec<Vec<f64>>,
    cells: Vec<Cell>,
    /// Vias, per node of one layer.
    spots: Vec<(u16, u16)>,
}
/// Copper of a net that is already joined.
#[derive(Clone, Default)]
struct Part {
    /// Way in, the exact point behind it, what it belongs to, and the directions (see `beside`) open there.
    nodes: Vec<(u32, Pt, u32, u8)>,
    fills: Vec<usize>,
    /// The copper in this part: fixed parts by index, then branches.
    hosts: Vec<u32>,
    pad: bool,
}
/// One path of a net, from copper to copper.
#[derive(Clone, Default)]
pub(super) struct Branch {
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    /// Nodes of the tracks and their level, for the conflict check.
    path: Vec<(u32, usize)>,
    holes: Vec<u32>,
    /// Nodes that later branches may start from.
    nodes: Vec<(u32, Pt, u8)>,
    /// What it starts and ends on, see `Part::hosts`.
    ends: [u32; 2],
}
#[derive(Clone, Default)]
pub(super) struct Wire {
    pub branches: Vec<Branch>,
    /// Parts with pads that nothing joins to the others.
    missing: usize,
    /// Parts (by host) that fixed copper shuts off from all others; only a search with sharing can tell.
    dead: Vec<u32>,
    /// Fixed parts of the net: branch `k` is host `fixed + k`.
    fixed: u32,
    /// What the copper blocks, per class: index and level bits.
    marks: Vec<Vec<(u32, u8)>>,
    /// `Net::version` of the parts it was made for.
    version: u32,
}
impl Wire {
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.branches.iter().flat_map(|b| &b.tracks)
    }
    pub fn vias(&self) -> impl Iterator<Item = &Via> {
        self.branches.iter().flat_map(|b| &b.vias)
    }
    pub fn shapes(&self, cu: &[LayerId]) -> Vec<Shape> {
        wire_shapes(self, cu)
    }
    /// Takes out the branches and all that hang on them.
    pub fn cut(&mut self, bad: &BTreeSet<usize>) {
        let mut gone: Vec<bool> = Vec::new();
        for (k, b) in self.branches.iter().enumerate() {
            let hangs = |h: &u32| {
                let on = h.checked_sub(self.fixed);
                on.is_some_and(|h| gone.get(h as usize).copied().unwrap_or(true))
            };
            gone.push(bad.contains(&k) || b.ends.iter().any(hangs));
        }
        let mut gone = gone.into_iter();
        self.branches.retain(|_| gone.next() != Some(true));
    }
}
pub(super) struct Net<'a> {
    pub name: &'a NetName,
    class: usize,
    table: usize,
    parts: Vec<Part>,
    version: u32,
    /// See `Wire::dead`.
    dead: BTreeSet<u32>,
    /// Pads that only a narrow track can leave: centre and radius.
    necks: Vec<(Pt, f64)>,
    /// Factor on the track length per layer, in tenths.
    layer: Vec<u32>,
    /// Ball grids that the net leaves, and the layer it should do that on.
    escape: Vec<escape::Way>,
    lo: Pt,
    hi: Pt,
    pub wire: Option<Wire>,
    pub fail: Option<String>,
}
impl Net<'_> {
    pub fn whole(&self) -> bool {
        self.wire.as_ref().is_some_and(|w| w.missing == 0)
    }
}
/// Which piece of a net's fill covers each node of a layer (index + 1).
struct Cover {
    net: usize,
    layer: usize,
    piece: Vec<u32>,
}
/// All of `DIRS`, one bit each.
const ANY: u8 = u8::MAX;
/// Directions at a right angle or more from `d`: a track that leaves there makes no sharp corner.
fn beside(d: usize) -> u8 {
    (2..=6).fold(0, |m, k| m | 1 << ((d + k) % 8))
}
#[derive(Clone, Copy, Default)]
struct Visit {
    cost: u32,
    seen: u32,
    goal: u32,
    mine: u32,
    bits: u8,
    dir: u8,
    /// Directions open at a start or a goal.
    open: u8,
}
/// Nodes to visit with their cost, cheapest estimate first; the newest of equals comes first, so that a search over
/// open ground goes straight to its goal.
#[derive(Default)]
struct Queue {
    /// A ring of stacks, one per estimate from `now` on.
    near: Vec<Vec<(u32, u32)>>,
    now: u32,
    count: usize,
    /// Estimates past the end of the ring.
    far: BinaryHeap<Reverse<(u32, u32, u32)>>,
}
impl Queue {
    const RING: u32 = 4096;
    fn clear(&mut self) {
        self.near.resize_with(Self::RING as usize, Vec::new);
        self.near.iter_mut().for_each(Vec::clear);
        self.far.clear();
        (self.now, self.count) = (0, 0);
    }
    fn push(&mut self, estimate: u32, node: u32, cost: u32) {
        let at = estimate.max(self.now);
        if at - self.now >= Self::RING {
            self.far.push(Reverse((at, node, cost)));
        } else {
            self.near[(at % Self::RING) as usize].push((node, cost));
            self.count += 1;
        }
    }
    fn pop(&mut self) -> Option<(u32, u32)> {
        if self.count == 0 {
            self.now = self.far.peek()?.0.0;
        }
        loop {
            while let Some(&Reverse((at, node, cost))) = self.far.peek()
                && at - self.now < Self::RING
            {
                self.far.pop();
                self.near[(at % Self::RING) as usize].push((node, cost));
                self.count += 1;
            }
            if let Some(e) = self.near[(self.now % Self::RING) as usize].pop() {
                self.count -= 1;
                return Some(e);
            }
            self.now += 1;
        }
    }
}
struct Scratch {
    drc: Drc,
    at: Vec<Visit>,
    /// Vias: own marks and blocked places.
    via: Vec<[u32; 2]>,
    search: u32,
    net: u32,
    queue: Queue,
}
impl Scratch {
    fn new(rules: &Project) -> Self {
        Scratch {
            drc: Drc::new(rules),
            at: Vec::new(),
            via: Vec::new(),
            search: 0,
            net: 0,
            queue: Queue::default(),
        }
    }
}
#[derive(Clone, Copy)]
struct Mood {
    /// Price of sharing, in eighths of the step.
    share: u32,
    /// No sharing at all.
    strict: bool,
    /// Only the branches with a conflict are searched again.
    keep: bool,
    /// Everything on the board may be crossed at a price, to find out what is in the way.
    through: bool,
}
/// Prices of `Mood::through`: fixed copper, and tracks of routed nets.
const WALL: u32 = 3000;
const RIVAL: u32 = 300;
const STRICT: Mood = Mood {
    share: 0,
    strict: true,
    keep: false,
    through: false,
};
const THROUGH: Mood = Mood {
    strict: false,
    through: true,
    ..STRICT
};
/// `'n`: the net names, which outlive the grid of one attempt.
pub(super) struct Router<'a, 'n> {
    g: &'a Grid,
    /// Classes and rules without a board. `Drc` cannot be shared between threads, so each makes its own from this.
    rules: Project,
    cancel: &'a Cancel,
    fixed: &'a [Shape],
    /// Table of each fixed shape.
    tables: Vec<usize>,
    index: RTree<GeomWithData<Rectangle<[f64; 2]>, usize>>,
    classes: Vec<Class>,
    pub nets: Vec<Net<'n>>,
    poured: &'a [Fill],
    covers: Vec<Cover>,
    fine: Vec<bool>,
    history: Vec<u16>,
    via_cost: u32,
    /// Searches left for `make_way`, so that a hopeless board ends in time.
    budget: u32,
    /// The wires are finished routing of the user: no net may get more vias, or longer without saving one.
    finished: bool,
    via_in_pad: bool,
    /// Nodes where a track would take a spoke from a pad that has too few; empty most of the time.
    shy: BTreeSet<u32>,
}

fn most(v: &[f64]) -> f64 {
    v.iter().copied().fold(0.0, f64::max)
}
type Key<'a> = (
    Vec<(
        Option<Nm>,
        Option<(Nm, Nm, Nm)>,
        Option<(Nm, Nm)>,
        Option<Nm>,
    )>,
    Option<&'a NetName>,
);
/// Nets with equal rules everywhere on the board have equal keys.
fn key<'a>(p: &Project, g: &Grid, drc: &Drc, net: Option<&'a NetName>) -> Key<'a> {
    let limits = g.places.iter().flatten().map(|at| {
        let l = drc.limits_for(net, g.cu[0], *at);
        (l.clearance, l.width, l.via, l.annular)
    });
    let paired = |n: &&NetName| {
        let of = |r: &Rule| matches!(&r.scope, Scope::Pair(a, b) if a == *n || b == *n);
        p.rules.values().any(of)
    };
    (limits.collect(), net.filter(paired))
}
/// How many maps the nets need.
pub(super) fn count_classes(p: &Project, drc: &Drc, g: &Grid, nets: &[&NetName]) -> usize {
    let keys: BTreeSet<Key> = nets.iter().map(|n| key(p, g, drc, Some(n))).collect();
    keys.len().min(MAX_CLASSES)
}

impl<'a, 'n: 'a> Router<'a, 'n> {
    pub fn new(
        p: &Project,
        g: &'a Grid,
        drc: &Drc,
        (fixed, poured): (&'a [Shape], &'a [Fill]),
        order: &[&'n NetName],
        (via_cost, via_in_pad): (u32, bool),
        cancel: &'a Cancel,
    ) -> Self {
        // Tables: one for every kind of net on the board. The first is for keepouts.
        let mut keys: BTreeMap<Key, usize> = BTreeMap::new();
        let mut heads: Vec<Option<&NetName>> = vec![None];
        let mut table_of: BTreeMap<Option<&'a NetName>, usize> = BTreeMap::new();
        let names = fixed.iter().map(|s| s.net.as_ref());
        for n in names.chain(order.iter().map(|n| Some(*n))).chain([None]) {
            table_of.entry(n).or_insert_with(|| {
                *keys.entry(key(p, g, drc, n)).or_insert_with(|| {
                    heads.push(n);
                    heads.len() - 1
                })
            });
        }
        // shortcut: more than MAX_CLASSES kinds of nets share the last map with the strictest of their rules; use
        // one map per kind when boards with that many net classes appear.
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for n in order {
            let t = table_of[&Some(*n)];
            if groups.iter().any(|g| g.contains(&t)) {
                continue;
            }
            if groups.len() < MAX_CLASSES {
                groups.push(vec![t]);
            } else if let Some(last) = groups.last_mut() {
                last.push(t);
            }
        }
        let n = g.plane();
        let blocked = |i: usize| if g.inside[i % n] { FREE } else { SHARED };
        let mut classes: Vec<Class> = (groups.iter())
            .map(|members| {
                let rules = members.iter().map(|t| NetRules::new(g, drc, heads[*t]));
                let rules = rules.reduce(NetRules::strictest);
                let need = |t: usize| -> Vec<f64> {
                    let at = |p: &Pt| {
                        let one = |m: &usize| drc.need(heads[*m], heads[t], *p).0 as f64;
                        members.iter().map(one).fold(0.0, f64::max)
                    };
                    let all = g.places.iter();
                    all.map(|ps| ps.iter().map(at).fold(0.0, f64::max))
                        .collect()
                };
                let mut needs = vec![vec![0.0; g.places.len()]];
                needs.extend((1..heads.len()).map(need));
                let cell = |i| Cell {
                    own: [blocked(i); 3],
                    used: [0; 3],
                };
                Class {
                    rules: rules.unwrap_or_default(),
                    needs,
                    cells: (0..n * g.cu.len()).map(cell).collect(),
                    spots: (0..n).map(|i| (blocked(i), 0)).collect(),
                }
            })
            .collect();
        let id: BTreeMap<&NetName, u16> = (order.iter().zip(1..)).map(|(n, i)| (*n, i)).collect();
        let tables: Vec<usize> = fixed
            .iter()
            .map(|s| match s.kind {
                Kind::Keepout => 0,
                _ => table_of[&s.net.as_ref()],
            })
            .collect();
        for c in &mut classes {
            let mut marks = Vec::new();
            for (s, &t) in fixed.iter().zip(&tables) {
                if cancel.is_cancelled() {
                    break;
                }
                let tag = (s.net.as_ref()).and_then(|n| id.get(n).copied());
                let tag = tag.unwrap_or(SHARED);
                marks.clear();
                c.raster(g, s, t, &mut |i, bits| marks.push((i, bits)));
                let set = |own: &mut u16| {
                    *own = if [FREE, tag].contains(own) {
                        tag
                    } else {
                        SHARED
                    }
                };
                // A via in a surface pad draws the solder off, so vias stay beside the net's own pads too.
                if s.pad && !via_in_pad && s.layers.len() < g.cu.len().max(2) {
                    for i in c.beside(g, s) {
                        c.spots[i].0 = SHARED;
                    }
                }
                for &(i, bits) in &marks {
                    if bits == VIA_BIT {
                        set(&mut c.spots[i as usize - n * g.cu.len()].0);
                        continue;
                    }
                    for k in (0..3).filter(|k| bits >> k & 1 == 1) {
                        set(&mut c.cells[i as usize].own[k]);
                    }
                }
            }
        }
        let boxed = |(i, s): (usize, &Shape)| {
            let (lo, hi) = bounds(s)?;
            let f = |p: Pt, r: f64| [p.x.0 as f64 + r, p.y.0 as f64 + r];
            let b = Rectangle::from_corners(f(lo, -s.r), f(hi, s.r));
            Some(GeomWithData::new(b, i))
        };
        let index = RTree::bulk_load(fixed.iter().enumerate().filter_map(boxed).collect());
        let mut fine = vec![false; n];
        // Pads are also too close when two tracks of the preferred width do not fit side by side on them.
        let pitch = |net: Option<&NetName>, at: Pt| {
            let l = drc.limits_for(net, F_CU, at);
            let need = width(&l) + l.clearance.unwrap_or_default();
            (need.0 as f64).clamp(FINE_PITCH, 5e6)
        };
        for (at, r) in fine_pads(p, &pitch) {
            let near = |i: &usize| dist(at, g.pt(*i)) < r;
            g.window(at, at, r)
                .filter(near)
                .for_each(|i| fine[i] = true);
        }
        let mut r = Router {
            g,
            rules: Project {
                classes: p.classes.clone(),
                rules: p.rules.clone(),
                ..Default::default()
            },
            cancel,
            fixed,
            tables,
            index,
            classes,
            nets: Vec::new(),
            poured,
            covers: Vec::new(),
            fine,
            history: vec![0; n * g.cu.len()],
            via_cost: scaled(via_cost.min(100_000) * VIA, g),
            budget: 200 + 2 * order.len() as u32,
            finished: false,
            via_in_pad,
            shy: BTreeSet::new(),
        };
        let mut ways = escape::ways(p, g, drc, poured);
        for &name in order {
            let table = table_of[&Some(name)];
            let class = groups.iter().position(|g| g.contains(&table)).unwrap_or(0);
            // Tracks stay off planes of other nets while there is another way: they would cut the plane.
            let factor = |l: usize| {
                let foreign = poured.iter().any(|f| f.layer == l && f.net != *name);
                let inner = l > 0 && l + 1 < g.cu.len();
                if foreign && inner {
                    40
                } else if foreign {
                    12
                } else {
                    10
                }
            };
            r.nets.push(Net {
                name,
                class,
                table,
                parts: Vec::new(),
                version: 0,
                dead: BTreeSet::new(),
                necks: Vec::new(),
                layer: (0..g.cu.len()).map(factor).collect(),
                escape: ways.remove(name).unwrap_or_default(),
                lo: Pt::default(),
                hi: Pt::default(),
                wire: None,
                fail: None,
            });
        }
        r.set_fills(poured);
        r
    }
    /// May the first net put a track of the preferred width, or a via, at this node?
    #[cfg(test)]
    pub fn track_open(&self, j: usize) -> bool {
        [FREE, 1].contains(&self.classes[0].cells[j].own[PREF])
    }
    #[cfg(test)]
    pub fn via_open(&self, i: usize) -> bool {
        [FREE, 1].contains(&self.classes[0].spots[i].0)
    }
    /// Finds the joined copper of each net and the ways out of it.
    fn set_fills(&mut self, fills: &[Fill]) {
        let changed = |n: &NetName| self.covers.is_empty() || fills.iter().any(|f| f.net == *n);
        let todo: Vec<usize> = (0..self.nets.len())
            .filter(|&x| changed(self.nets[x].name))
            .collect();
        for x in todo {
            let (own, group, on) = groups(self.fixed, fills, self.nets[x].name);
            let mut parts: BTreeMap<usize, Part> = BTreeMap::new();
            let mut necks = Vec::new();
            // Copper with pads that are not asked for is left alone, unless an asked one is on it.
            let mut others = BTreeSet::new();
            for (s, c) in own.iter().zip(&group) {
                let part = parts.entry(*c).or_default();
                part.pad |= s.goal;
                if s.pad && !s.goal {
                    others.insert(*c);
                }
                let reach = bounds(s).map_or(0.0, |b| dist(b.0, b.1) / 2.0) + s.r + 500_000.0;
                for (&a, &l) in
                    (s.anchors.iter()).flat_map(|a| s.layers.iter().map(move |l| (a, l)))
                {
                    let (nodes, tight) = self.access(x, (a, reach), l);
                    if tight {
                        necks.push((a, reach));
                    }
                    part.nodes.extend(nodes.into_iter().map(|i| (i, a, 0, ANY)));
                }
            }
            for (f, c) in on.iter().zip(&group[own.len()..]) {
                parts.entry(*c).or_default().fills.push(*f);
            }
            let pts = own.iter().filter_map(|s| bounds(s));
            let all = pts.reduce(|a, b| {
                let min = |a: Pt, b: Pt| Pt {
                    x: a.x.min(b.x),
                    y: a.y.min(b.y),
                };
                let max = |a: Pt, b: Pt| Pt {
                    x: a.x.max(b.x),
                    y: a.y.max(b.y),
                };
                (min(a.0, b.0), max(a.1, b.1))
            });
            let net = &mut self.nets[x];
            (net.lo, net.hi) = all.unwrap_or_default();
            net.necks = necks;
            net.version += 1;
            parts.retain(|c, p| p.pad || !others.contains(c));
            net.parts = parts.into_values().collect();
            for (part, k) in net.parts.iter_mut().zip(0..) {
                part.hosts = vec![k];
                part.nodes.iter_mut().for_each(|n| n.2 = k);
            }
            net.dead.clear();
        }
        let g = self.g;
        self.covers.clear();
        for (x, net) in self.nets.iter().enumerate() {
            for layer in 0..g.cu.len() {
                let of = |f: &&(usize, &Fill)| f.1.net == *net.name && f.1.layer == layer;
                let own: Vec<(usize, &Fill)> =
                    fills.iter().enumerate().filter(|f| of(&f)).collect();
                if own.is_empty() {
                    continue;
                }
                let mut piece = vec![0; g.plane()];
                for (i, f) in own {
                    f.nodes(g, &mut |k| piece[k] = i as u32 + 1);
                }
                self.covers.push(Cover {
                    net: x,
                    layer,
                    piece,
                });
            }
        }
    }
    /// Is a straight track clear of the fixed copper of other nets?
    fn clear(&self, x: usize, (p, q): (Pt, Pt), layer: usize, half: f64) -> bool {
        let c = &self.classes[self.nets[x].class];
        let node = self.g.near(q.x.0, q.y.0);
        let r = half + c.needs.iter().map(|n| most(n)).fold(0.0, f64::max);
        let f = |a: Nm, b: Nm| (a.min(b).0 as f64 - r, a.max(b).0 as f64 + r);
        let ((x0, x1), (y0, y1)) = (f(p.x, q.x), f(p.y, q.y));
        let near = AABB::from_corners([x0, y0], [x1, y1]);
        self.index.locate_in_envelope_intersecting(&near).all(|e| {
            let s = &self.fixed[e.data];
            !s.layers.contains(&layer)
                || (s.kind != Kind::Hole && s.net.as_ref() == Some(self.nets[x].name))
                || s.dist_seg(p, q) >= c.need(self.g, node, s, self.tables[e.data]) + half
        })
    }
    /// Track between an exact point and its node: level, and the corner that keeps both halves at 45 degrees.
    fn stub(&self, x: usize, a: Pt, j: usize) -> (usize, Option<Pt>) {
        let (n, b) = (self.g.plane(), self.g.pt(j));
        let rules = &self.classes[self.nets[x].class].rules;
        let (dx, dy) = ((b.x - a.x).0, (b.y - a.y).0);
        let m = dx.abs().min(dy.abs());
        let by = Pt::new(m * dx.signum(), m * dy.signum());
        let straight = m == 0 || dx.abs() == dy.abs();
        for (level, half) in [(PREF, &rules.half), (NECK, &rules.neck)] {
            let ok = |p: Pt, q: Pt| self.clear(x, (p, q), j / n, half[self.g.ctx[j % n]]);
            let bend = [a + by, b - by].into_iter().filter(|_| !straight);
            let bend = bend.into_iter().find(|k| ok(a, *k) && ok(*k, b));
            if bend.is_some() || ok(a, b) {
                return (level, bend);
            }
        }
        (NECK, None)
    }
    /// Clear nodes around an off-grid connection point, and whether only a narrow track can leave it.
    fn access(&self, x: usize, (p, reach): (Pt, f64), layer: usize) -> (Vec<u32>, bool) {
        let g = self.g;
        let c = &self.classes[self.nets[x].class];
        let id = x as u16 + 1;
        let at = |v: Nm, o: Nm| (v - o).0.div_euclid(g.cell);
        let (cx, cy) = (at(p.x, g.min.x), at(p.y, g.min.y));
        let ring = |r: i64| {
            let ys = (cy - r).max(0)..=(cy + 1 + r).min(g.h - 1);
            ys.flat_map(move |y| {
                ((cx - r).max(0)..=(cx + 1 + r).min(g.w - 1)).map(move |x| (y * g.w + x) as usize)
            })
        };
        let open = |r: i64, level: usize| -> Vec<u32> {
            let mut out: Vec<(i64, u32)> = ring(r)
                .filter(|&i| {
                    let j = layer * g.plane() + i;
                    let half = if level == PREF {
                        &c.rules.half
                    } else {
                        &c.rules.neck
                    };
                    [FREE, id].contains(&c.cells[j].own[level])
                        && self.clear(x, (p, g.pt(i)), layer, half[g.ctx[i]])
                })
                .map(|i| (dist(p, g.pt(i)) as i64, (layer * g.plane() + i) as u32))
                .collect();
            out.sort_unstable();
            out.truncate(8);
            out.into_iter().map(|e| e.1).collect()
        };
        // Farther nodes: past the ends of the pads beside it, when no line of nodes fits between them.
        let far = (reach.min(3e6) / g.cell as f64) as i64;
        for (r, level) in [(0, PREF), (0, NECK), (far, PREF), (far, NECK)] {
            let nodes = open(r, level);
            if !nodes.is_empty() {
                return (nodes, level == NECK);
            }
        }
        (vec![], true)
    }
    /// Cost and level of a track at node `j`; None if a rule forbids it.
    #[inline]
    fn enter(
        &self,
        net: &Net,
        id: u16,
        j: usize,
        v: &Visit,
        epoch: u32,
        mood: Mood,
    ) -> Option<(u32, usize)> {
        let cell = &self.classes[net.class].cells[j];
        let free = |k: usize| cell.own[k] == FREE || cell.own[k] == id;
        if !free(NECK) && !mood.through {
            return None;
        }
        let bits = if v.mine == epoch { v.bits } else { 0 };
        let others = |k: usize| u32::from(cell.used[k]).saturating_sub(u32::from(bits >> k & 1));
        let wide = free(PREF);
        if wide && others(PREF) == 0 {
            let spare = free(ROOM) && others(ROOM) == 0;
            return Some((if spare { 0 } else { 3 }, PREF));
        }
        let i = j % self.g.plane();
        let neck = self.fine[i] || net.necks.iter().any(|n| dist(n.0, self.g.pt(i)) < n.1);
        if mood.through {
            let level = if neck { NECK } else { PREF };
            let price = match (free(level), others(level)) {
                (false, _) => WALL,
                (true, 1..) => RIVAL,
                _ => 0,
            };
            return self.g.inside[i].then_some((price, level));
        }
        if neck && others(NECK) == 0 {
            return Some((6, NECK));
        }
        let level = if wide { PREF } else { NECK };
        if mood.strict || !(wide || neck) {
            return None;
        }
        Some((
            (10 + u32::from(self.history[j])).saturating_mul(mood.share * others(level)) / 8,
            level,
        ))
    }
    /// Cheapest path from one part to any other: nodes from start to end.
    fn path(
        &self,
        x: usize,
        parts: &[Part],
        from: usize,
        s: &mut Scratch,
        mood: Mood,
    ) -> Option<Vec<u32>> {
        // A sharp corner is better than no track.
        let bound = || parts.iter().flat_map(|p| &p.nodes).any(|n| n.3 != ANY);
        (self.route(x, parts, from, s, mood, true)).or_else(|| {
            let again = !self.cancel.is_cancelled() && bound();
            again.then(|| self.route(x, parts, from, s, mood, false))?
        })
    }
    fn route(
        &self,
        x: usize,
        parts: &[Part],
        from: usize,
        s: &mut Scratch,
        mood: Mood,
        square: bool,
    ) -> Option<Vec<u32>> {
        let (g, n) = (self.g, self.g.plane());
        let (net, id) = (&self.nets[x], x as u16 + 1);
        let class = &self.classes[net.class];
        s.search += 1;
        let (now, epoch) = (s.search, s.net);
        let xy = |i: usize| ((i % n) as i64 % g.w, (i % n) as i64 / g.w);
        let covers: Vec<Option<&[u32]>> = (0..g.cu.len())
            .map(|l| {
                let c = self.covers.iter().find(|c| c.net == x && c.layer == l);
                c.map(|c| &c.piece[..])
            })
            .collect();
        let here: BTreeSet<u32> = parts[from].fills.iter().map(|f| *f as u32 + 1).collect();
        // Distance to the nearest goal, per block of nodes: the estimate of the rest of the way.
        let mut far = Blocks::new(g);
        // One box around all goals; exact for a net of two pads.
        let mut b = [i64::MAX / 2, i64::MAX / 2, i64::MIN / 2, i64::MIN / 2];
        for part in parts.iter().enumerate().filter(|p| p.0 != from) {
            for &(i, _, _, open) in &part.1.nodes {
                let v = &mut s.at[i as usize];
                v.open = if v.goal == now { v.open & open } else { open };
                v.goal = now;
                far.goal(xy(i as usize));
                let (x, y) = xy(i as usize);
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
            if !part.1.fills.is_empty() {
                b = [i64::MIN / 2, i64::MIN / 2, i64::MAX / 2, i64::MAX / 2];
                far.cost.fill(0);
            }
        }
        if b[2] < b[0] {
            return None;
        }
        // For goals in one place the box says it all.
        if b[2] - b[0] < i64::MAX / 4 && (b[2] - b[0]).max(b[3] - b[1]) > 2 * Blocks::SIDE {
            far.spread();
        } else {
            far.cost.fill(0);
        }

        let rest = |i: usize| {
            let (x, y) = xy(i);
            let (dx, dy) = (
                (b[0] - x).max(x - b[2]).max(0),
                (b[1] - y).max(y - b[3]).max(0),
            );
            far.at((x, y))
                .max((10 * dx.max(dy) + 4 * dx.min(dy)) as u32)
        };
        s.queue.clear();
        let seed = |j: usize, open: u8, s: &mut Scratch| {
            let v = &mut s.at[j];
            v.open = if v.seen == now || v.goal == now {
                v.open & open
            } else {
                open
            };
            (v.cost, v.seen, v.dir) = (0, now, START);
            s.queue.push(rest(j), j as u32, 0);
        };
        for &(i, _, _, open) in &parts[from].nodes {
            seed(i as usize, open, s);
        }
        // Most searches start at a pad; then the fills need no look.
        for (l, cover) in (covers.iter().enumerate()).filter(|_| !here.is_empty()) {
            for i in
                (cover.iter().flat_map(|c| c.iter().enumerate())).filter(|(_, p)| here.contains(p))
            {
                if [FREE, id].contains(&class.cells[l * n + i.0].own[NECK]) {
                    seed(l * n + i.0, ANY, s);
                }
            }
        }
        let turn = scaled(TURN, g);
        let mut pops = 0u32;
        while let Some((i, c)) = s.queue.pop() {
            pops = pops.wrapping_add(1);
            if pops.is_multiple_of(4096) && self.cancel.is_cancelled() {
                return None;
            }
            let i = i as usize;
            let v = s.at[i];
            if c > v.cost {
                continue;
            }
            let filled = |p: &[u32]| p[i % n] != 0 && !here.contains(&p[i % n]);
            if v.goal == now || covers[i / n].is_some_and(filled) {
                let mut out = vec![i as u32];
                let mut k = i;
                while s.at[k].dir != START {
                    k = match s.at[k].dir {
                        d @ 0..START => {
                            let (dx, dy) = DIRS[d as usize];
                            (k as i64 - dx - dy * g.w) as usize
                        }
                        d => (d - START - 1) as usize * n + k % n,
                    };
                    out.push(k as u32);
                }
                out.reverse();
                return Some(out);
            }
            let (px, py) = xy(i);
            let factor = net.layer[i / n]
                * if net.escape.iter().any(|w| w.wrong(px, py, i / n)) {
                    WRONG
                } else {
                    1
                };
            let relax = |j: usize, step: u32, dir: u8, s: &mut Scratch| {
                let nc = c.saturating_add(step);
                let v = &mut s.at[j];
                if v.seen != now || nc < v.cost {
                    (v.cost, v.seen, v.dir) = (nc, now, dir);
                    s.queue.push(nc.saturating_add(rest(j)), j as u32, nc);
                }
            };
            for (d, &(dx, dy)) in DIRS.iter().enumerate() {
                let (nx, ny) = (px + dx, py + dy);
                if nx < 0 || ny < 0 || nx >= g.w || ny >= g.h {
                    continue;
                }
                let j = i / n * n + (ny * g.w + nx) as usize;
                let by = (i32::from(v.dir) - d as i32).rem_euclid(8);
                let by = if v.dir >= START {
                    0
                } else {
                    by.min(8 - by) as u32
                };
                let sharp = by > 2
                    || (v.dir == START && v.open >> d & 1 == 0)
                    || (s.at[j].goal == now && s.at[j].open >> ((d + 4) % 8) & 1 == 0);
                if square && sharp {
                    continue;
                }
                let Some((extra, _)) = self.enter(net, id, j, &s.at[j], epoch, mood) else {
                    continue;
                };
                let step = if dx * dy == 0 { 10 } else { 14 } * factor / 10;
                let step = if !self.shy.is_empty() && self.shy.contains(&(j as u32)) {
                    step + SHY
                } else {
                    step
                };
                relax(j, extra.saturating_add(step + by * turn), d as u8, s);
            }
            let (own, used) = class.spots[i % n];
            let [mine, shut] = s.via[i % n];
            let used = u32::from(used).saturating_sub(u32::from(mine == epoch));
            if ![FREE, id].contains(&own) || shut == epoch || (mood.strict && used > 0) {
                continue;
            }
            for l in (0..g.cu.len()).filter(|l| *l != i / n) {
                let j = l * n + i % n;
                if let Some((extra, _)) = self.enter(net, id, j, &s.at[j], epoch, mood) {
                    let shared = if mood.through {
                        RIVAL * used.min(1)
                    } else {
                        self.via_cost.saturating_mul(mood.share * used) / 8
                    };
                    relax(
                        j,
                        self.via_cost.saturating_add(extra).saturating_add(shared),
                        START + 1 + (i / n) as u8,
                        s,
                    );
                }
            }
        }
        None
    }
    /// Way of the only net between the second and the third place, on the first layer, for a pair that comes from
    /// the first place and goes on to the last.
    pub fn centre(&self, [start, from, to, end]: [Pt; 4]) -> Option<Vec<Pt>> {
        let part = |p: Pt| {
            let nodes = self.access(0, (p, 0.0), 0).0;
            Part {
                nodes: nodes.into_iter().map(|i| (i, p, 0, ANY)).collect(),
                ..Default::default()
            }
        };
        let mut s = Scratch::new(&self.rules);
        self.begin(0, &mut s);
        let path = self.path(0, &[part(from), part(to)], 0, &mut s, STRICT)?;
        let mut out = vec![from];
        out.extend(self.stub(0, from, *path.first()? as usize).1);
        path.iter()
            .for_each(|j| push_line(&mut out, self.g.pt(*j as usize)));
        let bend = self.stub(0, to, *path.last()? as usize).1;
        bend.into_iter()
            .chain([to])
            .for_each(|p| push_line(&mut out, p));
        // As few corners as possible, none sharper than a right angle and none close together.
        let half = self.classes[0].rules.half[0];
        let mut line = vec![start, from];
        let mut i = 0;
        while i + 1 < out.len() {
            let ways = (i + 1..out.len()).rev().flat_map(|j| {
                let (a, b) = (out[i], out[j]);
                let (dx, dy) = ((b.x - a.x).0, (b.y - a.y).0);
                let m = dx.abs().min(dy.abs());
                let by = Pt::new(m * dx.signum(), m * dy.signum());
                [a + by, b - by].map(|k| (j, k, b))
            });
            let fits = |(j, k, b): &(usize, Pt, Pt)| {
                let last = *j + 1 == out.len();
                let mut way = vec![line[line.len() - 2], out[i], *k, *b];
                way.extend(last.then_some(end));
                way.dedup();
                let turns = way.windows(3).all(|w| {
                    let v = |a: Pt, b: Pt| ((b.x - a.x).0 as f64, (b.y - a.y).0 as f64);
                    let (u, v) = (v(w[0], w[1]), v(w[1], w[2]));
                    u.0 * v.0 + u.1 * v.1 >= 0.0
                });
                let inner = &way[1..way.len() - usize::from(last)];
                turns
                    && inner
                        .windows(2)
                        .all(|w| dist(w[0], w[1]) > half && self.clear(0, (w[0], w[1]), 0, half))
            };
            let (j, k, b) = ways.into_iter().find(fits)?;
            [k, b].into_iter().for_each(|p| push_line(&mut line, p));
            i = j;
        }
        line.push(end);
        Some(line)
    }
    /// Where the way of the only net changes layer: the first layer, then each place with the next layer.
    pub fn changes(&self, ends: [(Pt, &[usize]); 2]) -> Option<(usize, Vec<(Pt, usize)>)> {
        let n = self.g.plane();
        let part = |(p, layers): (Pt, &[usize])| Part {
            nodes: (layers.iter())
                .flat_map(|l| self.access(0, (p, 0.0), *l).0)
                .map(|i| (i, p, 0, ANY))
                .collect(),
            ..Default::default()
        };
        let mut s = Scratch::new(&self.rules);
        self.begin(0, &mut s);
        let path = self.path(0, &ends.map(part), 0, &mut s, STRICT)?;
        let layer = |j: u32| j as usize / n;
        let steps = path.windows(2).filter(|w| layer(w[0]) != layer(w[1]));
        let steps = steps.map(|w| (self.g.pt(w[1] as usize), layer(w[1])));
        Some((layer(*path.first()?), steps.collect()))
    }
    /// Forbids vias around the hole of a new via at `node`; `keep` leaves the node itself usable.
    fn block_holes(&self, x: usize, node: usize, keep: bool, s: &mut Scratch) {
        let g = self.g;
        let rules = &self.classes[self.nets[x].class].rules;
        let (i, r) = (node % g.plane(), |v: (Nm, Nm)| v.1.0 as f64 / 2.0);
        let gap = HOLE_GAP + r(rules.via[g.ctx[i]]);
        let far = rules.via.iter().map(|v| r(*v)).fold(0.0, f64::max);
        let at = g.pt(i);
        for j in g.window(at, at, gap + far) {
            if dist(at, g.pt(j)) < gap + r(rules.via[g.ctx[j]]) && !(keep && i == j) {
                s.via[j][1] = s.net;
            }
        }
    }
    /// First via of the path that has another one too close to it.
    fn crowded_via(&self, x: usize, path: &[u32]) -> Option<usize> {
        let (g, n) = (self.g, self.g.plane());
        let rules = &self.classes[self.nets[x].class].rules;
        let steps = path.windows(2).map(|w| (w[0] as usize, w[1] as usize));
        let vias: Vec<usize> = steps
            .filter(|w| w.0 / n != w.1 / n)
            .map(|w| w.1 % n)
            .collect();
        let drill = |i: usize| rules.via[g.ctx[i]].1.0 as f64;
        vias.iter().enumerate().find_map(|(k, &a)| {
            let close =
                |&b: &usize| dist(g.pt(a), g.pt(b)) < HOLE_GAP + (drill(a) + drill(b)) / 2.0;
            vias[k + 1..].iter().any(close).then_some(a)
        })
    }
    /// Branches of the net's wire that are free of conflicts and hang on nothing that is not.
    fn sound(&self, x: usize) -> Vec<Branch> {
        let net = &self.nets[x];
        let Some(w) = net.wire.as_ref().filter(|w| w.version == net.version) else {
            return vec![];
        };
        let fixed = w.fixed;
        let mut moved: Vec<Option<u32>> = Vec::new();
        let mut out: Vec<Branch> = Vec::new();
        for b in &w.branches {
            let host = |h: u32| {
                if h < fixed {
                    Some(h)
                } else {
                    moved.get((h - fixed) as usize).copied().flatten()
                }
            };
            let ends = (host(b.ends[0]), host(b.ends[1]));
            let (nodes, holes) = self.shared(net.class, b);
            if let ((Some(p), Some(q)), true, 0) = (ends, nodes.is_empty(), holes) {
                moved.push(Some(fixed + out.len() as u32));
                out.push(Branch {
                    ends: [p, q],
                    ..b.clone()
                });
            } else {
                moved.push(None);
            }
        }
        out
    }
    /// Prepares for the searches of one net: its own copper is not in its way.
    fn begin(&self, x: usize, s: &mut Scratch) {
        let (g, n) = (self.g, self.g.plane());
        let net = &self.nets[x];
        s.at.resize(n * g.cu.len(), Visit::default());
        s.via.resize(n, [0; 2]);
        s.net += 1;
        if let Some(old) = &net.wire {
            for &(i, bits) in &old.marks[net.class] {
                if bits == VIA_BIT {
                    s.via[i as usize - n * g.cu.len()][0] = s.net;
                } else {
                    let v = &mut s.at[i as usize];
                    (v.mine, v.bits) = (s.net, bits);
                }
            }
        }
    }
    /// Routes one net. With `mood.keep`, the good branches of its present wire stay; otherwise it is ignored.
    /// Parts that cannot be reached stay open: `Wire::missing` counts them.
    fn wire(&self, x: usize, s: &mut Scratch, mood: Mood) -> Result<Wire, String> {
        let (g, n) = (self.g, self.g.plane());
        let net = &self.nets[x];
        let class = &self.classes[net.class];
        self.begin(x, s);
        let mut out = Wire {
            version: net.version,
            fixed: net.parts.len() as u32,
            ..Default::default()
        };
        let mut parts = net.parts.clone();
        for b in if mood.keep { self.sound(x) } else { vec![] } {
            let at = |h: u32| parts.iter().position(|p| p.hosts.contains(&h));
            if let (Some(p), Some(q)) = (at(b.ends[0]), at(b.ends[1])) {
                b.holes
                    .iter()
                    .for_each(|h| self.block_holes(x, *h as usize, false, s));
                join(
                    &mut parts,
                    p,
                    q,
                    (net.parts.len() + out.branches.len()) as u32,
                    &b.nodes,
                );
                out.branches.push(b);
            }
        }
        // A part that is shut off stays out of the search.
        let mut open = 0;
        parts.retain(|p| {
            let dead = p.hosts.iter().any(|h| net.dead.contains(h));
            open += usize::from(dead && p.pad);
            !dead
        });
        while parts.iter().filter(|p| p.pad).count() > 1 {
            // The nearest copper of any part belongs to the shortest tree, so start with the smallest one.
            let size = |p: &(usize, &Part)| (!p.1.fills.is_empty(), p.1.nodes.len(), p.0);
            let pads = parts.iter().enumerate().filter(|p| p.1.pad);
            let from = pads.min_by_key(size).map_or(0, |p| p.0);
            let mut tries = 0;
            let path = loop {
                let path = self.path(x, &parts, from, s, mood);
                match path.as_ref().and_then(|p| self.crowded_via(x, p)) {
                    None => break path,
                    Some(_) if tries == 64 => break None,
                    Some(node) => self.block_holes(x, node, true, s),
                }
                tries += 1;
            };
            let Some(path) = path else {
                if self.cancel.is_cancelled() {
                    return Err("cancelled".into());
                }
                let part = parts.remove(from);
                open += 1;
                if !mood.strict {
                    out.dead.extend(part.hosts.first());
                }
                continue;
            };
            let (first, last) = (path[0], path[path.len() - 1]);
            let find = |p: &Part, i: u32| p.nodes.iter().find(|e| e.0 == i).map(|e| (e.1, e.2));
            let start = find(&parts[from], first);
            let hit = (parts.iter().enumerate())
                .filter(|p| p.0 != from)
                .find_map(|(k, p)| find(p, last).map(|at| (k, Some(at))));
            let (to, end) = hit.unwrap_or_else(|| {
                let cover = (self.covers.iter())
                    .find(|c| c.net == x && c.layer == last as usize / n)
                    .map_or(0, |c| c.piece[last as usize % n] as usize);
                let k = parts
                    .iter()
                    .position(|p| p.fills.iter().any(|f| f + 1 == cover));
                (k.unwrap_or(from), None)
            });
            // A start without an exact point lies in a fill, and fills belong to the fixed parts.
            let host = |k: usize, at: Option<(Pt, u32)>| {
                let filled = net
                    .parts
                    .iter()
                    .position(|p| p.fills.iter().any(|f| parts[k].fills.contains(f)));
                at.map_or(filled.unwrap_or(0) as u32, |a| a.1)
            };
            let mut branch = Branch {
                ends: [host(from, start), host(to, end)],
                ..Default::default()
            };
            if to == from {
                return Err("no path found that meets the clearance rules".into());
            }
            let mut layer = first as usize / n;
            let mut line = Line {
                net: net.name,
                layer: g.cu[layer],
                pts: vec![],
                limits: Limits::default(),
                neck: false,
            };
            let mut before = PREF;
            if let Some((a, _)) = start {
                let (level, bend) = self.stub(x, a, first as usize);
                before = level;
                line.pts.push(a);
                if let Some(k) = bend {
                    line.push(k, level == NECK, &s.drc, &mut branch.tracks);
                }
            }
            for (k, &j) in path.iter().enumerate() {
                let (j, p) = (j as usize, g.pt(j as usize));
                let level = self
                    .enter(net, x as u16 + 1, j, &s.at[j], s.net, mood)
                    .map_or(NECK, |e| e.1);
                if j / n != layer {
                    line.flush(&mut branch.tracks);
                    layer = j / n;
                    line.layer = g.cu[layer];
                    let (size, drill) = class.rules.via[g.ctx[j % n]];
                    // Solder must not run into a via that stands in a pad.
                    let in_pad = self.fixed.iter().any(|s| {
                        s.pad && s.net.as_ref() == Some(net.name) && s.dist_seg(p, p) == 0.0
                    });
                    let hole = (self.via_in_pad && in_pad).then_some(Hole::Capped);
                    branch.vias.push(Via {
                        net: Some(net.name.clone()),
                        at: p,
                        size,
                        drill,
                        from: g.cu[0],
                        to: g.cu[g.cu.len() - 1],
                        locked: false,
                        finish: ViaFinish {
                            hole,
                            ..Default::default()
                        },
                    });
                    branch.holes.push((j % n) as u32);
                    self.block_holes(x, j, false, s);
                    // The via reaches every layer, so later branches can leave from it on any of them.
                    let free =
                        |j: &usize| [FREE, x as u16 + 1].contains(&class.cells[*j].own[NECK]);
                    let all = (0..g.cu.len()).map(|l| l * n + j % n).filter(free);
                    branch.nodes.extend(all.map(|j| (j as u32, p, ANY)));
                }
                // The first step from the exact point is judged by its own check, the others by both ends.
                let step = if k == 0 { before } else { before.max(level) };
                line.push(p, step == NECK, &s.drc, &mut branch.tracks);
                branch.path.push((j as u32, level));
                let to = |o: Option<&u32>| {
                    let q = g.pt(*o? as usize);
                    let way = ((q.x - p.x).0.signum(), (q.y - p.y).0.signum());
                    DIRS.iter().position(|d| *d == way)
                };
                let (last, next) = (k.checked_sub(1).and_then(|k| path.get(k)), path.get(k + 1));
                let via = [last, next]
                    .into_iter()
                    .flatten()
                    .any(|o| *o as usize % n == j % n);
                let ways = [last, next].into_iter().filter_map(to);
                let open = if via {
                    ANY
                } else {
                    ways.fold(ANY, |m, d| m & beside(d))
                };
                branch.nodes.push((j as u32, p, open));
                before = level;
            }
            if let Some((b, _)) = end {
                let (level, bend) = self.stub(x, b, last as usize);
                if let Some(k) = bend {
                    line.push(k, level == NECK, &s.drc, &mut branch.tracks);
                }
                line.push(b, level == NECK, &s.drc, &mut branch.tracks);
            }
            line.flush(&mut branch.tracks);
            join(
                &mut parts,
                from,
                to,
                (net.parts.len() + out.branches.len()) as u32,
                &branch.nodes,
            );
            out.branches.push(branch);
        }
        let left = parts.iter().filter(|p| p.pad).count();
        out.missing = (open + left).saturating_sub(1);
        self.mark(x, &mut out);
        Ok(out)
    }
    /// Works out what the copper of the wire takes from every class.
    fn mark(&self, x: usize, w: &mut Wire) {
        let shapes = wire_shapes(w, &self.g.cu);
        w.marks = (self.classes.iter())
            .map(|c| {
                let mut list = Vec::new();
                for s in &shapes {
                    let table = if s.kind == Kind::Hole {
                        0
                    } else {
                        self.nets[x].table
                    };
                    c.raster(self.g, s, table, &mut |i, bits| list.push((i, bits)));
                }
                list.sort_unstable();
                list.dedup_by(|b, a| {
                    a.0 == b.0 && {
                        a.1 |= b.1;
                        true
                    }
                });
                list
            })
            .collect();
    }
    fn put(&mut self, x: usize, wire: Option<Wire>) {
        let all = self.g.plane() * self.g.cu.len();
        if let Some(w) = &wire {
            self.nets[x].dead.extend(&w.dead);
        }
        let old = std::mem::replace(&mut self.nets[x].wire, wire);
        for (w, up) in [(old.as_ref(), false), (self.nets[x].wire.as_ref(), true)] {
            let Some(w) = w else { continue };
            for (c, marks) in self.classes.iter_mut().zip(&w.marks) {
                let step = |v: &mut u16| {
                    *v = if up {
                        v.saturating_add(1)
                    } else {
                        v.saturating_sub(1)
                    }
                };
                for &(i, bits) in marks {
                    if bits == VIA_BIT {
                        step(&mut c.spots[i as usize - all].1);
                        continue;
                    }
                    for k in (0..3).filter(|k| bits >> k & 1 == 1) {
                        step(&mut c.cells[i as usize].used[k]);
                    }
                }
            }
        }
    }
    /// Track nodes and via places of the branch where another routed net is too close.
    fn shared(&self, class: usize, b: &Branch) -> (Vec<u32>, usize) {
        let c = &self.classes[class];
        let path = (b.path.iter()).filter(|(j, level)| c.cells[*j as usize].used[*level] > 1);
        let holes = b.holes.iter().filter(|i| c.spots[**i as usize].1 > 1);
        (path.map(|e| e.0).collect(), holes.count())
    }
    fn conflicts(&self, x: usize) -> (Vec<u32>, usize) {
        let net = &self.nets[x];
        let all = net.wire.iter().flat_map(|w| &w.branches);
        all.map(|b| self.shared(net.class, b))
            .fold((vec![], 0), |mut a, b| {
                a.0.extend(b.0);
                (a.0, a.1 + b.1)
            })
    }
    fn clash(&self, x: usize) -> bool {
        let (a, b) = self.conflicts(x);
        !a.is_empty() || b > 0
    }
    /// Next nets to search side by side: far apart if possible, so that they do not fight for the same space.
    fn batch(&self, todo: &mut Vec<usize>, fill: bool) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        let mut k = 0;
        while k < todo.len().min(4 * BATCH) && out.len() < BATCH {
            let a = &self.nets[todo[k]];
            let apart = |b: &usize| {
                let b = &self.nets[*b];
                a.hi.x < b.lo.x || b.hi.x < a.lo.x || a.hi.y < b.lo.y || b.hi.y < a.lo.y
            };
            if out.iter().all(apart) {
                out.push(todo.remove(k));
            } else {
                k += 1;
            }
        }
        if fill {
            let more = (BATCH - out.len()).min(todo.len());
            out.extend(todo.drain(..more));
        }
        out
    }
    fn search(
        &self,
        nets: &[usize],
        pool: &mut [Scratch],
        mood: Mood,
    ) -> Vec<Result<Wire, String>> {
        let found = each(pool, nets.len(), |k, s| self.wire(nets[k], s, mood));
        // A thread that died leaves its nets out.
        let lost = || Err("the search stopped with an internal error".to_string());
        found.into_iter().map(|w| w.unwrap_or_else(lost)).collect()
    }
    /// Open nets, then open connections; less is better.
    pub fn score(&self) -> (usize, usize) {
        let missing = |n: &Net| n.wire.as_ref().map_or(n.parts.len(), |w| w.missing);
        let open = self.nets.iter().filter(|n| !n.whole());
        open.fold((0, 0), |a, n| (a.0 + 1, a.1 + missing(n)))
    }
    /// Are only a few nets open, and not because fixed copper shuts them off? Another order may do then.
    pub fn close(&self) -> bool {
        let open = |x: &usize| {
            let w = self.nets[*x].wire.as_ref();
            !w.is_some_and(|w| self.whole(*x, w))
        };
        let open = (0..self.nets.len()).filter(open).count();
        open > 0 && open <= self.nets.len() / 20
    }
    /// Is only that open which fixed copper shuts off?
    fn whole(&self, x: usize, w: &Wire) -> bool {
        w.missing <= self.nets[x].dead.len()
    }

    fn pool(&self) -> Vec<Scratch> {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let bytes = self.history.len() * size_of::<Visit>();
        let threads = cores.min(BATCH).min(400_000_000 / bytes.max(1)).max(1);
        (0..threads).map(|_| Scratch::new(&self.rules)).collect()
    }
    /// Routes all nets; afterwards every wire is free of conflicts and the other nets have a reason.
    pub fn run(&mut self, passes: u32, progress: &mut dyn FnMut(f32)) {
        let mut pool = self.pool();
        let total = self.nets.len().max(1) as f32;
        let mut done = 0.0f32;
        let mut tell = |v: f32| {
            done = done.max(v);
            progress(done);
        };
        let ready = |r: &Self, x: &usize| r.nets[*x].fail.is_none();
        let mut todo: Vec<usize> = (0..self.nets.len()).filter(|x| ready(self, x)).collect();
        let mut share = 8u32;
        // Fewest nets in conflict so far, and the pass that got there.
        let mut best = (usize::MAX, 0);
        for pass in 0..passes {
            let first = todo.len().max(1) as f32;
            while !todo.is_empty() && !self.cancel.is_cancelled() {
                // Rivals in one batch would dodge each other's old place and meet again.
                let mut batch = self.batch(&mut todo, first > 2.0 * BATCH as f32);
                // Somebody else may have made way in the meantime.
                batch.retain(|x| self.nets[*x].wire.is_none() || self.clash(*x));
                let mood = Mood {
                    share,
                    strict: false,
                    keep: true,
                    through: false,
                };
                for (x, w) in batch.iter().zip(self.search(&batch, &mut pool, mood)) {
                    match w {
                        Ok(w) => self.put(*x, Some(w)),
                        Err(e) => {
                            self.put(*x, None);
                            self.nets[*x].fail = Some(e);
                        }
                    }
                }
                let part = 1.0 - todo.len() as f32 / first;
                tell(if pass == 0 {
                    0.4 * part
                } else {
                    0.4 + 0.4 * (pass as f32 - 1.0 + part) / passes as f32
                });
            }
            if self.cancel.is_cancelled() {
                return;
            }
            for x in 0..self.nets.len() {
                let (nodes, holes) = self.conflicts(x);
                if !nodes.is_empty() || holes > 0 {
                    todo.push(x);
                }
                for j in nodes {
                    self.history[j as usize] = self.history[j as usize].saturating_add(4);
                }
            }
            tell(0.4 + 0.4 * (1.0 - todo.len() as f32 / total) * 0.9);
            if todo.len() < best.0 {
                best = (todo.len(), pass);
            }
            // What is left now is a few knots; `settle` unties those.
            if pass >= best.1 + PATIENCE {
                todo.clear();
            }
            if todo.is_empty() {
                todo = self.cut_off();
                if todo.is_empty() {
                    break;
                }
            }
            share = (share * 3 / 2 + 1).min(400);
        }
        self.settle(&mut pool);
        tell(0.8);
        self.tidy(&mut pool, &mut tell);
        self.fill_in(&mut pool);
    }
    /// Pads of a poured net, by number in `spokes`, that new tracks leave fewer than two of them, and those nets.
    fn starved(&self, spokes: &[Spokes]) -> Vec<(usize, Vec<usize>)> {
        let drc = Drc::new(&self.rules);
        let wires: Vec<Vec<Shape>> = (self.nets.iter())
            .map(|n| {
                n.wire
                    .iter()
                    .flat_map(|w| wire_shapes(w, &self.g.cu))
                    .collect()
            })
            .collect();
        let needs = self.classes.iter().flat_map(|c| &c.needs);
        let far = needs.map(|n| most(n)).fold(0.0, f64::max);
        let takes = |all: &[Shape], (n, l, _): &Spokes, p: Pt| {
            all.iter().any(|s| {
                let foreign = s.net.as_ref().is_some_and(|o| o != n);
                if !foreign || !s.layers.contains(l) || self.cancel.is_cancelled() {
                    return false;
                }
                // The rule is only read for what is near: that is the slow part.
                let d = s.dist_seg(p, p);
                d < far && d < drc.need(Some(n), s.net.as_ref(), p).0 as f64
            })
        };
        let one = |(k, s): (usize, &Spokes)| {
            let by = |p: &Pt| (0..wires.len()).find(|x| takes(&wires[*x], s, *p));
            let gone: Vec<usize> = s.2.iter().filter_map(by).collect();
            (s.2.len() - gone.len() < 2).then_some((k, gone))
        };
        spokes.iter().enumerate().filter_map(one).collect()
    }
    /// Pads that hang on a pour by spokes, and the places just outside where the pour reaches them now.
    fn spokes(&self) -> Vec<Spokes> {
        let mut out = Vec::new();
        for s in self.fixed.iter().filter(|s| s.pad) {
            let (Some(net), Some((lo, hi))) = (&s.net, bounds(s)) else {
                continue;
            };
            let out_by = Nm((s.r + cc_drc::THERMAL_GAP.0 as f64) as i64 + 100_000);
            let mid = Pt::new((lo.x + hi.x).0 / 2, (lo.y + hi.y).0 / 2);
            let at = |x, y| Pt { x, y };
            let all = [
                at(lo.x - out_by, mid.y),
                at(hi.x + out_by, mid.y),
                at(mid.x, lo.y - out_by),
                at(mid.x, hi.y + out_by),
            ];
            for &l in &s.layers {
                let mine = self.poured.iter().filter(|f| f.layer == l && f.net == *net);
                let polys: Vec<&Poly> = mine.map(|f| &f.poly).collect();
                let covered = |p: &Pt| {
                    let inside = |f: &&Poly| {
                        in_ring(*p, &f.outer) && !f.holes.iter().any(|h| in_ring(*p, h))
                    };
                    polys.iter().any(inside)
                };
                let live: Vec<Pt> = all.into_iter().filter(covered).collect();
                if live.len() > 1 {
                    out.push((net.clone(), l, live));
                }
            }
        }
        out
    }
    /// Lays nets again that leave a pad fewer than two spokes, where that costs no via and hardly any length.
    fn keep_spokes(&mut self, pool: &mut [Scratch]) {
        let drc = Drc::new(&self.rules);
        let spokes = self.spokes();
        let mut now = self.starved(&spokes);
        let todo: BTreeSet<usize> = now.iter().flat_map(|s| s.1.clone()).collect();
        for x in todo {
            if self.cancel.is_cancelled() {
                break;
            }
            let half = most(&self.classes[self.nets[x].class].rules.half);
            for (k, _) in &now {
                let (n, l, at) = &spokes[*k];
                for p in at.iter().filter(|_| n != self.nets[x].name) {
                    let r = half + drc.need(Some(n), Some(self.nets[x].name), *p).0 as f64;
                    let near = self.g.window(*p, *p, r);
                    let near = near.filter(|i| dist(self.g.pt(*i), *p) < r + self.g.half_diag);
                    let layer = l * self.g.plane();
                    self.shy.extend(near.map(|i| (layer + i) as u32));
                }
            }
            // No new vias for this.
            let via_cost = self.via_cost;
            self.via_cost = via_cost.saturating_mul(5);
            let found = self.search(&[x], pool, STRICT).pop();
            self.via_cost = via_cost;
            self.shy.clear();
            let (Some(Ok(new)), Some(old)) = (found, self.nets[x].wire.clone()) else {
                continue;
            };
            let size = |w: &Wire| (w.missing, w.vias().count(), w.tracks().count());
            let long = |w: &Wire| w.tracks().map(|t| interactive::length(&t.seg)).sum::<f64>();
            let ((a, b, c), (d, e, f)) = (size(&new), size(&old));
            if a > d || b > e || c > f + 2 || long(&new) > long(&old) + SPOKE {
                continue;
            }
            self.put(x, Some(new));
            let next = self.starved(&spokes);
            if self.clash(x) || next.len() >= now.len() {
                self.put(x, Some(old));
            } else {
                now = next;
            }
        }
    }
    /// Takes over routing that is already there, in the order of the nets, and lays each net again where that is
    /// better.
    pub fn improve(&mut self, copper: Vec<(Vec<Track>, Vec<Via>)>, tell: &mut dyn FnMut(f32)) {
        self.finished = true;
        for (x, (tracks, vias)) in copper.into_iter().enumerate() {
            if self.cancel.is_cancelled() {
                return;
            }
            let branch = Branch {
                tracks,
                vias,
                ..Default::default()
            };
            let net = &self.nets[x];
            let mut wire = Wire {
                branches: vec![branch],
                fixed: net.parts.len() as u32,
                version: net.version,
                ..Default::default()
            };
            let own = self
                .fixed
                .iter()
                .filter(|s| s.net.as_ref() == Some(net.name));
            let mut shapes: Vec<Shape> = own.cloned().collect();
            shapes.extend(wire_shapes(&wire, &self.g.cu));
            let (own, group, _) = groups(&shapes, self.poured, net.name);
            wire.missing = pad_groups(&own, &group).len().saturating_sub(1);
            self.mark(x, &mut wire);
            self.put(x, Some(wire));
        }
        let mut pool = self.pool();
        let spokes = self.spokes();
        let hungry = self.starved(&spokes);
        let old: Vec<Option<Wire>> = self.nets.iter().map(|n| n.wire.clone()).collect();
        self.tidy(&mut pool, tell);
        // A net that takes a spoke on its new way goes back; `improve` checks the result.
        for (k, by) in self.starved(&spokes) {
            if !hungry.iter().any(|h| h.0 == k) {
                by.into_iter().for_each(|x| self.put(x, old[x].clone()));
            }
        }
    }
    /// The nets that are still not whole take the space that is left, as far as it goes.
    fn fill_in(&mut self, pool: &mut [Scratch]) {
        for x in 0..self.nets.len() {
            let now = (self.nets[x].wire.as_ref()).map_or(usize::MAX, |w| w.missing);
            if now == 0 || self.cancel.is_cancelled() {
                continue;
            }
            let dead = std::mem::take(&mut self.nets[x].dead);
            let old = self.nets[x].wire.clone();
            let found = self.search(&[x], pool, STRICT).pop();
            self.nets[x].dead = dead;
            let Some(Ok(w)) = found.filter(|w| w.as_ref().is_ok_and(|w| w.missing < now)) else {
                continue;
            };
            let cuts = !self.poured.is_empty() && !w.branches.is_empty();
            self.put(x, Some(w));
            if cuts {
                let fills = self.fills_now();
                let cut = |y: usize| self.nets[y].wire.is_some() && !self.joined(y, &fills);
                if (0..self.nets.len()).any(cut) {
                    self.put(x, old);
                }
            }
        }
    }
    /// Takes out the nets whose pour the new tracks cut apart, and returns those that can be routed again.
    fn cut_off(&mut self) -> Vec<usize> {
        if self.poured.is_empty() {
            return vec![];
        }
        let fills = self.fills_now();
        let mut lost: Vec<usize> = (0..self.nets.len())
            .filter(|&x| self.nets[x].wire.is_some() && !self.joined(x, &fills))
            .collect();
        if !lost.is_empty() {
            self.set_fills(&fills);
        }
        lost.iter().for_each(|&x| self.put(x, None));
        lost.retain(|&x| self.nets[x].fail.is_none());
        lost
    }
    fn fills_now(&self) -> Vec<Fill> {
        let mut fills = self.poured.to_vec();
        let wires = self.nets.iter().filter_map(|n| n.wire.as_ref());
        let shapes: Vec<Shape> = wires.flat_map(|w| wire_shapes(w, &self.g.cu)).collect();
        cut_fills(&mut fills, &shapes, &Drc::new(&self.rules));
        fills
    }
    /// Are all pads of the net connected through its copper and the pours?
    fn joined(&self, x: usize, fills: &[Fill]) -> bool {
        let net = &self.nets[x];
        if !fills.iter().any(|f| f.net == *net.name) {
            return true;
        }
        let mut shapes: Vec<Shape> = self
            .fixed
            .iter()
            .filter(|s| s.net.as_ref() == Some(net.name))
            .cloned()
            .collect();
        shapes.extend(net.wire.iter().flat_map(|w| wire_shapes(w, &self.g.cu)));
        let (own, group, _) = groups(&shapes, fills, net.name);
        pad_groups(&own, &group).len() <= 1 + net.wire.as_ref().map_or(0, |w| w.missing)
    }
    /// Takes out nets until no conflict is left, then gives each a last try in the space that remains.
    fn settle(&mut self, pool: &mut [Scratch]) {
        let mut out: Vec<usize> = Vec::new();
        while !self.cancel.is_cancelled() {
            let score = |x: usize| {
                let (nodes, holes) = self.conflicts(x);
                (nodes.len() + 10 * holes, x)
            };
            let Some((1.., x)) = (0..self.nets.len()).map(score).max() else {
                break;
            };
            self.put(x, None);
            out.push(x);
        }
        for x in out.into_iter().rev() {
            match self.search(&[x], pool, STRICT).pop() {
                Some(Ok(w)) if self.whole(x, &w) => self.put(x, Some(w)),
                _ if self.make_way(x, pool) => {}
                _ => {}
            }
        }
    }
    /// Lays the net across others, takes those out and routes them the same way, until nobody is left out.
    /// If that does not end soon, everything stays as it was.
    fn make_way(&mut self, x: usize, pool: &mut [Scratch]) -> bool {
        let mut before: BTreeMap<usize, Option<Wire>> = BTreeMap::new();
        let mut queue = std::collections::VecDeque::from([x]);
        let mood = Mood {
            share: 100,
            strict: false,
            keep: true,
            through: false,
        };
        for _ in 0..self.budget.min(100) {
            self.budget -= 1;
            let Some(y) = queue.pop_front() else {
                return true;
            };
            let found = self.search(&[y], pool, mood).pop();
            let Some(Ok(w)) = found.filter(|w| w.as_ref().is_ok_and(|w| w.dead.is_empty())) else {
                break;
            };
            before.entry(y).or_insert(None);
            self.put(y, Some(w));
            for j in self.conflicts(y).0 {
                self.history[j as usize] = self.history[j as usize].saturating_add(10);
            }
            for z in 0..self.nets.len() {
                if z != y && self.clash(z) {
                    before.entry(z).or_insert_with(|| self.nets[z].wire.clone());
                    self.put(z, None);
                    queue.push_back(z);
                }
            }
        }
        if queue.is_empty() {
            return true;
        }
        for &y in before.keys() {
            self.put(y, None);
        }
        for (y, w) in before {
            self.put(y, w);
        }
        false
    }
    /// Routes each net once more in the space that is really free: detours and vias from the negotiation go away.
    fn tidy(&mut self, pool: &mut [Scratch], tell: &mut dyn FnMut(f32)) {
        // The negotiation takes vias for dearer than they are: it leaves too many otherwise.
        self.via_cost = self.via_cost * 10 / VIA;
        let via = self.via_cost as f64 / 10.0 * self.g.cell as f64;
        let turn = f64::from(TURN) * 25_000.0;
        let long = |w: &Wire| {
            let len = |t: &Track| {
                let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = t.seg;
                // Hand-drawn lines at other angles may get a little longer.
                let (dx, dy) = ((b.x - a.x).0.abs(), (b.y - a.y).0.abs());
                let askew = dx != 0 && dy != 0 && dx != dy;
                dist(a, b) * if askew { 1.1 } else { 1.0 }
            };
            w.tracks().map(len).sum::<f64>()
        };
        let price = |w: &Wire| {
            let bends = w.tracks().count() as f64 * turn;
            long(w) + via * w.vias().count() as f64 + bends
        };
        const ROUNDS: usize = 2;
        for round in 0..ROUNDS {
            let mut todo: Vec<usize> = (0..self.nets.len())
                .filter(|x| self.nets[*x].wire.is_some())
                .collect();
            let all = todo.len().max(1) as f32;
            while !todo.is_empty() && !self.cancel.is_cancelled() {
                let batch = self.batch(&mut todo, true);
                for (&x, w) in batch.iter().zip(self.search(&batch, pool, STRICT)) {
                    let (Ok(new), Some(old)) = (w, self.nets[x].wire.clone()) else {
                        continue;
                    };
                    if (new.missing, price(&new)) >= (old.missing, price(&old) - 1.0) {
                        continue;
                    }
                    let size = |w: &Wire| (w.vias().count(), long(w));
                    let ((a, len), (b, was)) = (size(&new), size(&old));
                    if self.finished && !(a < b || (a == b && len <= was + 1.0)) {
                        continue;
                    }
                    self.put(x, Some(new));
                    if self.clash(x) {
                        self.put(x, Some(old));
                    }
                }
                let part = 1.0 - todo.len() as f32 / all;
                tell(0.8 + 0.15 * (round as f32 + part) / ROUNDS as f32);
            }
        }
        if self.cancel.is_cancelled() || self.poured.is_empty() || self.finished {
            return;
        }
        self.keep_spokes(pool);
        // The tracks have moved: nets whose pour is cut now get new tracks, and those may cut the next pour.
        for last in (0..8).map(|round| round == 7) {
            let lost = self.cut_off();
            if lost.is_empty() {
                break;
            }
            for x in lost {
                match self.search(&[x], pool, STRICT).pop() {
                    Some(Ok(w)) if !last && self.whole(x, &w) => self.put(x, Some(w)),
                    _ if !last && self.make_way(x, pool) => {}
                    _ => {}
                }
            }
        }
    }
}
/// Lower bound of the cost to a goal for blocks of `Blocks::SIDE` x `Blocks::SIDE` nodes.
struct Blocks {
    w: usize,
    cost: Vec<u32>,
}
impl Blocks {
    const SIDE: i64 = 8;
    fn new(g: &Grid) -> Self {
        let w = (g.w / Self::SIDE + 1) as usize;
        let h = (g.h / Self::SIDE + 1) as usize;
        Blocks {
            w,
            cost: vec![u32::MAX / 2; w * h],
        }
    }
    fn goal(&mut self, (x, y): (i64, i64)) {
        self.cost[(y / Self::SIDE) as usize * self.w + (x / Self::SIDE) as usize] = 0;
    }
    /// Two sweeps give the exact distance on an empty 45-degree grid.
    fn spread(&mut self) {
        let (w, h) = (self.w as i64, (self.cost.len() / self.w) as i64);
        let side = Self::SIDE as u32;
        let mut sweep = |dirs: [(i64, i64, u32); 4], back: bool| {
            for k in 0..w * h {
                let k = if back { w * h - 1 - k } else { k };
                let (x, y) = (k % w, k / w);
                for (dx, dy, step) in dirs {
                    let (u, v) = (x + dx, y + dy);
                    if u >= 0 && v >= 0 && u < w && v < h {
                        let via = self.cost[(v * w + u) as usize] + step * side;
                        self.cost[k as usize] = self.cost[k as usize].min(via);
                    }
                }
            }
        };
        sweep([(-1, 0, 10), (0, -1, 10), (-1, -1, 14), (1, -1, 14)], false);
        sweep([(1, 0, 10), (0, 1, 10), (1, 1, 14), (-1, 1, 14)], true);
        // The goal may be at the near side of its block and the start at the far side of its own.
        for c in &mut self.cost {
            *c = c.saturating_sub(14 * side);
        }
    }
    fn at(&self, (x, y): (i64, i64)) -> u32 {
        self.cost[(y / Self::SIDE) as usize * self.w + (x / Self::SIDE) as usize]
    }
}
/// `f` for each number below `count`, side by side; the results are in order.
fn each<T: Send>(
    pool: &mut [Scratch],
    count: usize,
    f: impl Fn(usize, &mut Scratch) -> T + Sync,
) -> Vec<Option<T>> {
    let next = AtomicUsize::new(0);
    let work = |s: &mut Scratch| {
        let mut out = Vec::new();
        loop {
            let k = next.fetch_add(1, Ordering::Relaxed);
            if k >= count {
                return out;
            }
            out.push((k, f(k, s)));
        }
    };
    let mut found = BTreeMap::new();
    if count == 1 || pool.len() == 1 {
        found.extend(pool.first_mut().map(work).unwrap_or_default());
    } else {
        std::thread::scope(|t| {
            let threads: Vec<_> = (pool.iter_mut().take(count))
                .map(|s| t.spawn(|| work(s)))
                .collect();
            for h in threads {
                found.extend(h.join().unwrap_or_default());
            }
        });
    }
    (0..count).map(|k| found.remove(&k)).collect()
}
/// Joins two parts with the branch `host` between them.
fn join(parts: &mut Vec<Part>, a: usize, b: usize, host: u32, nodes: &[(u32, Pt, u8)]) {
    let old = if a == b {
        Part::default()
    } else {
        std::mem::take(&mut parts[b])
    };
    let part = &mut parts[a];
    part.pad |= old.pad;
    part.nodes.extend(old.nodes);
    part.nodes
        .extend(nodes.iter().map(|n| (n.0, n.1, host, n.2)));
    part.fills.extend(old.fills);
    part.hosts.extend(old.hosts);
    part.hosts.push(host);
    if a != b {
        parts.remove(b);
    }
}
fn scaled(cost: u32, g: &Grid) -> u32 {
    (u64::from(cost) * 250_000 / g.cell as u64) as u32
}
fn wire_shapes(w: &Wire, cu: &[LayerId]) -> Vec<Shape> {
    let tracks = w.tracks().filter_map(|t| match t.seg {
        Seg::Line { a, b } => Some(track_shape(a, b, cu.iter().position(|l| *l == t.layer)?, t)),
        Seg::Arc { .. } => None,
    });
    tracks
        .chain(w.vias().flat_map(|v| via_shapes(v, cu)))
        .collect()
}
/// Pads that lie closer than `pitch` to another pad of their part: centre and the reach of a neck.
pub(super) fn fine_pads(
    p: &Project,
    pitch: &dyn Fn(Option<&NetName>, Pt) -> f64,
) -> Vec<(Pt, f64)> {
    let mut out = Vec::new();
    for f in p.board.iter().flat_map(|b| b.footprints.values()) {
        // In order of x, so that a part with thousands of pads stays quick.
        let mut pads: Vec<&Pad> = f.footprint.pads.iter().collect();
        pads.sort_by_key(|p| p.at);
        let near: Vec<f64> = (pads.iter())
            .map(|q| pitch(f.nets.get(&q.number), place(q.at, f.at, f.rot, f.back)))
            .collect();
        let most = most(&near);
        let mut fine = vec![false; pads.len()];
        for i in 0..pads.len() {
            for j in i + 1..pads.len() {
                if (pads[j].at.x - pads[i].at.x).0 as f64 > most {
                    break;
                }
                let d = dist(pads[i].at, pads[j].at);
                if d > 0.0 && d <= near[i].max(near[j]) {
                    (fine[i], fine[j]) = (true, true);
                }
            }
        }
        for pad in pads.iter().zip(fine).filter(|x| x.1).map(|x| x.0) {
            let r = (pad.size.x.0 as f64).hypot(pad.size.y.0 as f64) / 2.0 + 500_000.0;
            out.push((place(pad.at, f.at, f.rot, f.back), r));
        }
    }
    out
}
impl Class {
    /// Places where a via would touch the shape.
    fn beside(&self, g: &Grid, s: &Shape) -> Vec<usize> {
        let radius = |i: usize| self.rules.via[g.ctx[i]].0.0 as f64 / 2.0;
        let most = self
            .rules
            .via
            .iter()
            .map(|v| v.0.0 as f64 / 2.0)
            .fold(0.0, f64::max);
        let Some((lo, hi)) = bounds(s) else {
            return vec![];
        };
        let near = |i: &usize| s.dist_seg(g.pt(*i), g.pt(*i)) < radius(*i);
        g.window(lo, hi, s.r + most).filter(near).collect()
    }
    /// Clearance to the shape for copper at node `i`: the strictest of the rules at both places.
    fn need(&self, g: &Grid, i: usize, sh: &Shape, table: usize) -> f64 {
        let t = &self.needs[table];
        let here = t[g.ctx[i]];
        if t.len() == 1 {
            return here;
        }
        let Some((lo, hi)) = bounds(sh) else {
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
    /// Calls `f` with the index and level bits of every place that the shape takes from this class.
    fn raster(&self, g: &Grid, sh: &Shape, table: usize, f: &mut dyn FnMut(u32, u8)) {
        let Some((lo, hi)) = bounds(sh) else {
            return;
        };
        let (n, rules) = (g.plane(), &self.rules);
        let radius = |v: Nm| v.0 as f64 / 2.0;
        let size = rules.via.iter().map(|v| radius(v.0)).fold(0.0, f64::max);
        let track = most(&rules.half) + SPARE.max(g.half_diag);
        let clear = most(&self.needs[table]);
        let reach = sh.r
            + match sh.kind {
                Kind::Hole if sh.layers.is_empty() => HOLE_GAP + size,
                Kind::Hole => clear.max(HOLE_GAP) + size.max(track),
                _ => clear + size.max(track),
            };
        let mut one = |i: usize| {
            let p = g.pt(i);
            let d = match sh.pts[..] {
                [a] => (dist(p, a) - sh.r).max(0.0),
                [a, b] => (dist_pt_seg(p, a, b) - sh.r).max(0.0),
                _ => sh.dist_seg(p, p),
            };
            if d >= reach {
                return;
            }
            let ctx = g.ctx[i];
            let c = self.need(g, i, sh, table);
            let bits = u8::from(d < (c + rules.half[ctx]).hypot(g.half_diag))
                | u8::from(d < (c + rules.neck[ctx]).hypot(g.half_diag)) << NECK
                | u8::from(d < c + rules.half[ctx] + SPARE) << ROOM;
            if bits != 0 {
                sh.layers.iter().for_each(|l| f((l * n + i) as u32, bits));
            }
            let via = rules.via[ctx];
            let shut = match sh.kind {
                Kind::Hole => HOLE_GAP + radius(via.1),
                _ => c + radius(via.0),
            };
            if d < shut {
                f((n * g.cu.len() + i) as u32, VIA_BIT);
            }
        };
        if let ([a, b], true) = (&sh.pts[..], reach < MAX_MARGIN) {
            // Row by row along the line: the box around a long diagonal is mostly empty.
            let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
            let (dx, dy) = ((b.x - a.x).0 as f64, (b.y - a.y).0 as f64);
            for row in g.rows(a.y, b.y, reach) {
                let y = g.pt((row * g.w) as usize).y.0 as f64 - a.y.0 as f64;
                let on = |v: f64| {
                    a.x.0 as f64
                        + if dy > 0.0 {
                            (v / dy).clamp(0.0, 1.0) * dx
                        } else {
                            0.0
                        }
                };
                let (mut p, mut q) = (on(y - reach), on(y + reach));
                if dy == 0.0 {
                    (p, q) = (a.x.0 as f64, b.x.0 as f64);
                }
                let at = |v: f64| Pt::new(v as i64, 0);
                for col in g.cols(at(p.min(q)).x, at(p.max(q)).x, reach) {
                    one((row * g.w + col) as usize);
                }
            }
            return;
        }
        g.window(lo, hi, reach).for_each(&mut one);
    }
}
