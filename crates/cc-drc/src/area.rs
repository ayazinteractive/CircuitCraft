//! `Scope::Area` clearance: an area's value holds for exactly the copper that lies inside it.
//!
//! Two pieces of copper must keep the larger of the values that hold at either end of the gap. So each region
//! (every area, and the board outside all of them) is checked on its own: the part of one item that lies in the
//! region against the whole of the other item.
use super::*;

/// One area rule.
pub(crate) struct Area {
    pub ring: Vec<Pt>,
    pub limits: Limits,
    lo: [f64; 2],
    hi: [f64; 2],
}
impl Area {
    pub fn new(ring: &[Pt], limits: &Limits) -> Self {
        let s = Shape::new(ring.to_vec(), true, 0.0, 0, None);
        Area {
            ring: s.pts,
            limits: limits.clone(),
            lo: s.lo,
            hi: s.hi,
        }
    }
}
/// Every field is the harder one to meet; an unset field does not count.
pub(crate) fn strictest(a: &Limits, b: &Limits) -> Limits {
    fn both<T: Copy>(a: Option<T>, b: Option<T>, f: impl Fn(T, T) -> T) -> Option<T> {
        a.zip(b).map(|(a, b)| f(a, b)).or(a).or(b)
    }
    Limits {
        clearance: a.clearance.max(b.clearance),
        width: both(a.width, b.width, |a, b| {
            let (min, max) = (a.0.max(b.0), a.2.min(b.2));
            (min, a.1.max(b.1).min(max).max(min), max)
        }),
        via: both(a.via, b.via, |a, b| (a.0.max(b.0), a.1.max(b.1))),
        annular: a.annular.max(b.annular),
        pair_gap: a.pair_gap.or(b.pair_gap),
        length: a.length.or(b.length),
        mask: a.mask.or(b.mask),
    }
}

/// `None`: the board outside every area that has a clearance.
pub(crate) type Region = Option<usize>;
/// Clearance of a pair of nets: outside the areas, and in each area. No areas: one value holds everywhere.
pub(crate) struct Spots {
    pub out: Nm,
    pub areas: Vec<(usize, Nm)>,
}
impl Spots {
    /// The value that holds everywhere; only the regions above it need a check of their own.
    pub fn floor(&self) -> Nm {
        self.areas.iter().map(|a| a.1).fold(self.out, Nm::min)
    }
    fn regions(&self) -> impl Iterator<Item = (Region, Nm)> + '_ {
        let areas = self.areas.iter().map(|a| (Some(a.0), a.1));
        let floor = self.floor();
        areas.chain([(None, self.out)]).filter(move |r| r.1 > floor)
    }
}

type Window = ([f64; 2], [f64; 2]);
/// Copper (or the board edge) as core edges with a radius around them.
pub(crate) enum Solid<'a> {
    Shape(&'a Shape),
    Fill(&'a Pours<'a>, usize),
    Edges(&'a [(Pt, Pt)]),
}
impl Solid<'_> {
    fn r(&self) -> f64 {
        match self {
            Solid::Shape(s) => s.r,
            _ => 0.0,
        }
    }
    fn bounds(&self) -> Window {
        match self {
            Solid::Shape(s) => (s.lo, s.hi),
            Solid::Fill(p, k) => p.bounds[*k],
            _ => ([f64::MIN; 2], [f64::MAX; 2]),
        }
    }
    /// Core edges whose copper may reach the window.
    fn edges(&self, w: Window) -> Vec<(Pt, Pt)> {
        let w = grow(w, self.r());
        let near = |e: &(Pt, Pt)| {
            let (lo, hi) = corners(e.0, e.1);
            (0..2).all(|i| lo[i] <= w.1[i] && hi[i] >= w.0[i])
        };
        match self {
            Solid::Shape(s) => s.edges().filter(near).collect(),
            Solid::Fill(p, k) => p
                .near(w, 0.0)
                .filter(|n| n.0 == *k)
                .map(|n| (n.2, n.3))
                .collect(),
            Solid::Edges(v) => v.iter().copied().filter(near).collect(),
        }
    }
    /// Strictly inside the copper.
    fn covers(&self, p: Pt) -> bool {
        match self {
            Solid::Shape(s) => {
                let d = s.seg_dist(p, p);
                d < s.r - EPS || (s.closed && d > EPS && in_ring(p, &s.pts))
            }
            Solid::Fill(f, k) => f.covering(p).iter().any(|c| c.0 == *k),
            Solid::Edges(_) => false,
        }
    }
}
fn grow((lo, hi): Window, k: f64) -> Window {
    (lo.map(|v| v - k), hi.map(|v| v + k))
}

