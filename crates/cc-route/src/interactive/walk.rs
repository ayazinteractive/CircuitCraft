//! Leads a line around obstacles. Obstacles are octagons, so the detour keeps 45/90 degree corners.
use cc_geom::{Poly, Pt, dist, dist_pt_seg, in_ring, ops, strictly_inside};

/// Added to every clearance (nm): absorbs the rounding of corners and crossings.
pub const MARGIN: f64 = 20.0;
const TOL: f64 = 5.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Way {
    Shortest,
    Forward,
    Backward,
}
pub fn is_45(a: Pt, b: Pt) -> bool {
    let (dx, dy) = (b.x.0 - a.x.0, b.y.0 - a.y.0);
    dx == 0 || dy == 0 || dx.abs() == dy.abs()
}
/// Octagon around everything closer than `r` to the segment.
fn hull(a: Pt, b: Pt, r: f64) -> Poly {
    let outer = if is_45(a, b) {
        let (r1, r2) = (
            r.ceil() as i64,
            (r * std::f64::consts::SQRT_2).ceil() as i64,
        );
        let span = |f: &dyn Fn(Pt) -> i64, r: i64| (f(a).min(f(b)) - r, f(a).max(f(b)) + r);
        let (x0, x1) = span(&|p| p.x.0, r1);
        let (y0, y1) = span(&|p| p.y.0, r1);
        let (s0, s1) = span(&|p| p.x.0 + p.y.0, r2);
        let (d0, d1) = span(&|p| p.x.0 - p.y.0, r2);
        vec![
            Pt::new(x1, x1 - d1),
            Pt::new(x1, s1 - x1),
            Pt::new(s1 - y1, y1),
            Pt::new(d0 + y1, y1),
            Pt::new(x0, x0 - d0),
            Pt::new(x0, s0 - x0),
            Pt::new(s0 - y0, y0),
            Pt::new(d1 + y0, y0),
        ]
    } else {
        let (l, r) = (dist(a, b), r + 2.0);
        let k = r * (std::f64::consts::SQRT_2 - 1.0);
        let corners = [
            (l + r, -k),
            (l + r, k),
            (l + k, r),
            (-k, r),
            (-r, k),
            (-r, -k),
            (-k, -r),
            (l + k, -r),
        ];
        corners.map(|(s, t)| along(a, b, s, t)).to_vec()
    };
    Poly {
        outer,
        holes: vec![],
    }
}
/// Point at distance `s` along ab and `t` to its side.
pub fn along(a: Pt, b: Pt, s: f64, t: f64) -> Pt {
    let l = dist(a, b).max(1.0);
    let (ux, uy) = ((b.x.0 - a.x.0) as f64 / l, (b.y.0 - a.y.0) as f64 / l);
    a + Pt::new(
        (ux * s - uy * t).round() as i64,
        (uy * s + ux * t).round() as i64,
    )
}
/// Everything closer than `r` to a line, or to a polygon if `closed`.
pub fn grow(pts: &[Pt], closed: bool, r: f64) -> Vec<Poly> {
    let mut out: Vec<Poly> = pts.windows(2).map(|w| hull(w[0], w[1], r)).collect();
    if let (true, [first, .., last]) = (closed, pts) {
        out.push(hull(*last, *first, r));
        out.push(Poly {
            outer: pts.to_vec(),
            holes: vec![],
        });
    }
    if let [p] = pts {
        out.push(hull(*p, *p, r));
    }
    out
}
pub fn union(parts: &[Poly]) -> Vec<Poly> {
    ops::union(parts)
}
/// Drops repeated points and points on a straight line.
pub fn simplify(line: &[Pt]) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::with_capacity(line.len());
    for &p in line {
        if out.last() == Some(&p) {
            continue;
        }
        while let [.., a, b] = out[..]
            && (strictly_inside(b, a, p) || dist_pt_seg(b, a, p) <= 2.0)
        {
            out.pop();
        }
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
    out
}

