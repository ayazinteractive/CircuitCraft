//! `starved-thermal`: pads and islands that hang on too little copper.
use super::area::{along, cuts, steps};
use super::*;

/// Width of the ring that a pour leaves open around a pad of its own net; the spokes cross it.
pub const THERMAL_GAP: Nm = Nm(250_000);
/// Spokes are counted just inside the outer rim of that ring.
const PROBE: f64 = 240_000.0;

/// Outline of the copper grown by d.
fn grown(s: &Shape, d: f64) -> Vec<Pt> {
    let r = s.r + d;
    let half = |c: Pt, from: f64| {
        (0..=32).map(move |i| {
            let (y, x) = (from + std::f64::consts::PI * f64::from(i) / 32.0).sin_cos();
            c + Pt::new((r * x).round() as i64, (r * y).round() as i64)
        })
    };
    let quarter = std::f64::consts::FRAC_PI_2;
    let mut parts: Vec<Poly> = s
        .edges()
        .map(|(a, b)| {
            let (x, y) = ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64);
            let dir = y.atan2(x);
            Poly {
                outer: half(b, dir - quarter)
                    .chain(half(a, dir + quarter))
                    .collect(),
                holes: vec![],
            }
        })
        .collect();
    if s.closed {
        parts.push(Poly {
            outer: s.pts.clone(),
            holes: vec![],
        });
    }
    let whole = ops::union(&parts).into_iter().next();
    whole.map_or(Vec::new(), |p| p.outer)
}

/// Copper bridges between the pad and fill k; None if the fill surrounds the pad without a gap.
/// shortcut: a spoke counts once it crosses the gap, even if other clearances cut the copper right behind it;
/// follow the copper outward if dead spokes show up on real boards.
fn spokes(s: &Shape, pours: &Pours, k: usize) -> Option<usize> {
    let ring = grown(s, PROBE);
    let covered = |p| pours.covering(p).iter().any(|c| c.0 == k);
    let first = covered(*ring.first()?);
    let (mut now, mut starts, mut solid) = (first, 0, first);
    for (a, b) in ring_edges(&ring) {
        let mut ts = Vec::new();
        for (n, _, c, d) in pours.near(corners(a, b), 0.0) {
            if n == k {
                cuts((a, b), (c, d), 0.0, &mut ts);
            }
        }
        if ts.is_empty() {
            continue;
        }
        ts.extend([0.0, 1.0]);
        for (t, u) in steps(ts) {
            let next = covered(along(a, b, (t + u) / 2.0));
            starts += usize::from(next && !now);
            solid &= next;
            now = next;
        }
    }
    // A bridge that lies over the first point was only counted if the walk entered it again at the end.
    starts += usize::from(first && !now);
    (!solid).then_some(starts)
}

impl Drc {
    /// `contacts`: the same-net copper that touches each piece (fill, polygon) of the pours.
    pub(crate) fn check_thermals(
        &self,
        pours: &Pours,
        contacts: &BTreeMap<(usize, usize), Vec<usize>>,
        cancel: &Cancel,
        out: &mut Vec<Finding>,
    ) {
        let bridged = |k: usize, j: usize| {
            let (_, mask, net, polys) = pours.list[k];
            let same = |n: usize| n != k && pours.list[n].1 & mask != 0 && pours.list[n].2 == net;
            let rings = std::iter::once(&polys[j].outer).chain(&polys[j].holes);
            rings.flat_map(|r| ring_edges(r)).any(|(a, b)| {
                pours
                    .near(corners(a, b), 0.0)
                    .any(|(n, _, c, d)| same(n) && dist_seg_seg(a, b, c, d) <= EPS)
                    || pours.covering(a).iter().any(|c| same(c.0))
            })
        };
        let zones = self.project.board.as_ref().map(|b| &b.zones);
        for (&(k, j), touching) in contacts {
            // A teardrop lies on its pad; it is not a pour with spokes.
            let zone = zones.and_then(|z| z.get(&pours.list[k].0));
            if zone.is_some_and(|z| z.priority >= TEARDROP) {
                continue;
            }
            for &i in touching {
                if cancel.is_cancelled() {
                    return;
                }
                let (item, s) = &self.shapes[i];
                if !matches!(item, Item::Pad(..)) {
                    continue;
                }
                let count = spokes(s, pours, k);
                let m = if count.is_some_and(|n| n < 2) {
                    format!(
                        "Pad is joined to the zone by {} spoke(s), at least 2 required",
                        count.unwrap_or_default()
                    )
                } else if touching.len() == 1 && !bridged(k, j) {
                    "This pad is the only connection of a filled island to its net".into()
                } else {
                    continue;
                };
                out.push(Finding {
                    severity: Severity::Warning,
                    ..finding(
                        "starved-thermal",
                        m,
                        s.center(),
                        vec![item.clone(), Item::Zone(pours.list[k].0)],
                    )
                });
            }
        }
    }
}
