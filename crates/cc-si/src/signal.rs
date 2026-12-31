//! Signals as lines: impedance, delay, reference planes, stubs, skew and crosstalk along the longest path of each net.
//!
//! Estimates from closed formulas, no field solver: they find what to look at, they do not replace a measurement.
use crate::drop::Joined;
use crate::{Covered, LIGHT, PadCopper, along, is_pour, pads, stack, stale, toward};
use cc_drc::impedance::Line;
use cc_geom::{dist, dist_pt_seg, in_ring};
use cc_model::*;
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};

/// Rise time that counts when none is given, in ns.
pub const RISE: f64 = 1.0;
/// A line matters to a signal when its delay is more than this share of the rise time.
const EDGE: f64 = 1.0 / 6.0;
/// Pair skew and distance of return vias, in shares of the rise time.
const SKEW: f64 = 1.0 / 10.0;
const RETURN: f64 = 1.0 / 20.0;
/// Impedances further apart than this along one net are reported, and noise above this share of the swing.
const STEP: f64 = 1.2;
const NOISE: f64 = 0.05;
/// Tracks count as parallel up to 10 degrees apart.
const SIN_10: f64 = 0.173_648;
/// Copper missing below a track for less than this is the clearance around a foreign hole (nm). Around the holes of
/// the net itself nothing counts as far as `CLEAR` from their copper.
const HOLE: f64 = 1e6;
const CLEAR: f64 = 0.5e6;
/// How far apart the plane below a track is looked at (nm).
const LOOK: f64 = 0.5e6;

pub const METHODS: [&str; 7] = [
    "Left out unless asked for by name: nets that are poured, that have sources and loads, or that are called like a supply",
    "Impedance: Hammerstad-Jensen 1980 (outer layers), Wheeler 1978 (inner layers), about 2 % off over an unbroken plane; the nearest poured layers are the planes, no solder mask, no losses",
    "Delay: length times the square root of the effective permittivity of the same formulas, over the speed of light; vias by their height",
    "A net is long when its delay is more than a sixth of the rise time; only long nets get findings",
    "Return via: within the distance a signal travels in a twentieth of the rise time",
    "Crosstalk: near end, 1 / (1 + (D/H)^2) times 2 delay / rise time up to 1 (Johnson and Graham, High-Speed Digital Design); for tracks over a plane, right to a factor of about 2, tracks between the two are ignored",
    "Termination of a long net: a series resistor next to the driver, the impedance of the net less the output resistance of the driver",
];

/// Lengths in mm, delays in ps, impedances in ohms.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Signal {
    pub net: String,
    /// Between the two pads that are furthest apart along the copper.
    pub from: String,
    pub to: String,
    pub length: f64,
    pub delay: f64,
    /// Long enough for reflections at this rise time.
    pub long: bool,
    /// Least and most along the path. `None`: no plane, or a width the formulas do not hold for.
    pub ohms: Option<(f64, f64)>,
    pub widths: usize,
    pub layers: usize,
    pub vias: usize,
    /// Longest branch off the path, or unused end of a via.
    pub stub: f64,
    /// Length of the path without a plane next to it.
    pub no_plane: f64,
    /// Worst neighbour, its noise in percent of the swing and how far the two run side by side.
    pub crosstalk: Option<Neighbour>,
    /// Pads that no track reaches.
    pub open: usize,
    #[serde(skip)]
    pub at: Pt,
}
#[derive(Clone, Debug, Serialize)]
pub struct Neighbour {
    pub net: String,
    pub percent: f64,
    pub length: f64,
}
/// A differential pair or a net class.
#[derive(Clone, Debug, Serialize)]
pub struct Group {
    pub name: String,
    pub pair: bool,
    /// Between the fastest and the slowest net.
    pub skew: f64,
    pub fastest: String,
    pub slowest: String,
    /// Differential impedance where it runs with the gap of its rule.
    pub ohms: Option<f64>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub rise_ns: f64,
    /// Slowest first.
    pub nets: Vec<Signal>,
    pub groups: Vec<Group>,
    pub findings: Vec<Finding>,
}