type V = (f64, f64);
fn vec(a: Pt, b: Pt) -> V {
    ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64)
}
pub(crate) fn along(a: Pt, b: Pt, t: f64) -> Pt {
    let (x, y) = vec(a, b);
    a + Pt::new((x * t).round() as i64, (y * t).round() as i64)
}
/// Where p falls on the line ab: 0 at a, 1 at b.
pub(crate) fn project(p: Pt, a: Pt, b: Pt) -> f64 {
    let ((dx, dy), (px, py)) = (vec(a, b), vec(a, p));
    let l = dx * dx + dy * dy;
    if l == 0.0 {
        0.0
    } else {
        (px * dx + py * dy) / l
    }
}
/// Closest points of two segments that do not cross: (distance, point on ab, point on cd).
fn closest(a: Pt, b: Pt, c: Pt, d: Pt) -> (f64, Pt, Pt) {
    let onto = |p, a, b| along(a, b, project(p, a, b).clamp(0.0, 1.0));
    [
        (dist_pt_seg(a, c, d), a, onto(a, c, d)),
        (dist_pt_seg(b, c, d), b, onto(b, c, d)),
        (dist_pt_seg(c, a, b), onto(c, a, b), c),
        (dist_pt_seg(d, a, b), onto(d, a, b), d),
    ]
    .into_iter()
    .fold((f64::MAX, a, c), |m, x| if x.0 < m.0 { x } else { m })
}
/// Every place where ab may cross the outline of the copper with core cd and radius r (0..1 along ab).
pub(crate) fn cuts((a, b): (Pt, Pt), (c, d): (Pt, Pt), r: f64, out: &mut Vec<f64>) {
    let (ux, uy) = vec(a, b);
    let uu = ux * ux + uy * uy;
    if uu == 0.0 {
        return;
    }
    let mut push = |t: f64| {
        if t > 0.0 && t < 1.0 {
            out.push(t);
        }
    };
    if r > 0.0 {
        for e in [c, d] {
            let (x, y) = vec(e, a);
            let half = (ux * x + uy * y) / uu;
            let root = half * half - (x * x + y * y - r * r) / uu;
            if root >= 0.0 {
                push(-half - root.sqrt());
                push(-half + root.sqrt());
            }
        }
    }
    let (vx, vy) = vec(c, d);
    let (den, len) = (vx * uy - vy * ux, vx.hypot(vy));
    if den != 0.0 {
        let (x, y) = vec(c, a);
        let at = vx * y - vy * x;
        push((r * len - at) / den);
        push((-r * len - at) / den);
    }
}
/// Neighbouring values of the sorted list, without empty steps.
pub(crate) fn steps(mut ts: Vec<f64>) -> Vec<(f64, f64)> {
    ts.sort_by(f64::total_cmp);
    let pairs = ts.windows(2).map(|w| (w[0], w[1]));
    pairs.filter(|w| w.0 < w.1).collect()
}
/// The part of ab inside the window (0..1 along ab).
fn clip(a: Pt, b: Pt, (lo, hi): Window) -> Option<(f64, f64)> {
    let ((ux, uy), (ax, ay)) = (vec(a, b), (a.x.0 as f64, a.y.0 as f64));
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for (u, s, lo, hi) in [(ux, ax, lo[0], hi[0]), (uy, ay, lo[1], hi[1])] {
        if u == 0.0 {
            if s < lo || s > hi {
                return None;
            }
            continue;
        }
        let (p, q) = ((lo - s) / u, (hi - s) / u);
        (from, to) = (from.max(p.min(q)), to.min(p.max(q)));
    }
    (from < to).then_some((from, to))
}

impl Drc {
    pub(crate) fn spots(&self, a: Option<&NetName>, b: Option<&NetName>) -> Spots {
        let uniform = |out| Spots {
            out,
            areas: Vec::new(),
        };
        if let Some(c) = self.pair_clearance(a, b) {
            return uniform(c);
        }
        let own = |n: Option<&NetName>| n.and_then(|n| self.nets.get(n)?.clearance);
        let (a, b) = (own(a), own(b));
        let need = |here: Nm| a.unwrap_or(here).max(b.unwrap_or(here));
        let out = need(self.base.clearance.unwrap_or_default());
        let mut spots = uniform(out);
        spots.areas = self
            .areas
            .iter()
            .enumerate()
            .filter_map(|(i, x)| Some((i, need(x.limits.clearance?))))
            .collect();
        if spots.areas.iter().all(|x| x.1 == out) {
            spots.areas.clear();
        }
        spots
    }
    /// Clearance of two nets: the value outside every area rule, then the value inside each area.
    /// An empty list means that the first value holds everywhere.
    pub fn needs(&self, a: Option<&NetName>, b: Option<&NetName>) -> (Nm, Vec<(&[Pt], Nm)>) {
        let s = self.spots(a, b);
        let ring = |(i, c): (usize, Nm)| (&self.areas[i].ring[..], c);
        (s.out, s.areas.into_iter().map(ring).collect())
    }

    /// Smallest gaps in the regions that ask for more than `spots.floor()`. `both`: also the part of `o` in the region.
    pub(crate) fn region_gaps(
        &self,
        spots: &Spots,
        s: &Solid,
        o: &Solid,
        both: bool,
    ) -> Vec<(f64, Nm, Pt)> {
        let mut out = Vec::new();
        for (region, need) in spots.regions() {
            for (s, o) in [(s, o), (o, s)].into_iter().take(1 + usize::from(both)) {
                let gap = self.part_gap(region, s, o, need.0 as f64);
                out.extend(gap.map(|(gap, at)| (gap, need, at)));
            }
        }
        out
    }

