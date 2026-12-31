//! The board seen from above: the edge less the holes, with real arcs. Millimetres, y up.
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

pub type P = [f64; 2];
/// Points this close are one point.
const EPS: f64 = 1e-6;
/// Ends of pieces this close meet.
const NEAR: f64 = 5e-6;

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn dist(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn along(a: P, d: P, k: f64) -> P {
    [a[0] + d[0] * k, a[1] + d[1] * k]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arc {
    pub c: P,
    pub r: f64,
    pub start: f64,
    /// Positive runs counterclockwise; a full turn is a circle.
    pub sweep: f64,
}
/// A line, or a part of a circle. The board is on its left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    pub a: P,
    pub b: P,
    pub arc: Option<Arc>,
}
impl Curve {
    pub fn line(a: P, b: P) -> Curve {
        Curve { a, b, arc: None }
    }
    pub fn arc(c: P, r: f64, start: f64, sweep: f64) -> Curve {
        let at = |t: f64| [c[0] + r * t.cos(), c[1] + r * t.sin()];
        let a = at(start);
        let full = sweep.abs() == TAU;
        Curve {
            a,
            b: if full { a } else { at(start + sweep) },
            arc: Some(Arc { c, r, start, sweep }),
        }
    }
    pub fn reversed(self) -> Curve {
        Curve {
            a: self.b,
            b: self.a,
            arc: self.arc.map(|k| Arc {
                start: k.start + k.sweep,
                sweep: -k.sweep,
                ..k
            }),
        }
    }
    fn at(&self, t: f64) -> P {
        match self.arc {
            _ if t <= 0.0 => self.a,
            _ if t >= 1.0 => self.b,
            None => along(self.a, sub(self.b, self.a), t),
            Some(k) => {
                let w = k.start + k.sweep * t;
                [k.c[0] + k.r * w.cos(), k.c[1] + k.r * w.sin()]
            }
        }
    }
    fn cut(&self, from: f64, to: f64) -> Curve {
        Curve {
            a: self.at(from),
            b: self.at(to),
            arc: self.arc.map(|k| Arc {
                start: k.start + k.sweep * from,
                sweep: k.sweep * (to - from),
                ..k
            }),
        }
    }
    /// Right of the direction of travel, so away from the board.
    fn normal(&self, p: P) -> P {
        let d = match self.arc {
            None => {
                let d = sub(self.b, self.a);
                [d[1], -d[0]]
            }
            Some(k) => sub(p, k.c).map(|v| v * k.sweep.signum()),
        };
        d.map(|v| v / d[0].hypot(d[1]))
    }
    /// Where the point lies on the curve, 0 to 1.
    fn find(&self, p: P) -> Option<f64> {
        if dist(p, self.a) < EPS {
            return Some(0.0);
        }
        if dist(p, self.b) < EPS {
            return Some(1.0);
        }
        let (off, t) = match self.arc {
            None => {
                let d = sub(self.b, self.a);
                let t = dot(sub(p, self.a), d) / dot(d, d);
                (dist(p, along(self.a, d, t)), t)
            }
            Some(k) => {
                let q = sub(p, k.c);
                let turn = (q[1].atan2(q[0]) - k.start) * k.sweep.signum();
                (
                    (q[0].hypot(q[1]) - k.r).abs(),
                    turn.rem_euclid(TAU) / k.sweep.abs(),
                )
            }
        };
        (off < EPS && t > 0.0 && t < 1.0).then_some(t)
    }
    /// The curve in pieces that only go up or only go down.
    fn steps(&self) -> Vec<Curve> {
        let Some(k) = self.arc else {
            return vec![*self];
        };
        let (from, to) = (k.start, k.start + k.sweep);
        let (low, high) = (from.min(to), from.max(to));
        let mut at = vec![0.0, 1.0];
        let mut q = ((low - PI / 2.0) / PI).ceil();
        while q * PI + PI / 2.0 < high {
            at.push((q * PI + PI / 2.0 - k.start) / k.sweep);
            q += 1.0;
        }
        at.sort_by(f64::total_cmp);
        at.windows(2)
            .filter(|w| w[0] < w[1])
            .map(|w| self.cut(w[0], w[1]))
            .collect()
    }
    fn bounds(&self) -> [P; 2] {
        let mut out = [self.a, self.a];
        let Some(k) = self.arc else {
            return grow(out, self.b);
        };
        out = grow(out, self.b);
        for q in 0..4 {
            let w = f64::from(q) * PI / 2.0;
            if ((w - k.start) * k.sweep.signum()).rem_euclid(TAU) < k.sweep.abs() {
                out = grow(out, [k.c[0] + k.r * w.cos(), k.c[1] + k.r * w.sin()]);
            }
        }
        out
    }
}
fn grow(b: [P; 2], p: P) -> [P; 2] {
    [
        [b[0][0].min(p[0]), b[0][1].min(p[1])],
        [b[1][0].max(p[0]), b[1][1].max(p[1])],
    ]
}
pub fn bounds(curves: &[Curve]) -> [P; 2] {
    let none = [[f64::MAX; 2], [f64::MIN; 2]];
    curves.iter().fold(none, |b, c| {
        let [lo, hi] = c.bounds();
        grow(grow(b, lo), hi)
    })
}
/// Positive for a ring that runs counterclockwise.
pub fn area(ring: &[Curve]) -> f64 {
    let Some(o) = ring.first().map(|c| c.a) else {
        return 0.0;
    };
    let one = |c: &Curve| {
        let bow = c
            .arc
            .map_or(0.0, |k| k.r * k.r * (k.sweep - k.sweep.sin()) / 2.0);
        cross(sub(c.a, o), sub(c.b, o)) / 2.0 + bow
    };
    ring.iter().map(one).sum()
}
/// All points where two curves meet; where they run along each other, the ends of that part.
fn meet(u: &Curve, v: &Curve) -> Vec<(P, f64, f64)> {
    let mut all = vec![u.a, u.b, v.a, v.b];
    let round = |l: &Curve, k: &Arc| {
        let d = sub(l.b, l.a);
        let d = d.map(|x| x / d[0].hypot(d[1]));
        let foot = along(l.a, d, dot(sub(k.c, l.a), d));
        let off = dist(foot, k.c);
        let h = (k.r * k.r - off * off).max(0.0).sqrt();
        [along(foot, d, h), along(foot, d, -h)]
    };
    match (&u.arc, &v.arc) {
        (None, None) => {
            let (d, e) = (sub(u.b, u.a), sub(v.b, v.a));
            let n = cross(d, e);
            if n != 0.0 {
                all.push(along(u.a, d, cross(sub(v.a, u.a), e) / n));
            }
        }
        (None, Some(k)) => all.extend(round(u, k)),
        (Some(k), None) => all.extend(round(v, k)),
        (Some(k), Some(j)) => {
            let d = sub(j.c, k.c);
            let far = d[0].hypot(d[1]);
            if far > EPS {
                let d = d.map(|x| x / far);
                let x = (far * far + k.r * k.r - j.r * j.r) / (2.0 * far);
                let h = (k.r * k.r - x * x).max(0.0).sqrt();
                let foot = along(k.c, d, x);
                all.extend([h, -h].map(|h| along(foot, [-d[1], d[0]], h)));
            }
        }
    }
    let on = |p: P| Some((p, u.find(p)?, v.find(p)?));
    all.into_iter().filter_map(on).collect()
}

/// A round hole, or a slot between the centres of its round ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    pub p: P,
    pub q: P,
    pub r: f64,
}
impl Hole {
    /// Clockwise, so that the board is on the left.
    fn ring(&self) -> Vec<Curve> {
        let d = sub(self.q, self.p);
        let l = d[0].hypot(d[1]);
        if l < EPS {
            return vec![Curve::arc(self.p, self.r, 0.0, -TAU)];
        }
        let n = [-d[1] / l * self.r, d[0] / l * self.r];
        let w = n[1].atan2(n[0]);
        let far = Curve::arc(self.q, self.r, w, -PI);
        let near = Curve::arc(self.p, self.r, w + PI, -PI);
        vec![
            Curve::line(near.b, far.a),
            far,
            Curve::line(far.b, near.a),
            near,
        ]
    }
    /// How far the point is outside, and the direction away from the hole there.
    fn off(&self, m: P) -> (f64, P) {
        let d = sub(self.q, self.p);
        let l = dot(d, d);
        let t = if l > 0.0 {
            (dot(sub(m, self.p), d) / l).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let away = sub(m, along(self.p, d, t));
        (away[0].hypot(away[1]) - self.r, away)
    }
}
/// Rings that can be asked whether a point is inside; every ring turns the answer around.
struct Inside(Vec<Curve>);
impl Inside {
    fn new<'a>(curves: impl IntoIterator<Item = &'a Curve>) -> Inside {
        Inside(curves.into_iter().flat_map(Curve::steps).collect())
    }
    fn has(&self, p: P) -> bool {
        let right = |c: &&Curve| {
            if (c.a[1] > p[1]) == (c.b[1] > p[1]) {
                return false;
            }
            let x = match c.arc {
                None => c.a[0] + (c.b[0] - c.a[0]) * (p[1] - c.a[1]) / (c.b[1] - c.a[1]),
                Some(k) => {
                    let y = p[1] - k.c[1];
                    let side = (k.start + k.sweep / 2.0).cos().signum();
                    k.c[0] + side * (k.r * k.r - y * y).max(0.0).sqrt()
                }
            };
            x > p[0]
        };
        self.0.iter().filter(right).count() % 2 == 1
    }
}