/// What a signal sees on one copper layer.
struct Around {
    line: Option<Line>,
    /// The next poured layers, nearest first.
    planes: Vec<usize>,
}
/// The copper of one net poured on one layer.
struct Plane {
    layer: LayerId,
    net: Option<NetName>,
    copper: Covered,
}
impl Around {
    fn new(b: &Board, layer: LayerId, stack: &[(LayerId, Nm, f64)], planes: &[Plane]) -> Self {
        let poured: BTreeSet<LayerId> = planes.iter().map(|p| p.layer).collect();
        // Other signal layers are no planes: the field goes through to the next one that is.
        let mut layers = b.layers.clone();
        if poured.iter().any(|l| *l != layer) {
            layers
                .retain(|l| l.kind != LayerKind::Copper || l.id == layer || poured.contains(&l.id));
        }
        let line = Line::new(
            &Board {
                layers,
                ..Default::default()
            },
            layer,
        )
        .ok();
        let z = |l: LayerId| stack.iter().find(|s| s.0 == l).map_or(0.0, |s| s.2);
        let side = |up: bool| {
            let mut v: Vec<LayerId> = poured
                .iter()
                .copied()
                .filter(|l| *l != layer && (z(*l) < z(layer)) == up)
                .collect();
            v.sort_by(|a, b| {
                (z(*a) - z(layer))
                    .abs()
                    .total_cmp(&(z(*b) - z(layer)).abs())
            });
            v.first().copied()
        };
        let mut near: Vec<LayerId> = [side(true), side(false)].into_iter().flatten().collect();
        near.sort_by(|a, b| {
            (z(*a) - z(layer))
                .abs()
                .total_cmp(&(z(*b) - z(layer)).abs())
        });
        let of = |l: LayerId| {
            planes
                .iter()
                .enumerate()
                .filter(move |p| p.1.layer == l)
                .map(|p| p.0)
        };
        Around {
            line,
            planes: near.into_iter().flat_map(of).collect(),
        }
    }
    /// Impedance, and ps per mm. Without an answer of the formula the delay is that of the dielectric around the track.
    fn track(&self, width: Nm) -> (Option<f64>, f64) {
        let Some(l) = self.line else {
            return (None, 1.0 / LIGHT);
        };
        let ohms = l.ohms(width, None).ok();
        let air = Line { er: 1.0, ..l }.ohms(width, None).ok();
        let e = match (ohms, air) {
            (Some(z), Some(a)) => (a / z).powi(2),
            _ if l.below.is_some() => l.er,
            _ => (l.er + 1.0) / 2.0,
        };
        (ohms, e.sqrt() / LIGHT)
    }
    fn plane(&self, planes: &[Plane], p: Pt) -> Option<usize> {
        self.planes
            .iter()
            .copied()
            .find(|i| planes[*i].copper.contains(p))
    }
}

/// A track as the checks see it.
struct Run {
    net: usize,
    layer: LayerId,
    width: Nm,
    path: Vec<Pt>,
    long: f64,
}
impl Run {
    /// Where along the track it is closest to a point, and how close.
    fn closest(&self, p: Pt) -> (f64, f64) {
        let (mut s, mut best) = (0.0, (0.0, f64::MAX));
        for w in self.path.windows(2) {
            let (l, d) = (dist(w[0], w[1]), dist_pt_seg(p, w[0], w[1]));
            if d < best.1 {
                best = (
                    s + (dist(p, w[0]).powi(2) - d * d).max(0.0).sqrt().min(l),
                    d,
                );
            }
            s += l;
        }
        best
    }
    fn end(&self, last: bool) -> Pt {
        let p = if last {
            self.path.last()
        } else {
            self.path.first()
        };
        p.copied().unwrap_or_default()
    }
}
/// Pieces of tracks by place, to find neighbours.
struct Places(HashMap<(LayerId, i64, i64), Vec<(usize, usize)>>);
const BIN: i64 = 2_000_000;
impl Places {
    fn new(runs: &[Run]) -> Self {
        let mut out: HashMap<_, Vec<(usize, usize)>> = HashMap::new();
        for (i, r) in runs.iter().enumerate() {
            for (k, w) in r.path.windows(2).enumerate() {
                let n = (dist(w[0], w[1]) / BIN as f64).ceil().max(1.0);
                for step in 0..n as usize {
                    let at = |s: usize| toward(w[0], w[1], s as f64 / n);
                    for (x, y) in bins(at(step), at(step + 1), 0) {
                        let v = out.entry((r.layer, x, y)).or_default();
                        if v.last() != Some(&(i, k)) {
                            v.push((i, k));
                        }
                    }
                }
            }
        }
        Places(out)
    }
    fn near(&self, l: LayerId, a: Pt, b: Pt, r: i64) -> BTreeSet<(usize, usize)> {
        let own = bins(a, b, r).filter_map(|(x, y)| self.0.get(&(l, x, y)));
        own.flatten().copied().collect()
    }
}
fn bins(a: Pt, b: Pt, r: i64) -> impl Iterator<Item = (i64, i64)> {
    let f = |a: Nm, b: Nm| (a.min(b).0 - r).div_euclid(BIN)..=(a.max(b).0 + r).div_euclid(BIN);
    let ys = f(a.y, b.y);
    f(a.x, b.x).flat_map(move |x| ys.clone().map(move |y| (x, y)))
}