    fn in_any_area(&self, p: Pt, set: fn(&Limits) -> bool) -> bool {
        let mut areas = self.areas.iter().filter(|a| set(&a.limits));
        areas.any(|a| in_ring(p, &a.ring))
    }

    /// Distance from the part of `s` inside the region to `o`, and the place on `s`; None from `limit` up.
    ///
    /// The nearest point of that part is either the nearest point of all of `s`, or on the border of the region.
    /// Points on the border are rounded to 1 nm.
    fn part_gap(&self, region: Region, s: &Solid, o: &Solid, limit: f64) -> Option<(f64, Pt)> {
        let area = region.and_then(|i| self.areas.get(i));
        let (mut lo, mut hi) = s.bounds();
        let other = grow(o.bounds(), limit);
        for (l, h) in [Some(other), area.map(|a| (a.lo, a.hi))]
            .into_iter()
            .flatten()
        {
            for i in 0..2 {
                (lo[i], hi[i]) = (lo[i].max(l[i]), hi[i].min(h[i]));
            }
        }
        if (0..2).any(|i| lo[i] > hi[i]) {
            return None;
        }
        let set = |l: &Limits| l.clearance.is_some();
        let inside = |p: Pt| match area {
            Some(a) => in_ring(p, &a.ring),
            None => !self.in_any_area(p, set),
        };
        let mut best: Option<(f64, Pt)> = None;
        let mut take = |gap: f64, at: Pt| {
            if gap < limit && best.is_none_or(|b| gap < b.0) {
                best = Some((gap, at));
            }
        };
        let core = s.edges((lo, hi));
        let r = s.r() + o.r();
        for &(a, b) in &core {
            for (c, d) in o.edges(grow(corners(a, b), r + limit)) {
                let (dist, p, q) = closest(a, b, c, d);
                // 2 nm into the copper, so that copper which only touches the region is not in it.
                if dist - r < limit && dist > 0.0 && inside(along(p, q, (s.r() - 2.0) / dist)) {
                    take(dist - r, along(p, q, s.r() / dist));
                }
            }
        }
        for border in self.areas.iter().filter(|a| set(&a.limits)) {
            if area.is_some_and(|a| !std::ptr::eq(a, border)) {
                continue;
            }
            for (a, b) in ring_edges(&border.ring) {
                let Some((from, to)) = clip(a, b, (lo, hi)) else {
                    continue;
                };
                let mut ts = Vec::new();
                for &e in &core {
                    cuts((a, b), e, s.r(), &mut ts);
                }
                if area.is_none() {
                    for other in self.areas.iter().filter(|a| set(&a.limits)) {
                        ring_edges(&other.ring).for_each(|e| cuts((a, b), e, 0.0, &mut ts));
                    }
                }
                ts.retain(|t| *t > from && *t < to);
                ts.extend([from, to]);
                let (dx, dy) = vec(a, b);
                let side = 2.0 / dx.hypot(dy).max(1.0);
                let side = Pt::new((-dy * side).round() as i64, (dx * side).round() as i64);
                for (t, u) in steps(ts) {
                    let mid = along(a, b, (t + u) / 2.0);
                    let borders = area.is_some() || inside(mid + side) || inside(mid - side);
                    if !borders || !s.covers(mid) {
                        continue;
                    }
                    let (p, q) = (along(a, b, t), along(a, b, u));
                    for (c, d) in o.edges(grow(corners(p, q), limit)) {
                        let (dist, at, _) = closest(p, q, c, d);
                        take(dist - o.r(), at);
                    }
                }
            }
        }
        best
    }

    /// Strictest track width over the places the centre line runs through.
    pub(crate) fn width_for(&self, net: Option<&NetName>, s: &Shape) -> Option<(Nm, Nm, Nm)> {
        if let Some(own) = net.and_then(|n| self.nets.get(n)?.width) {
            return Some(own);
        }
        let set = |l: &Limits| l.width.is_some();
        let near =
            |a: &&Area| set(&a.limits) && (0..2).all(|i| s.lo[i] <= a.hi[i] && s.hi[i] >= a.lo[i]);
        let areas: Vec<&Area> = self.areas.iter().filter(near).collect();
        let mut spots: Vec<Pt> = Vec::new();
        for (a, b) in s.edges() {
            let mut ts = vec![0.0, 1.0];
            for x in &areas {
                ring_edges(&x.ring).for_each(|e| cuts((a, b), e, 0.0, &mut ts));
            }
            spots.extend(
                steps(ts)
                    .into_iter()
                    .map(|(t, u)| along(a, b, (t + u) / 2.0)),
            );
        }
        let mut all = Limits::default();
        for a in &areas {
            if spots.iter().any(|p| in_ring(*p, &a.ring)) {
                all = strictest(&all, &a.limits);
            }
        }
        if spots.iter().any(|p| !self.in_any_area(*p, set)) {
            all = strictest(&all, &self.base);
        }
        all.width
    }
}
