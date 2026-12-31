//! Rules about whole nets: differential pairs and track length.
use super::area::{along, cuts, project, steps};
use super::*;

/// How far the gap of a differential pair may be from `pair_gap`, either way.
pub const PAIR_GAP_TOLERANCE: Nm = Nm(10_000);
/// Tracks within this distance of a pad of the pair are its fan-out: neither the gap nor the coupling is checked there.
pub const PAIR_FANOUT: Nm = Nm(2_000_000);
/// Longest run of track that may be uncoupled in one piece.
pub const PAIR_UNCOUPLED: Nm = Nm(5_000_000);
/// Tracks count as side by side up to this many times `pair_gap`, and up to 10 degrees apart.
const SIDE_BY_SIDE: f64 = 3.0;
const SIN_10: f64 = 0.173_648;

/// Length of the centre line.
fn seg_length(s: &Seg) -> f64 {
    match *s {
        Seg::Line { a, b } => dist(a, b),
        Seg::Arc { a, mid, b } => {
            arc_of(a, mid, b).map_or(dist(a, mid) + dist(mid, b), |c| c.r * c.sweep.abs())
        }
    }
}
/// A long parallel neighbour, seen from one core edge.
struct Beside {
    track: usize,
    /// Part of the edge that the neighbour runs along.
    from: f64,
    to: f64,
    /// Signed distance between the centre lines at both ends of the edge.
    ends: (f64, f64),
    /// Half of both widths.
    r: f64,
}
impl Beside {
    fn gap(&self, t: f64) -> f64 {
        (self.ends.0 + (self.ends.1 - self.ends.0) * t).abs() - self.r
    }
}
fn beside(a: Pt, b: Pt, c: Pt, d: Pt, track: usize, r: f64) -> Option<Beside> {
    let (l, m) = (dist(a, b), dist(c, d));
    let turn = (cross(a, b, d) - cross(a, b, c)) as f64;
    if m == 0.0 || turn.abs() > SIN_10 * l * m {
        return None;
    }
    let (p, q) = (project(c, a, b), project(d, a, b));
    let off = |p| cross(c, d, p) as f64 / m;
    Some(Beside {
        track,
        from: p.min(q),
        to: p.max(q),
        ends: (off(a), off(b)),
        r,
    })
}

impl Drc {
    /// The pair rules that set a field; the first rule of a pair wins.
    fn pair_rules<T>(&self, get: impl Fn(&Limits) -> Option<T>) -> Vec<(&NetName, &NetName, T)> {
        let mut out: Vec<(&NetName, &NetName, T)> = Vec::new();
        for r in self.project.rules.values() {
            if let (Scope::Pair(a, b), Some(v)) = (&r.scope, get(&r.limits))
                && a != b
                && !out
                    .iter()
                    .any(|o| (o.0, o.1) == (a, b) || (o.0, o.1) == (b, a))
            {
                out.push((a, b, v));
            }
        }
        out
    }

    /// `pair-gap`: where the tracks run side by side, their edges are `pair_gap` apart (+/- `PAIR_GAP_TOLERANCE`).
    /// `pair-uncoupled`: a run longer than `PAIR_UNCOUPLED` without the other net beside it.
    pub(crate) fn check_pairs(&self, cancel: &Cancel, out: &mut Vec<Finding>) {
        for (a, b, gap) in self.pair_rules(|l| l.pair_gap) {
            let tracks = |n: &NetName| -> Vec<usize> {
                let mine = |i: &usize| {
                    let (item, s) = &self.shapes[*i];
                    matches!(item, Item::Track(_)) && s.net.as_ref() == Some(n)
                };
                (0..self.shapes.len()).filter(mine).collect()
            };
            let (of_a, of_b) = (tracks(a), tracks(b));
            // A net without tracks is an unrouted connection, not an uncoupled one.
            if of_a.is_empty() || of_b.is_empty() {
                continue;
            }
            for (mine, other, first) in [(&of_a, b, true), (&of_b, a, false)] {
                let mut worst: BTreeMap<(usize, usize), (f64, f64, Pt)> = BTreeMap::new();
                let mut alone: Vec<(usize, Pt, Pt, f64)> = Vec::new();
                for &i in mine {
                    if cancel.is_cancelled() {
                        return;
                    }
                    self.couple(i, (a, b), other, gap, &mut alone, &mut |j, gap_here, at| {
                        let off = (gap_here - gap.0 as f64).abs();
                        if off > PAIR_GAP_TOLERANCE.0 as f64 + EPS
                            && worst.get(&(i, j)).is_none_or(|w| off > w.0)
                        {
                            worst.insert((i, j), (off, gap_here, at));
                        }
                    });
                }
                // The gap is the same from both sides: report it once.
                for ((i, j), (_, is, at)) in worst.into_iter().filter(|_| first) {
                    let m = format!(
                        "Pair gap {:.4} mm, {} +/- {} mm required: {} and {}",
                        is / 1e6,
                        gap.to_mm(),
                        PAIR_GAP_TOLERANCE.to_mm(),
                        a.0,
                        b.0
                    );
                    let subjects = [i, j].map(|i| self.shapes[i].0.clone());
                    out.push(finding("pair-gap", m, at, subjects.to_vec()));
                }
                self.uncoupled(alone, other, out);
            }
        }
    }