/// A piece of the longest path, in its direction.
#[derive(Clone, Copy)]
struct Step {
    run: usize,
    from: f64,
    to: f64,
}
struct Route {
    steps: Vec<Step>,
    ends: (usize, usize),
    stub: (f64, Pt),
    open: usize,
}
struct Edge {
    ends: (usize, usize),
    step: Step,
}
#[derive(PartialEq)]
struct Reached(f64, usize);
impl Eq for Reached {}
impl PartialOrd for Reached {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Reached {
    fn cmp(&self, o: &Self) -> Ordering {
        o.0.total_cmp(&self.0).then(self.1.cmp(&o.1))
    }
}

/// The board, prepared for looking up what is where.
struct Nets<'a> {
    stack: Vec<(LayerId, Nm, f64)>,
    pads: Vec<PadCopper<'a>>,
    runs: Vec<Run>,
    places: Places,
}
impl Nets<'_> {
    fn height(&self, l: LayerId) -> f64 {
        self.stack.iter().find(|s| s.0 == l).map_or(0.0, |s| s.2)
    }
    fn joins(&self, v: &Via, l: LayerId) -> bool {
        let (a, b) = (self.height(v.from), self.height(v.to));
        (a.min(b)..=a.max(b)).contains(&self.height(l))
    }
    /// The copper of one net as a graph, and the longest way through it from pad to pad.
    fn route(&self, net: usize, pads: &[usize], own: &[usize], vias: &[&Via]) -> Option<Route> {
        let mut nodes = Joined::new(pads.len() + vias.len() + 2 * own.len());
        let first = pads.len() + vias.len();
        let ends = |k: usize| [first + 2 * k, first + 2 * k + 1];
        let mut marks: Vec<Vec<(f64, usize)>> = vec![Vec::new(); own.len()];
        let index: HashMap<usize, usize> = own.iter().enumerate().map(|(k, r)| (*r, k)).collect();
        // Joins what lies at `p` with the tracks there: with an end that is `reach` away or less, or in mid-track.
        let mut meet = |nodes: &mut Joined,
                        node: usize,
                        l: LayerId,
                        p: Pt,
                        reach: f64,
                        skip: Option<usize>,
                        hit: &dyn Fn(Pt) -> bool| {
            let near = self.places.near(l, p, p, reach.ceil() as i64);
            let tracks: BTreeSet<usize> = near
                .into_iter()
                .map(|n| n.0)
                .filter(|n| self.runs[*n].net == net && Some(*n) != skip)
                .collect();
            for t in tracks {
                let (r, Some(k)) = (&self.runs[t], index.get(&t)) else {
                    continue;
                };
                let mut at_end = false;
                for (e, node_of_end) in ends(*k).into_iter().enumerate() {
                    if hit(r.end(e == 1)) {
                        nodes.join(node, node_of_end);
                        at_end = true;
                    }
                }
                let (s, d) = r.closest(p);
                let half = r.width.0 as f64 / 2.0;
                let clear = s > half && s < r.long - half;
                if !at_end && clear && (hit(along(&r.path, s)) || (skip.is_some() && d <= half)) {
                    marks[*k].push((s, node));
                }
            }
        };
        for (k, i) in pads.iter().enumerate() {
            let p = &self.pads[*i];
            let reach = p.ring.iter().map(|q| dist(*q, p.at)).fold(0.0, f64::max);
            for l in self.stack.iter().map(|s| s.0).filter(|l| p.on(*l)) {
                meet(&mut nodes, k, l, p.at, reach, None, &|q| {
                    in_ring(q, &p.ring)
                });
            }
            for (j, v) in vias.iter().enumerate() {
                if in_ring(v.at, &p.ring)
                    && self.stack.iter().any(|s| p.on(s.0) && self.joins(v, s.0))
                {
                    nodes.join(k, pads.len() + j);
                }
            }
        }
        for (j, v) in vias.iter().enumerate() {
            let r = v.size.0 as f64 / 2.0;
            for l in self.stack.iter().map(|s| s.0).filter(|l| self.joins(v, *l)) {
                meet(&mut nodes, pads.len() + j, l, v.at, r, None, &|q| {
                    dist(q, v.at) <= r
                });
            }
        }
        for (k, t) in own.iter().enumerate() {
            let r = &self.runs[*t];
            for (e, node) in ends(k).into_iter().enumerate() {
                let (p, half) = (r.end(e == 1), r.width.0 as f64 / 2.0);
                meet(&mut nodes, node, r.layer, p, half, Some(*t), &|q| {
                    dist(q, p) <= half
                });
            }
        }
        let mut edges = Vec::new();
        for (k, marks) in marks.iter_mut().enumerate() {
            let [a, b] = ends(k);
            marks.extend([(0.0, a), (self.runs[own[k]].long, b)]);
            marks.sort_by(|a, b| a.0.total_cmp(&b.0));
            for w in marks.windows(2) {
                let (x, y) = (nodes.find(w[0].1), nodes.find(w[1].1));
                if x != y {
                    edges.push(Edge {
                        ends: (x, y),
                        step: Step {
                            run: own[k],
                            from: w[0].0,
                            to: w[1].0,
                        },
                    });
                }
            }
        }
        let mut at: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, e) in edges.iter().enumerate() {
            at.entry(e.ends.0).or_default().push(i);
            at.entry(e.ends.1).or_default().push(i);
        }
        // Lengths from some nodes to all others, and the edge each one was reached by.
        let walk = |from: &[usize]| {
            let mut far: HashMap<usize, (f64, Option<usize>)> = HashMap::new();
            let mut next: BinaryHeap<Reached> = from.iter().map(|n| Reached(0.0, *n)).collect();
            far.extend(from.iter().map(|n| (*n, (0.0, None))));
            while let Some(Reached(d, n)) = next.pop() {
                if far.get(&n).is_some_and(|f| f.0 < d) {
                    continue;
                }
                for i in at.get(&n).into_iter().flatten() {
                    let e = &edges[*i];
                    let to = if e.ends.0 == n { e.ends.1 } else { e.ends.0 };
                    let d = d + e.step.to - e.step.from;
                    if far.get(&to).is_none_or(|f| d < f.0) {
                        far.insert(to, (d, Some(*i)));
                        next.push(Reached(d, to));
                    }
                }
            }
            far
        };
        let roots: Vec<usize> = (0..pads.len()).map(|k| nodes.find(k)).collect();
        let furthest = |from: usize| {
            let far = walk(&[from]);
            let mut best = (0.0, None);
            for (k, r) in roots.iter().enumerate() {
                if let Some((d, _)) = far.get(r).filter(|f| f.0 > best.0) {
                    best = (*d, Some(k));
                }
            }
            (far, best.1)
        };
        // Two sweeps find the longest path of a tree. The first start is a pad of the largest piece.
        let mut parts: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        let mut whole = Joined::new(first + 2 * own.len());
        edges.iter().for_each(|e| whole.join(e.ends.0, e.ends.1));
        for (k, r) in roots.iter().enumerate() {
            parts.entry(whole.find(*r)).or_insert((0, k)).0 += 1;
        }
        let (count, start) = parts.values().max_by_key(|p| p.0).copied()?;
        let a = furthest(roots[start]).1?;
        let (far, z) = furthest(roots[a]);
        let z = z?;
        // The same direction whatever pad the search began with.
        let (a, z, far) = if a < z {
            (a, z, far)
        } else {
            (z, a, walk(&[roots[z]]))
        };
        let (mut steps, mut on, mut n) = (Vec::new(), vec![roots[z]], roots[z]);
        while let Some((_, Some(i))) = far.get(&n) {
            let e = &edges[*i];
            // Walked back to front, so the way in is the way out.
            let forward = e.ends.1 == n;
            let s = e.step;
            steps.push(if forward {
                s
            } else {
                Step {
                    from: s.to,
                    to: s.from,
                    ..s
                }
            });
            n = if forward { e.ends.0 } else { e.ends.1 };
            on.push(n);
        }
        steps.reverse();
        let off = walk(&on);
        let longest = off
            .values()
            .filter_map(|(d, e)| Some((*d, (*e)?)))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let mut stub = longest.map_or((0.0, Pt::default()), |(d, e)| {
            let s = edges[e].step;
            (d, along(&self.runs[s.run].path, (s.from + s.to) / 2.0))
        });
        for v in vias {
            let used = self
                .stack
                .iter()
                .map(|s| s.0)
                .filter(|l| self.joins(v, *l))
                .filter(|l| {
                    let near = self.places.near(*l, v.at, v.at, v.size.0 / 2);
                    near.iter().any(|n| {
                        self.runs[n.0].net == net
                            && self.runs[n.0].closest(v.at).1 <= v.size.0 as f64 / 2.0
                    })
                });
            let used: Vec<f64> = used.map(|l| self.height(l)).collect();
            let (lo, hi) = used
                .iter()
                .fold((f64::MAX, f64::MIN), |m, z| (m.0.min(*z), m.1.max(*z)));
            let (a, b) = (self.height(v.from), self.height(v.to));
            let left = (lo - a.min(b)).max(a.max(b) - hi);
            if lo < hi && left > stub.0 {
                stub = (left, v.at);
            }
        }
        Some(Route {
            steps,
            ends: (pads[a], pads[z]),
            stub,
            open: pads.len() - count,
        })
    }
}