/// One piece of the board: its outer ring counterclockwise and its holes clockwise.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub outer: Vec<Curve>,
    pub holes: Vec<Vec<Curve>>,
}
/// Cuts the holes out of the area inside the rings. Holes may cross the edge and each other.
pub fn cut(mut rings: Vec<Vec<Curve>>, holes: &[Hole]) -> Result<Vec<Face>, String> {
    rings.retain(|r| area(r).abs() > EPS);
    let each: Vec<Inside> = rings.iter().map(Inside::new).collect();
    for (i, ring) in rings.iter_mut().enumerate() {
        let p = ring[0].at(0.5);
        let around = (0..each.len()).filter(|&j| j != i && each[j].has(p));
        if (around.count() % 2 == 0) != (area(ring) > 0.0) {
            ring.reverse();
            ring.iter_mut().for_each(|c| *c = c.reversed());
        }
    }
    let edge: Vec<Curve> = rings.concat();
    let inside = Inside::new(&edge);
    // The curves of the edge one by one, then the holes.
    let n = edge.len();
    let mut items: Vec<Vec<Curve>> = edge.iter().map(|c| vec![*c]).collect();
    items.extend(holes.iter().map(Hole::ring));
    let boxes: Vec<[P; 2]> = items.iter().map(|i| bounds(i)).collect();
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| boxes[a][0][0].total_cmp(&boxes[b][0][0]));
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
    for (k, &i) in order.iter().enumerate() {
        for &j in &order[k + 1..] {
            if boxes[j][0][0] > boxes[i][1][0] + EPS {
                break;
            }
            if boxes[j][0][1] > boxes[i][1][1] + EPS || boxes[i][0][1] > boxes[j][1][1] + EPS {
                continue;
            }
            if i < n && j < n {
                let inner = |t: f64| t > 0.0 && t < 1.0;
                let hits = meet(&edge[i], &edge[j]);
                if let Some((p, ..)) = hits.iter().find(|h| inner(h.1) || inner(h.2)) {
                    return Err(format!(
                        "the board edge crosses or touches itself {:.3} mm, {:.3} mm from the lower left corner",
                        p[0], p[1]
                    ));
                }
            } else {
                near[i].push(j);
                near[j].push(i);
            }
        }
    }
    let mut pieces = Vec::new();
    for (i, item) in items.iter().enumerate() {
        near[i].sort_unstable();
        for c in item {
            let mut at = vec![0.0, 1.0];
            for j in &near[i] {
                at.extend(items[*j].iter().flat_map(|o| meet(c, o)).map(|h| h.1));
            }
            at.sort_by(f64::total_cmp);
            let size = c.arc.map_or(dist(c.a, c.b), |k| k.r * k.sweep.abs());
            at.dedup_by(|b, a| (*b - *a) * size < 2.0 * EPS && *b < 1.0);
            if let [.., a, _] = at[..]
                && a > 0.0
                && (1.0 - a) * size < 2.0 * EPS
            {
                at.remove(at.len() - 2);
            }
            for w in at.windows(2) {
                let m = c.at((w[0] + w[1]) / 2.0);
                let away = c.normal(m);
                let keep = near[i].iter().filter(|j| **j >= n).all(|&j| {
                    let (off, out) = holes[j - n].off(m);
                    if off.abs() > EPS {
                        return off > 0.0;
                    }
                    // They run along each other: on the same side one of two holes counts, the edge does not.
                    let against = dot(away, out) < 0.0;
                    if i < n { against } else { against && i < j }
                });
                let on_edge = |j: &usize| *j < n && edge[*j].find(m).is_some();
                if keep && (i < n || inside.has(m) && !near[i].iter().any(on_edge)) {
                    pieces.push(if at.len() == 2 { *c } else { c.cut(w[0], w[1]) });
                }
            }
        }
    }
    faces(join(pieces)?)
}
/// Puts the pieces one after the other.
fn join(pieces: Vec<Curve>) -> Result<Vec<Vec<Curve>>, String> {
    let cell = |p: P| p.map(|v| (v / 1e-5).floor() as i64);
    let mut starts: BTreeMap<[i64; 2], Vec<usize>> = BTreeMap::new();
    for (i, c) in pieces.iter().enumerate() {
        starts.entry(cell(c.a)).or_default().push(i);
    }
    let mut used = vec![false; pieces.len()];
    let mut out = Vec::new();
    for first in 0..pieces.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let mut ring = vec![pieces[first]];
        let mut end = pieces[first].b;
        while dist(end, ring[0].a) >= NEAR {
            let [x, y] = cell(end);
            let around = (-1..=1).flat_map(|i| (-1..=1).map(move |j| [x + i, y + j]));
            let next = around
                .filter_map(|c| starts.get(&c))
                .flatten()
                .find(|&&i| !used[i] && dist(pieces[i].a, end) < NEAR);
            let Some(&i) = next else {
                return Err(format!(
                    "a hole and the board edge could not be joined {:.3} mm, {:.3} mm from the lower left corner",
                    end[0], end[1]
                ));
            };
            used[i] = true;
            ring.push(pieces[i]);
            end = pieces[i].b;
        }
        out.push(ring);
    }
    Ok(out)
}
fn faces(rings: Vec<Vec<Curve>>) -> Result<Vec<Face>, String> {
    let (outer, holes): (Vec<_>, Vec<_>) = rings.into_iter().partition(|r| area(r) > 0.0);
    let tests: Vec<Inside> = outer.iter().map(Inside::new).collect();
    let mut out: Vec<Face> = outer
        .into_iter()
        .map(|outer| Face {
            outer,
            holes: Vec::new(),
        })
        .collect();
    for h in holes {
        let p = h[0].at(0.5);
        let around = (0..out.len()).filter(|&i| tests[i].has(p));
        let least = around.min_by(|&a, &b| area(&out[a].outer).total_cmp(&area(&out[b].outer)));
        let i = least.ok_or("a hole is outside of the board")?;
        out[i].holes.push(h);
    }
    if out.is_empty() {
        return Err("the board edge encloses no area".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn square(a: f64, b: f64) -> Vec<Curve> {
        let c = [[a, a], [b, a], [b, b], [a, b]];
        (0..4).map(|i| Curve::line(c[i], c[(i + 1) % 4])).collect()
    }
    fn total(f: &[Face]) -> f64 {
        let one = |f: &Face| area(&f.outer) + f.holes.iter().map(|h| area(h)).sum::<f64>();
        f.iter().map(one).sum()
    }
    fn hole(p: P, q: P, r: f64) -> Hole {
        Hole { p, q, r }
    }
    #[test]
    fn holes_inside_across_the_edge_and_across_each_other() {
        let go = |h: &[Hole]| cut(vec![square(0.0, 10.0)], h).unwrap();
        let round = |x, y| hole([x, y], [x, y], 1.0);
        // The lens two unit circles share at the distance 1.
        let lens = 2.0 * PI / 3.0 - 3f64.sqrt() / 2.0;
        let slot = |x| hole([x, 5.0], [x + 2.0, 5.0], 1.0);
        for (holes, want, faces, rings) in [
            (vec![round(5.0, 5.0)], PI, 1, 1),
            (
                vec![round(5.0, 5.0), round(6.0, 5.0)],
                2.0 * PI - lens,
                1,
                1,
            ),
            // On the edge, on a corner, outside, and just touching the edge from outside.
            (vec![round(0.0, 5.0)], PI / 2.0, 1, 0),
            (vec![round(10.0, 10.0)], PI / 4.0, 1, 0),
            (vec![round(20.0, 5.0), round(-1.0, 5.0)], 0.0, 1, 0),
            // Slots along the same line, and one along the edge.
            (vec![slot(3.0), slot(4.0)], PI + 6.0, 1, 1),
            (vec![slot(3.0), slot(3.5), slot(4.0)], PI + 6.0, 1, 1),
            (vec![hole([3.0, 1.0], [5.0, 1.0], 1.0)], PI + 4.0, 1, 0),
            (
                vec![hole([3.0, 0.0], [5.0, 0.0], 1.0)],
                PI / 2.0 + 2.0,
                1,
                0,
            ),
            // Cut in two.
            (vec![hole([5.0, -2.0], [5.0, 12.0], 1.0)], 20.0, 2, 0),
            // One inside the other.
            (
                vec![round(5.0, 5.0), hole([5.2, 5.0], [5.2, 5.0], 0.3)],
                PI,
                1,
                1,
            ),
        ] {
            let f = go(&holes);
            let got = 100.0 - total(&f);
            assert!((got - want).abs() < 1e-6, "{holes:?}: {got} {want}");
            assert_eq!(f.len(), faces, "{holes:?}");
            assert_eq!(
                f.iter().map(|f| f.holes.len()).sum::<usize>(),
                rings,
                "{holes:?}"
            );
        }
    }
    #[test]
    fn cutouts_islands_and_a_crossed_edge() {
        let mut inner = square(2.0, 8.0);
        inner.reverse();
        inner.iter_mut().for_each(|c| *c = c.reversed());
        let rings = vec![inner, square(4.0, 6.0), square(0.0, 10.0)];
        let f = cut(rings.clone(), &[hole([5.0, 5.0], [5.0, 5.0], 0.5)]).unwrap();
        assert_eq!(f.len(), 2);
        assert!((total(&f) - (100.0 - 36.0 + 4.0 - PI / 4.0)).abs() < 1e-9);
        let crossed = vec![square(0.0, 10.0), square(5.0, 15.0)];
        assert!(cut(crossed, &[]).unwrap_err().contains("crosses"));
        assert!(cut(vec![], &[]).is_err());
    }
}