    /// Splits track `i` into parts with the other net beside it (`beside_at` gets track, gap, place) and parts `alone`.
    fn couple(
        &self,
        i: usize,
        pair: (&NetName, &NetName),
        other: &NetName,
        gap: Nm,
        alone: &mut Vec<(usize, Pt, Pt, f64)>,
        beside_at: &mut dyn FnMut(usize, f64, Pt),
    ) {
        let s = &self.shapes[i].1;
        let reach = gap.0.max(0) as f64 * SIDE_BY_SIDE;
        let k = reach.max(PAIR_FANOUT.0 as f64);
        let window = AABB::from_corners([s.lo[0] - k, s.lo[1] - k], [s.hi[0] + k, s.hi[1] + k]);
        let (mut near, mut pads) = (Vec::new(), Vec::new());
        for n in self.tree.locate_in_envelope_intersecting(&window) {
            let (item, o) = &self.shapes[n.data];
            let Some(net) = o.net.as_ref().filter(|_| o.mask & s.mask != 0) else {
                continue;
            };
            match item {
                Item::Track(_) if net == other => near.push((n.data, o)),
                Item::Pad(..) if net == pair.0 || net == pair.1 => pads.push(o),
                _ => {}
            }
        }
        for (a, b) in s.edges().filter(|e| e.0 != e.1) {
            let mut ts = vec![0.0, 1.0];
            for p in &pads {
                for e in p.edges() {
                    cuts((a, b), e, p.r + PAIR_FANOUT.0 as f64, &mut ts);
                }
            }
            let mut sides = Vec::new();
            for (j, o) in &near {
                for (c, d) in o.edges() {
                    let Some(x) = beside(a, b, c, d, *j, s.r + o.r) else {
                        continue;
                    };
                    let slope = x.ends.1 - x.ends.0;
                    let far = [1.0, -1.0].map(|k| (k * (reach + x.r) - x.ends.0) / slope);
                    let inner = [x.from, x.to].into_iter().chain(far);
                    ts.extend(inner.filter(|t| *t > 0.0 && *t < 1.0));
                    sides.push(x);
                }
            }
            for (t, u) in steps(ts) {
                let m = (t + u) / 2.0;
                let mid = along(a, b, m);
                let fanout = |p: &&Shape| {
                    p.seg_dist(mid, mid) < p.r + PAIR_FANOUT.0 as f64
                        || (p.closed && in_ring(mid, &p.pts))
                };
                if pads.iter().any(fanout) {
                    continue;
                }
                let here = sides
                    .iter()
                    .filter(|x| x.from <= m && m <= x.to && x.gap(m) <= reach);
                match here.min_by(|x, y| x.gap(m).total_cmp(&y.gap(m))) {
                    Some(x) => {
                        for t in [t, u] {
                            beside_at(x.track, x.gap(t), along(a, b, t));
                        }
                    }
                    None => alone.push((i, along(a, b, t), along(a, b, u), (u - t) * dist(a, b))),
                }
            }
        }
    }