/// What the path of a net told, for the checks between nets.
struct Told {
    delay: f64,
    /// Where most of it runs.
    width: Option<(LayerId, Nm)>,
}

/// `only`: these nets instead of all that carry signals. `name` gives a pad its name, such as "U1.3".
pub fn check(
    p: &Project,
    rise_ns: f64,
    only: Option<&[NetName]>,
    name: &dyn Fn(FootprintId, &str) -> String,
    cancel: &Cancel,
) -> Result<Report, String> {
    let stop = || {
        if cancel.is_cancelled() {
            Err("Cancelled".to_string())
        } else {
            Ok(())
        }
    };
    let b = p.board.as_ref().ok_or("There is no board")?;
    if stale(b) {
        return Err("The copper zones are not filled; run pour.fill first".into());
    }
    let rise = rise_ns * 1000.0;
    let supplies: BTreeSet<&NetName> = b
        .zones
        .values()
        .filter(|z| is_pour(z))
        .filter_map(|z| z.net.as_ref())
        .chain(p.integrity.power.iter().map(|x| &x.net))
        .collect();
    let mut names: Vec<&NetName> = b.tracks.values().filter_map(|t| t.net.as_ref()).collect();
    names.sort_unstable();
    names.dedup();
    let number: HashMap<&NetName, usize> = names.iter().enumerate().map(|(i, n)| (*n, i)).collect();
    let signal: Vec<bool> = names
        .iter()
        .map(|n| !is_supply(&n.0) && !supplies.contains(n))
        .collect();
    let asked: Vec<bool> = names
        .iter()
        .zip(&signal)
        .map(|(n, s)| only.map_or(*s, |v| v.contains(n)))
        .collect();

    let runs: Vec<Run> = b
        .tracks
        .values()
        .filter_map(|t| {
            let path = flatten(&t.seg);
            Some(Run {
                net: *number.get(t.net.as_ref()?)?,
                layer: t.layer,
                width: t.width,
                long: path.windows(2).map(|w| dist(w[0], w[1])).sum(),
                path,
            })
        })
        .collect();
    let places = Places::new(&runs);
    let all = Nets {
        stack: stack(b),
        pads: pads(b).collect(),
        runs,
        places,
    };
    let mut poured: BTreeMap<(LayerId, Option<NetName>), Vec<&Poly>> = BTreeMap::new();
    for z in b.zones.values().filter(|z| is_pour(z)) {
        for (l, f) in &z.fill {
            poured.entry((*l, z.net.clone())).or_default().extend(f);
        }
    }
    let planes: Vec<Plane> = poured
        .into_iter()
        .map(|((layer, net), v)| Plane {
            layer,
            net,
            copper: Covered::new(v.into_iter()),
        })
        .collect();
    let around: BTreeMap<LayerId, Around> = all
        .stack
        .iter()
        .map(|s| (s.0, Around::new(b, s.0, &all.stack, &planes)))
        .collect();
    let mut known: HashMap<(LayerId, Nm), (Option<f64>, f64)> = HashMap::new();
    let mut of = |l: LayerId, w: Nm| {
        *known
            .entry((l, w))
            .or_insert_with(|| around.get(&l).map_or((None, 1.0 / LIGHT), |a| a.track(w)))
    };
    // Items by net.
    let mut own: Vec<(Vec<usize>, Vec<usize>, Vec<&Via>)> = vec![Default::default(); names.len()];
    for (i, q) in all.pads.iter().enumerate() {
        if let Some(n) = number.get(q.net) {
            own[*n].0.push(i);
        }
    }
    for (i, r) in all.runs.iter().enumerate() {
        own[r.net].1.push(i);
    }
    for v in b.vias.values() {
        if let Some(n) = v.net.as_ref().and_then(|n| number.get(n)) {
            own[*n].2.push(v);
        }
    }
    let mut found: Vec<Finding> = Vec::new();
    let mut nets: Vec<Signal> = Vec::new();
    let mut told: HashMap<usize, Told> = HashMap::new();
    let some_plane = !planes.is_empty();
    // The vertical ways of each plane's net.
    let posts = |net: &Option<NetName>, at: Pt, reach: f64, from: LayerId, to: LayerId| {
        let via = |v: &&Via| {
            v.net == *net && dist(v.at, at) <= reach && all.joins(v, from) && all.joins(v, to)
        };
        let pin = |q: &&PadCopper| {
            Some(q.net) == net.as_ref() && q.layers.is_none() && dist(q.at, at) <= reach
        };
        b.vias.values().any(|v| via(&v)) || all.pads.iter().any(|q| pin(&q))
    };
    for (n, (pads, tracks, vias)) in own.iter().enumerate().filter(|x| asked[x.0]) {
        stop()?;
        let Some(route) = all.route(n, pads, tracks, vias) else {
            continue;
        };
        let pad = |i: usize| name(all.pads[i].footprint, all.pads[i].number);
        let mut s = Signal {
            net: names[n].0.clone(),
            from: pad(route.ends.0),
            to: pad(route.ends.1),
            stub: route.stub.0 / 1e6,
            open: route.open,
            ..Default::default()
        };
        // The planes keep away from the holes of this net.
        let holes: Vec<(Pt, f64)> = (vias.iter().map(|v| (v.at, v.size.0 as f64 / 2.0 + CLEAR)))
            .chain(
                pads.iter()
                    .map(|i| &all.pads[*i])
                    .filter(|q| q.layers.is_none())
                    .map(|q| {
                        let reach = q.ring.iter().map(|p| dist(*p, q.at)).fold(0.0, f64::max);
                        (q.at, reach + CLEAR)
                    }),
            )
            .collect();
        // Length by impedance, in the order they come.
        let mut kinds: Vec<((LayerId, Nm), f64, Pt)> = Vec::new();
        let mut layers = BTreeSet::new();
        let mut state: Option<usize> = None;
        let mut last: Option<LayerId> = None;
        let (mut gap, mut worst) = (0.0, (0.0, Pt::default()));
        let mut splits: Vec<(Pt, usize, usize)> = Vec::new();
        // The last via and the plane before it, until the plane after it is seen.
        let mut turn: Option<(Pt, usize)> = None;
        for step in &route.steps {
            let r = &all.runs[step.run];
            let long = (step.to - step.from).abs();
            let (_, slow) = of(r.layer, r.width);
            s.length += long / 1e6;
            s.delay += slow * long / 1e6;
            layers.insert(r.layer);
            if let Some(l) = last.filter(|l| *l != r.layer) {
                s.vias += 1;
                let (z, er) = (
                    (all.height(l) - all.height(r.layer)).abs() / 1e6,
                    around
                        .get(&r.layer)
                        .and_then(|a| a.line)
                        .map_or(4.5, |l| l.er),
                );
                s.delay += z * er.sqrt() / LIGHT;
                turn = state.take().map(|o| (along(&r.path, step.from), o));
                gap = 0.0;
            }
            last = Some(r.layer);
            match kinds.last_mut().filter(|k| k.0 == (r.layer, r.width)) {
                Some(k) => k.1 += long,
                None => kinds.push(((r.layer, r.width), long, along(&r.path, step.from))),
            }
            let count = (long / LOOK).ceil().max(1.0);
            for i in 0..count as usize {
                let at = along(
                    &r.path,
                    step.from + (step.to - step.from) * (i as f64 + 0.5) / count,
                );
                let now = around.get(&r.layer).and_then(|a| a.plane(&planes, at));
                match (state, now) {
                    (_, None) if holes.iter().any(|h| dist(h.0, at) <= h.1) => {}
                    (_, None) => {
                        gap += long / count;
                        s.no_plane += long / count / 1e6;
                        if gap > worst.0 {
                            worst = (gap, at);
                        }
                    }
                    (before, Some(x)) => {
                        if let Some(o) =
                            before.filter(|o| *o != x && planes[*o].layer == planes[x].layer)
                        {
                            splits.push((at, o, x));
                        }
                        if let Some((at, o)) = turn.take().filter(|t| t.1 != x) {
                            splits.push((at, o, x));
                        }
                        state = Some(x);
                        gap = 0.0;
                    }
                }
            }
        }
        s.layers = layers.len();
        s.widths = kinds.iter().map(|k| k.0.1).collect::<BTreeSet<_>>().len();
        s.long = s.delay > rise * EDGE;
        s.at = route
            .steps
            .first()
            .map_or(Pt::default(), |x| along(&all.runs[x.run].path, x.from));
        let seen: Vec<(f64, f64, Pt)> = kinds
            .iter()
            .filter_map(|k| Some((of(k.0.0, k.0.1).0?, k.1, k.2)))
            .collect();
        let span = |v: &mut dyn Iterator<Item = f64>| {
            v.fold(None, |m: Option<(f64, f64)>, z| {
                Some(m.map_or((z, z), |m| (m.0.min(z), m.1.max(z))))
            })
        };
        s.ohms = span(&mut seen.iter().map(|k| k.0)).filter(|_| seen.len() == kinds.len());
        let widest = kinds.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|k| k.0);
        told.insert(
            n,
            Told {
                delay: s.delay,
                width: widest,
            },
        );
        // A signal travels this far in the time that counts, in nm.
        let speed = if s.delay > 0.0 {
            s.length / s.delay * 1e6
        } else {
            0.0
        };
        let edge = rise * EDGE * speed;
        if s.long && some_plane {
            let mut add = |code: &str, severity, message, at| {
                let net = Item::Net(names[n].clone());
                found.push(Finding {
                    code: code.into(),
                    severity,
                    message,
                    at: Some(at),
                    subjects: vec![net],
                });
            };
            let net = cc_label(names[n]);
            // A piece shorter than half the edge is not seen by it.
            let steady: Vec<_> = seen.iter().filter(|k| k.1 > edge / 2.0).collect();
            if let Some((lo, hi)) =
                span(&mut steady.iter().map(|k| k.0)).filter(|z| z.1 / z.0 > STEP)
            {
                let at = steady.windows(2).max_by(|a, b| {
                    (a[0].0 / a[1].0)
                        .ln()
                        .abs()
                        .total_cmp(&(b[0].0 / b[1].0).ln().abs())
                });
                let at = at.map_or(s.at, |w| w[1].2);
                add(
                    "si-impedance",
                    Severity::Warning,
                    format!("{net} changes between {lo:.0} and {hi:.0} Ω along its way"),
                    at,
                );
            }
            if worst.0 > HOLE {
                add(
                    "si-no-plane",
                    Severity::Warning,
                    format!(
                        "{net} runs {:.1} mm without a plane next to it, {:.1} mm in one piece",
                        s.no_plane,
                        worst.0 / 1e6
                    ),
                    worst.1,
                );
            }
            if let Some((at, a, z)) = splits
                .iter()
                .find(|x| planes[x.1].layer == planes[x.2].layer)
            {
                let (a, z) = (plane_name(&planes[*a]), plane_name(&planes[*z]));
                add(
                    "si-split",
                    Severity::Warning,
                    format!(
                        "{net} crosses from the plane {a} to {z}; its return current has to go around"
                    ),
                    *at,
                );
            }
            let reach = rise * RETURN * speed;
            for (at, a, z) in splits
                .iter()
                .filter(|x| planes[x.1].layer != planes[x.2].layer)
            {
                let (p, q) = (&planes[*a], &planes[*z]);
                if p.net != q.net {
                    let (a, z) = (plane_name(p), plane_name(q));
                    add(
                        "si-return",
                        Severity::Warning,
                        format!(
                            "{net} changes its plane from {a} to {z} at a via; place a capacitor between the two there"
                        ),
                        *at,
                    );
                } else if !posts(&p.net, *at, reach, p.layer, q.layer) {
                    let a = plane_name(p);
                    add(
                        "si-return",
                        Severity::Warning,
                        format!(
                            "{net} changes layers without a via of {a} within {:.1} mm for its return current",
                            reach / 1e6
                        ),
                        *at,
                    );
                }
            }
            if route.stub.0 > edge {
                add(
                    "si-stub",
                    Severity::Warning,
                    format!(
                        "{net} has a branch of {:.1} mm; keep it below {:.1} mm for this rise time",
                        s.stub,
                        edge / 1e6
                    ),
                    route.stub.1,
                );
            }
        }
        nets.push(s);
    }
    if !some_plane && nets.iter().any(|s| s.long) {
        found.push(Finding {
            code: "si-no-plane".into(),
            severity: Severity::Warning,
            message:
                "The board has no poured plane; the impedances assume one on the next copper layer"
                    .into(),
            at: None,
            subjects: vec![],
        });
    }
    // Side by side.
    let partner = |a: usize, z: usize| {
        p.rules.values().any(|r| matches!(&r.scope, Scope::Pair(x, y) if (x == names[a] && y == names[z]) || (x == names[z] && y == names[a])))
    };
    #[derive(Default)]
    struct Beside {
        noise: f64,
        most: f64,
        long: f64,
        worst: (f64, Pt),
    }
    let mut beside: BTreeMap<(usize, usize), Beside> = BTreeMap::new();
    for (i, r) in all.runs.iter().enumerate().filter(|r| asked[r.1.net]) {
        if i % 500 == 0 {
            stop()?;
        }
        let Some(line) = around.get(&r.layer).and_then(|a| a.line) else {
            continue;
        };
        let h = line.below.map_or(line.h, |z| z.min(line.h)) + line.t / 2.0;
        // Further away it is less than NOISE.
        let reach = h * (1.0 / NOISE - 1.0).sqrt();
        let slow = of(r.layer, r.width).1;
        for w in r.path.windows(2) {
            let l = dist(w[0], w[1]);
            for (j, k) in all.places.near(r.layer, w[0], w[1], reach as i64) {
                let o = &all.runs[j];
                if o.net == r.net || !(signal[o.net] || asked[o.net]) || (asked[o.net] && j < i) {
                    continue;
                }
                let Some((from, to, d)) =
                    parallel(w[0], w[1], o.path[k], o.path[k + 1]).filter(|x| x.2 < reach)
                else {
                    continue;
                };
                let share = 1.0 / (1.0 + (d / h).powi(2));
                let noise = share * 2.0 * (to - from) / 1e6 * slow / rise;
                let at = toward(w[0], w[1], (from + to) / 2.0 / l);
                for key in [(r.net, o.net), (o.net, r.net)] {
                    let b = beside.entry(key).or_default();
                    b.noise += noise;
                    b.most = b.most.max(share);
                    b.long += (to - from) / 1e6;
                    if noise > b.worst.0 {
                        b.worst = (noise, at);
                    }
                }
            }
        }
    }
    let place: HashMap<String, usize> = nets
        .iter()
        .enumerate()
        .map(|(i, s)| (s.net.clone(), i))
        .collect();
    for ((n, o), x) in &beside {
        let Some(s) = place.get(&names[*n].0).map(|i| &mut nets[*i]) else {
            continue;
        };
        let percent = 100.0 * x.noise.min(x.most);
        if !partner(*n, *o) && s.crosstalk.as_ref().is_none_or(|c| percent > c.percent) {
            s.crosstalk = Some(Neighbour {
                net: names[*o].0.clone(),
                percent,
                length: x.long,
            });
        }
    }
    let mut said = BTreeSet::new();
    for s in &nets {
        let Some(c) = s.crosstalk.as_ref().filter(|c| c.percent > NOISE * 100.0) else {
            continue;
        };
        let (Some(a), Some(z)) = (
            names.iter().position(|n| n.0 == s.net),
            names.iter().position(|n| n.0 == c.net),
        ) else {
            continue;
        };
        if said.insert((a.min(z), a.max(z))) {
            found.push(Finding {
                code: "si-crosstalk".into(),
                severity: Severity::Warning,
                message: format!(
                    "{} takes up about {:.0} % of the swing of {}: side by side for {:.1} mm",
                    cc_label(names[a]),
                    c.percent,
                    cc_label(names[z]),
                    c.length
                ),
                at: beside.get(&(a, z)).map(|b| b.worst.1),
                subjects: vec![Item::Net(names[a].clone()), Item::Net(names[z].clone())],
            });
        }
    }
    let groups = groups(p, &number, &told, &around, rise, &mut found);
    nets.sort_by(|a, b| b.delay.total_cmp(&a.delay));
    Ok(Report {
        rise_ns,
        nets,
        groups,
        findings: found,
    })
}
/// Is it called like a supply: 3V3, +12V, VCC, GND?
fn is_supply(name: &str) -> bool {
    let n = name.rsplit('/').next().unwrap_or(name).to_ascii_uppercase();
    let n = n.trim_start_matches(['+', '-']);
    let volts = n.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    let volts = volts.len() < n.len()
        && volts
            .strip_prefix('V')
            .is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()));
    let known = [
        "VCC", "VDD", "VSS", "VEE", "VBUS", "VBAT", "GND", "AGND", "DGND", "PGND",
    ];
    n == "0" || volts || known.iter().any(|k| n.starts_with(k))
}
/// Net 0 is drawn as GND.
fn cc_label(n: &NetName) -> &str {
    if n.0 == "0" { "GND" } else { &n.0 }
}
fn plane_name(p: &Plane) -> &str {
    p.net.as_ref().map_or("without a net", cc_label)
}
/// The part of `ab` that `cd` runs along, from and to in nm, and how far the centre lines are apart there.
fn parallel(a: Pt, b: Pt, c: Pt, d: Pt) -> Option<(f64, f64, f64)> {
    let (l, m) = (dist(a, b), dist(c, d));
    if l == 0.0 || m == 0.0 {
        return None;
    }
    let (ux, uy) = ((b.x.0 - a.x.0) as f64 / l, (b.y.0 - a.y.0) as f64 / l);
    let on = |p: Pt| {
        let (x, y) = ((p.x.0 - a.x.0) as f64, (p.y.0 - a.y.0) as f64);
        (x * ux + y * uy, y * ux - x * uy)
    };
    let ((s, e), (t, f)) = (on(c), on(d));
    if (f - e).abs() > SIN_10 * m {
        return None;
    }
    let (from, to) = (s.min(t).max(0.0), s.max(t).min(l));
    (to > from).then_some((from, to, ((e + f) / 2.0).abs()))
}
fn groups(
    p: &Project,
    number: &HashMap<&NetName, usize>,
    told: &HashMap<usize, Told>,
    around: &BTreeMap<LayerId, Around>,
    rise: f64,
    found: &mut Vec<Finding>,
) -> Vec<Group> {
    let mut all: Vec<(String, Vec<&NetName>, bool, Option<Nm>)> = Vec::new();
    for r in p.rules.values() {
        if let Scope::Pair(a, b) = &r.scope {
            all.push((r.name.clone(), vec![a, b], true, r.limits.pair_gap));
        }
    }
    let classes = p
        .classes
        .values()
        .filter(|c| (2..=64).contains(&c.nets.len()));
    all.extend(classes.map(|c| (c.name.clone(), c.nets.iter().collect(), false, None)));
    let mut out = Vec::new();
    for (name, nets, pair, gap) in all {
        let mut v: Vec<(&NetName, &Told)> = nets
            .into_iter()
            .filter_map(|n| Some((n, told.get(number.get(n)?)?)))
            .collect();
        v.sort_by(|a, b| a.1.delay.total_cmp(&b.1.delay));
        let [(fast, x), .., (slow, y)] = v[..] else {
            continue;
        };
        let skew = y.delay - x.delay;
        let ohms = gap
            .zip(x.width)
            .and_then(|(g, (l, w))| around.get(&l)?.line?.ohms(w, Some(g)).ok());
        if pair && skew > rise * SKEW {
            found.push(Finding {
                code: "si-skew".into(),
                severity: Severity::Warning,
                message: format!(
                    "{} arrives {skew:.0} ps after {}; tune the shorter one",
                    cc_label(slow),
                    cc_label(fast)
                ),
                at: None,
                subjects: vec![Item::Net(slow.clone()), Item::Net(fast.clone())],
            });
        }
        out.push(Group {
            name,
            pair,
            skew,
            fastest: fast.0.clone(),
            slowest: slow.0.clone(),
            ohms,
        });
    }
    out
}