fn sides(r: &[Pt]) -> impl Iterator<Item = (usize, Pt, Pt)> + '_ {
    (0..r.len()).map(|i| (i, r[i], r[(i + 1) % r.len()]))
}
fn rings(area: &[Poly]) -> impl Iterator<Item = &Vec<Pt>> {
    area.iter()
        .flat_map(|p| std::iter::once(&p.outer).chain(&p.holes))
}
fn snap(p: Pt, a: Pt, b: Pt) -> Pt {
    let (dx, dy) = ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64);
    let t = ((p.x.0 - a.x.0) as f64 * dx + (p.y.0 - a.y.0) as f64 * dy) / (dx * dx + dy * dy);
    if t.is_nan() || t <= 0.0 {
        a
    } else if t >= 1.0 {
        b
    } else {
        a + Pt::new((t * dx).round() as i64, (t * dy).round() as i64)
    }
}
/// Nearest point of the ring: (distance, side, point).
fn nearest(ring: &[Pt], p: Pt) -> (f64, usize, Pt) {
    sides(ring)
        .map(|(i, a, b)| (dist_pt_seg(p, a, b), i, snap(p, a, b)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or((f64::MAX, 0, p))
}
/// Is p really inside, not just on the border?
fn deep(area: &[Poly], p: Pt) -> bool {
    let inside = |q: &Poly| in_ring(p, &q.outer) && !q.holes.iter().any(|h| in_ring(p, h));
    area.iter().any(inside) && rings(area).all(|r| nearest(r, p).0 > TOL)
}
/// Points on the border around p, nearest first.
pub fn exits(area: &[Poly], p: Pt) -> Vec<Pt> {
    let mut out: Vec<Pt> = rings(area)
        .flat_map(|r| sides(r).map(|(_, a, b)| snap(p, a, b)))
        .collect();
    out.sort_by(|a, b| dist(p, *a).total_cmp(&dist(p, *b)).then(a.cmp(b)));
    out.dedup();
    out
}
fn total(line: &[Pt]) -> f64 {
    line.windows(2).map(|w| dist(w[0], w[1])).sum()
}
/// Along the ring from p on side i to q on side j.
fn border(ring: &[Pt], (i, p): (usize, Pt), (j, q): (usize, Pt), way: Way) -> Vec<Pt> {
    let n = ring.len();
    let walk = |(i, p): (usize, Pt), (j, q): (usize, Pt)| {
        let ahead = i == j && dist(ring[i], q) >= dist(ring[i], p);
        let steps = if ahead { 0 } else { (j + n - i - 1) % n + 1 };
        let mut out = vec![p];
        out.extend((1..=steps).map(|k| ring[(i + k) % n]));
        out.push(q);
        out
    };
    let forward = walk((i, p), (j, q));
    let mut backward = walk((j, q), (i, p));
    backward.reverse();
    match way {
        Way::Forward => forward,
        Way::Backward => backward,
        Way::Shortest if total(&backward) < total(&forward) => backward,
        Way::Shortest => forward,
    }
}
/// The line with every stretch inside `area` replaced by a stretch of the border. Both ends stay.
pub fn around(line: &[Pt], area: &[Poly], way: Way) -> Option<Vec<Pt>> {
    let mut line = line.to_vec();
    for _ in 0..12 {
        // Cut at every border crossing; each piece is then inside or outside as a whole.
        let mut pts: Vec<Pt> = line.first().copied().into_iter().collect();
        for w in line.windows(2) {
            let mut cuts = Vec::new();
            for (_, c, d) in rings(area).flat_map(|r| sides(r)) {
                let v = |a: Pt, b: Pt| ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64);
                let ((ux, uy), (vx, vy), (wx, wy)) = (v(w[0], w[1]), v(c, d), v(w[0], c));
                let det = ux * vy - uy * vx;
                if det != 0.0 {
                    let t = (wx * vy - wy * vx) / det;
                    let s = (wx * uy - wy * ux) / det;
                    if t > 0.0 && t < 1.0 && (-1e-6..=1.0 + 1e-6).contains(&s) {
                        cuts.push(t);
                    }
                } else if dist_pt_seg(c, w[0], w[1]) <= TOL {
                    let l = ux * ux + uy * uy;
                    cuts.extend(
                        [(wx * ux + wy * uy) / l]
                            .iter()
                            .filter(|t| **t > 0. && **t < 1.),
                    );
                }
            }
            cuts.sort_by(f64::total_cmp);
            let l = dist(w[0], w[1]);
            pts.extend(cuts.iter().map(|t| along(w[0], w[1], t * l, 0.0)));
            pts.push(w[1]);
        }
        pts.dedup();
        let mid = |a: Pt, b: Pt| Pt::new((a.x.0 + b.x.0) / 2, (a.y.0 + b.y.0) / 2);
        let inside: Vec<bool> = (pts.windows(2))
            .map(|w| deep(area, mid(w[0], w[1])))
            .collect();
        let Some(first) = inside.iter().position(|x| *x) else {
            return Some(simplify(&line));
        };
        let (_, i, entry, ring) = rings(area)
            .map(|r| (nearest(r, pts[first]), r))
            .map(|((d, i, q), r)| (d, i, q, r))
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let end = pts.len() - 1;
        let last = (first + 1..=end).rev().find(|&k| {
            inside[k - 1] && (nearest(ring, pts[k]).0 <= TOL || (k == end && deep(area, pts[k])))
        })?;
        let (_, j, exit) = nearest(ring, pts[last]);
        let mut next = pts[..=first].to_vec();
        next.extend(border(ring, (i, entry), (j, exit), way));
        // An end inside the area leaves it on the shortest way; that stretch is not walked again.
        if (first == 0 && deep(area, pts[0])) || (last == end && deep(area, pts[end])) {
            next.extend(&pts[last..]);
            return Some(simplify(&next));
        }
        next.extend(&pts[last..]);
        line = next;
    }
    None
}