    /// Joins the lonely parts that share an end and reports the long runs.
    fn uncoupled(&self, alone: Vec<(usize, Pt, Pt, f64)>, other: &NetName, out: &mut Vec<Finding>) {
        let mut at_end: BTreeMap<Pt, Vec<usize>> = BTreeMap::new();
        for (n, (_, a, b, _)) in alone.iter().enumerate() {
            at_end.entry(*a).or_default().push(n);
            at_end.entry(*b).or_default().push(n);
        }
        let mut seen = vec![false; alone.len()];
        for start in 0..alone.len() {
            let (mut todo, mut run, mut length) = (vec![start], Vec::new(), 0.0);
            while let Some(n) = todo.pop() {
                if std::mem::replace(&mut seen[n], true) {
                    continue;
                }
                let (i, a, b, l) = alone[n];
                length += l;
                run.push(i);
                for end in [a, b] {
                    todo.extend(at_end.get(&end).into_iter().flatten());
                }
            }
            if length <= PAIR_UNCOUPLED.0 as f64 + EPS {
                continue;
            }
            run.sort_unstable();
            run.dedup();
            let (i, a, b, _) = alone[start];
            let name = |n: &Option<NetName>| n.as_ref().map_or(String::new(), |n| n.0.clone());
            let m = format!(
                "{} runs {:.4} mm without {} beside it, at most {} mm allowed",
                name(&self.shapes[i].1.net),
                length / 1e6,
                other.0,
                PAIR_UNCOUPLED.to_mm()
            );
            let subjects = run.iter().map(|i| self.shapes[*i].0.clone()).collect();
            out.push(Finding {
                severity: Severity::Warning,
                ..finding("pair-uncoupled", m, along(a, b, 0.5), subjects)
            });
        }
    }

    /// `length` = (min, max), both included, holds for the sum of a net's track centre lines. Vias add nothing and a
    /// net without tracks is not checked (it is reported as unrouted). The value of a pair comes before the value of
    /// the net, which comes before its class and the all-board rule. Area rules have no length.
    ///
    /// For a pair, (min, max) is the window for **each** of the two nets, not the allowed mismatch. The two nets are
    /// also compared: they may differ by at most `max - min`, so a pair that must match within 0.1 mm at 50 mm is
    /// written (49.95, 50.05).
    pub(crate) fn check_lengths(&self, b: &Board, out: &mut Vec<Finding>) {
        let mut nets: BTreeMap<&NetName, (f64, Pt)> = BTreeMap::new();
        for t in b.tracks.values() {
            if let Some(n) = &t.net {
                let e = nets.entry(n).or_insert_with(|| {
                    let at = match t.seg {
                        Seg::Line { a, b } => along(a, b, 0.5),
                        Seg::Arc { mid, .. } => mid,
                    };
                    (0.0, at)
                });
                e.0 += seg_length(&t.seg);
            }
        }
        let pairs = self.pair_rules(|l| l.length);
        let mut window = |n: &NetName, (min, max): (Nm, Nm)| {
            let Some(&(l, at)) = nets.get(n) else {
                return;
            };
            if l + EPS < min.0 as f64 || l - EPS > max.0 as f64 {
                let m = format!(
                    "Length of {} is {:.4} mm, allowed {} - {} mm",
                    n.0,
                    l / 1e6,
                    min.to_mm(),
                    max.to_mm()
                );
                out.push(finding("length", m, at, vec![Item::Net(n.clone())]));
            }
        };
        for (a, b, w) in &pairs {
            window(a, *w);
            window(b, *w);
        }
        for n in nets
            .keys()
            .filter(|n| !pairs.iter().any(|p| p.0 == **n || p.1 == **n))
        {
            let own = self.nets.get(*n).and_then(|l| l.length);
            if let Some(w) = own.or(self.base.length) {
                window(n, w);
            }
        }
        for (a, b, (min, max)) in pairs {
            let (Some(x), Some(y)) = (nets.get(a), nets.get(b)) else {
                continue;
            };
            let (off, most) = ((x.0 - y.0).abs(), max - min);
            if off - EPS > most.0 as f64 {
                let m = format!(
                    "Lengths of {} and {} differ by {:.4} mm, at most {} mm allowed",
                    a.0,
                    b.0,
                    off / 1e6,
                    most.to_mm()
                );
                let subjects = vec![Item::Net(a.clone()), Item::Net(b.clone())];
                out.push(finding("length", m, x.1, subjects));
            }
        }
    }
}
