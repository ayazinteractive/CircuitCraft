//! Board edges with arcs: arcs that go on smoothly, and corners made round and sharp again.
use cc_geom::{cross, dist};
use cc_model::*;

type V = (f64, f64);
fn unit(a: Pt, b: Pt) -> Option<V> {
    let d = dist(a, b);
    (d > 0.0).then(|| ((b.x.0 - a.x.0) as f64 / d, (b.y.0 - a.y.0) as f64 / d))
}
fn go(p: Pt, d: V, k: f64) -> Pt {
    p + Pt::new((d.0 * k).round() as i64, (d.1 * k).round() as i64)
}
fn ends(s: &Seg) -> (Pt, Pt) {
    let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = *s;
    (a, b)
}
/// The direction at the end of a segment.
fn heading(s: &Seg) -> Option<V> {
    let (a, b) = ends(s);
    let c = unit(a, b)?;
    let Seg::Arc { mid, .. } = *s else {
        return Some(c);
    };
    // The arc leaves the chord by half its angle on both sides.
    let half = Pt::new((a.x.0 + b.x.0) / 2, (a.y.0 + b.y.0) / 2);
    let n = unit(half, mid)?;
    let turn = 2.0 * (2.0 * dist(half, mid) / dist(a, b)).atan();
    let (sin, cos) = turn.sin_cos();
    Some((c.0 * cos - n.0 * sin, c.1 * cos - n.1 * sin))
}
/// The arc from the end of `before` to `to` that goes on in the same direction; a half circle at the very start.
pub fn arc_on(before: Option<&Seg>, from: Pt, to: Pt) -> Seg {
    let straight = Seg::Line { a: from, b: to };
    let Some(c) = unit(from, to) else {
        return straight;
    };
    let t = before.and_then(heading).unwrap_or((c.1, -c.0));
    let (along, side) = (c.0 * t.0 + c.1 * t.1, c.0 * t.1 - c.1 * t.0);
    let turn = side.abs().atan2(along);
    // Nearly straight on, or straight back: no arc does that.
    if !(0.01..3.0).contains(&turn) {
        return straight;
    }
    let n = (-c.1 * side.signum(), c.0 * side.signum());
    let half = Pt::new((from.x.0 + to.x.0) / 2, (from.y.0 + to.y.0) / 2);
    let mid = go(half, n, dist(from, to) / 2.0 * (turn / 2.0).tan());
    Seg::Arc {
        a: from,
        mid,
        b: to,
    }
}
/// The board edge in one piece, if its segments follow each other.
pub fn outline_segs(b: &Board) -> Option<Vec<Seg>> {
    let segs = b.outline.iter().map(|d| match &d.kind {
        DrawingKind::Seg(s) => Some(s.clone()),
        _ => None,
    });
    let v: Vec<Seg> = segs.collect::<Option<_>>()?;
    let closed = (0..v.len()).all(|i| ends(&v[i]).1 == ends(&v[(i + 1) % v.len()]).0);
    (v.len() > 1 && closed).then_some(v)
}
/// The corners of an edge without its rounding, and the largest rounding. `None` if it has other arcs.
pub fn corners(path: &[Seg]) -> Option<(Vec<Pt>, Nm)> {
    let n = path.len();
    let (mut out, mut radius) = (Vec::new(), 0.0_f64);
    for i in 0..n {
        let (s, next) = (&path[i], &path[(i + 1) % n]);
        match (s, next) {
            (Seg::Line { .. }, Seg::Line { a, .. }) => out.push(*a),
            (Seg::Line { a: p, b: q }, Seg::Arc { a, mid, b }) => {
                let Seg::Line { a: r, b: t } = &path[(i + 2) % n] else {
                    return None;
                };
                let (d, e) = (unit(*p, *q)?, unit(*r, *t)?);
                let k = d.0 * e.1 - d.1 * e.0;
                if k.abs() < 1e-9 {
                    return None;
                }
                let w = ((r.x.0 - q.x.0) as f64, (r.y.0 - q.y.0) as f64);
                let tip = go(*q, d, (w.0 * e.1 - w.1 * e.0) / k);
                // Both sides of a rounding are as long, and its middle is on the line to the corner.
                let even = (dist(*a, tip) - dist(*b, tip)).abs() < 1000.0;
                let turn = (1.0 - (d.0 * e.0 + d.1 * e.1)).max(0.0);
                let r = dist(*a, tip) / (turn / (2.0 - turn).max(1e-9)).sqrt();
                let gap = dist(*mid, tip) - (r.hypot(dist(*a, tip)) - r);
                if !even || gap.abs() > 1000.0 {
                    return None;
                }
                radius = radius.max(r);
                out.push(tip);
            }
            (Seg::Arc { .. }, Seg::Line { .. }) => {}
            (Seg::Arc { .. }, Seg::Arc { .. }) => return None,
        }
    }
    // Rounded to a micrometre: the corners were rounded to whole nanometres.
    let r = (radius / 1000.0).round() as i64 * 1000;
    (out.len() > 2).then_some((out, Nm(r)))
}
/// A closed path with every corner rounded by `r`, or by as much as its sides allow.
pub fn rounded(ring: &[Pt], r: Nm) -> Vec<Seg> {
    let n = ring.len();
    let mut cut = Vec::new();
    for i in 0..n {
        let (p, v, q) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
        let sides = unit(v, p).zip(unit(v, q));
        let Some((a, b)) = sides.filter(|_| r.0 > 0 && cross(p, v, q) != 0) else {
            cut.push((v, None));
            continue;
        };
        let half = (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0).acos() / 2.0;
        let back = (r.0 as f64 / half.tan()).min(dist(v, p).min(dist(v, q)) / 2.0);
        let r = back * half.tan();
        let c = (a.0 + b.0, a.1 + b.1);
        let k = (r / half.sin() - r) / c.0.hypot(c.1);
        cut.push((go(v, a, back), Some((go(v, c, k), go(v, b, back)))));
    }
    let mut out = Vec::new();
    for i in 0..n {
        let (at, arc) = &cut[i];
        let mut from = *at;
        if let Some((mid, b)) = arc {
            out.push(Seg::Arc {
                a: *at,
                mid: *mid,
                b: *b,
            });
            from = *b;
        }
        let to = cut[(i + 1) % n].0;
        if from != to {
            out.push(Seg::Line { a: from, b: to });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mm(v: &[(f64, f64)]) -> Vec<Pt> {
        v.iter().map(|p| Pt::mm(p.0, p.1)).collect()
    }
    #[test]
    fn corners_come_back_after_rounding() {
        for ring in [
            mm(&[(0., 0.), (50., 0.), (50., 35.), (0., 35.)]),
            mm(&[
                (0., 0.),
                (40., 0.),
                (40., 30.),
                (20., 30.),
                (20., 20.),
                (0., 20.),
            ]),
            mm(&[(0., 0.), (30., 7.), (12., 40.)]),
        ] {
            let path = rounded(&ring, Nm::mm(3.0));
            assert_eq!(path.len(), ring.len() * 2);
            for i in 0..path.len() {
                assert_eq!(ends(&path[i]).1, ends(&path[(i + 1) % path.len()]).0);
            }
            let (back, r) = corners(&path).unwrap();
            assert_eq!(r, Nm::mm(3.0));
            assert!(
                ring.iter()
                    .all(|p| back.iter().any(|q| dist(*p, *q) < 100.0)),
                "{back:?}"
            );
            assert_eq!(corners(&rounded(&ring, Nm(0))).unwrap().1, Nm(0));
        }
        // Too large: the two arcs of a side meet in its middle.
        let small = rounded(&mm(&[(0., 0.), (4., 0.), (4., 4.), (0., 4.)]), Nm::mm(9.0));
        assert!(small.iter().all(|s| matches!(s, Seg::Arc { .. })));
    }
    #[test]
    fn an_arc_goes_on_in_the_same_direction() {
        let line = Seg::Line {
            a: Pt::mm(0., 0.),
            b: Pt::mm(10., 0.),
        };
        let arc = arc_on(Some(&line), Pt::mm(10., 0.), Pt::mm(13., 3.));
        let Seg::Arc { mid, .. } = arc else {
            panic!("{arc:?}")
        };
        // A quarter circle around (10, 3).
        assert!((dist(mid, Pt::mm(10., 3.)) - 3e6).abs() < 10.0, "{mid:?}");
        assert!(mid.x > Pt::mm(12., 0.).x);
        let on = heading(&arc).unwrap();
        assert!(on.0.abs() < 1e-5 && on.1 > 0.999, "{on:?}");
    }
}
