//! Curves: evaluation, the parameter of a point, and chords within a tolerance.
use crate::part21::{Entity, File, Part, Val, numbers};
use crate::vec::*;
use std::f64::consts::{FRAC_PI_4, TAU};

/// Highest degree of a spline.
const DEGREE: usize = 15;
/// Control points of one spline.
const POLES: usize = 200_000;
/// Points on one edge.
const CHORDS: usize = 4096;

/// The knots of a spline in one direction.
#[derive(Clone, Debug)]
pub struct Basis {
    pub degree: usize,
    knots: Vec<f64>,
}
impl Basis {
    pub fn new(degree: f64, mults: &[f64], knots: &[f64], poles: usize) -> Result<Basis, String> {
        let bad = || String::from("a spline has wrong knots");
        let degree = degree as usize;
        if !(1..=DEGREE).contains(&degree) || mults.len() != knots.len() || poles > POLES {
            return Err(bad());
        }
        let mut all = Vec::new();
        for (m, k) in mults.iter().zip(knots) {
            if all.last().is_some_and(|l| l > k) || !(0.0..=1e6).contains(m) {
                return Err(bad());
            }
            all.extend(std::iter::repeat_n(*k, *m as usize));
            if all.len() > POLES + DEGREE + 1 {
                return Err(bad());
            }
        }
        let b = Basis { degree, knots: all };
        let ok = poles > degree && b.knots.len() == poles + degree + 1 && b.range().0 < b.range().1;
        ok.then_some(b).ok_or_else(bad)
    }
    fn bezier(degree: f64, poles: usize) -> Result<Basis, String> {
        Basis::new(degree, &[degree + 1.0; 2], &[0.0, 1.0], poles)
    }
    pub fn range(&self) -> (f64, f64) {
        let n = self.knots.len() - 1 - self.degree;
        (self.knots[self.degree], self.knots[n])
    }
    /// The distinct knots inside the range, ends included.
    pub fn spans(&self) -> Vec<f64> {
        let n = self.knots.len() - self.degree;
        let mut k = self.knots[self.degree..n].to_vec();
        k.dedup();
        k
    }
    /// The first control point that counts at `t`, the weights and their derivatives.
    pub fn weights(&self, t: f64) -> (usize, [f64; DEGREE + 1], [f64; DEGREE + 1]) {
        let (p, k) = (self.degree, &self.knots);
        let last = k.len() - p - 2;
        let span = k.partition_point(|v| *v <= t).clamp(p + 1, last + 1) - 1;
        // The last span may be empty.
        let span = (p..=span).rev().find(|s| k[*s] < k[s + 1]).unwrap_or(span);
        let (mut n, mut d) = ([0.0; DEGREE + 1], [0.0; DEGREE + 1]);
        n[0] = 1.0;
        for j in 1..=p {
            let old = n;
            n = [0.0; DEGREE + 1];
            for r in 0..j {
                let (lo, hi) = (k[span + 1 + r - j], k[span + 1 + r]);
                let w = if hi > lo { old[r] / (hi - lo) } else { 0.0 };
                n[r] += w * (hi - t);
                n[r + 1] += w * (t - lo);
                if j == p {
                    d[r] -= w * p as f64;
                    d[r + 1] += w * p as f64;
                }
            }
        }
        (span - p, n, d)
    }
}
/// Control points with their weight multiplied in.
pub fn poles(points: Vec<V>, weights: &[f64]) -> Result<Vec<[f64; 4]>, String> {
    if !weights.is_empty()
        && (weights.len() != points.len() || weights.iter().any(|w| !(1e-12..1e12).contains(w)))
    {
        return Err("a spline has wrong weights".into());
    }
    let w = |i: usize| weights.get(i).copied().unwrap_or(1.0);
    let all = points.into_iter().enumerate();
    Ok(all
        .map(|(i, p)| {
            let w = w(i);
            [p[0] * w, p[1] * w, p[2] * w, w]
        })
        .collect())
}
/// Point and derivative from homogeneous sums.
pub fn project(s: [f64; 4], d: [f64; 4]) -> (V, V) {
    let p = [0, 1, 2].map(|k| s[k] / s[3]);
    (p, [0, 1, 2].map(|k| (d[k] - p[k] * d[3]) / s[3]))
}

#[derive(Clone, Debug)]
pub enum Curve {
    Line {
        o: V,
        d: V,
    },
    /// Half axes along x and y of the frame.
    Ellipse {
        f: Frame,
        a: f64,
        b: f64,
    },
    Hyperbola {
        f: Frame,
        a: f64,
        b: f64,
    },
    Parabola {
        f: Frame,
        focal: f64,
    },
    Spline {
        basis: Basis,
        poles: Vec<[f64; 4]>,
        closed: bool,
    },
    Polyline(Vec<V>),
}

pub fn point(file: &File, id: u32) -> Result<V, String> {
    let e = file.get(id)?;
    let p = e
        .part("CARTESIAN_POINT")
        .or_else(|| e.part("DIRECTION"))
        .ok_or_else(|| format!("unsupported point {}", e.name()))?;
    match p.nums(1)[..] {
        [x, y, z] => Ok([x, y, z]),
        [x, y] => Ok([x, y, 0.0]),
        _ => Err(format!("#{id} has no coordinates")),
    }
}
pub fn frame(file: &File, id: u32) -> Result<Frame, String> {
    let e = file.get(id)?;
    let p = e.first();
    let dir = |i: usize| match p.args.get(i) {
        Some(Val::Ref(i)) => point(file, *i).map(Some),
        _ => Ok(None),
    };
    let o = point(file, p.id(1)?)?;
    match p.name {
        "AXIS2_PLACEMENT_3D" => Ok(Frame::new(o, dir(2)?.unwrap_or(Frame::WORLD.z), dir(3)?)),
        "AXIS1_PLACEMENT" => Ok(Frame::new(o, dir(2)?.unwrap_or(Frame::WORLD.z), None)),
        n => Err(format!("unsupported placement {n}")),
    }
}
/// A length that has to be positive.
pub fn size(p: &Part, i: usize) -> Result<f64, String> {
    let v = p.num(i)?;
    (v > 0.0)
        .then_some(v)
        .ok_or_else(|| format!("{} with size {v}", p.name))
}
fn vector(file: &File, id: u32) -> Result<V, String> {
    let e = file.get(id)?;
    let (dir, l) = (e.first().id(1)?, e.first().num(2)?);
    let d = unit(point(file, dir)?).filter(|_| l != 0.0);
    Ok(mul(d.ok_or("a vector without direction")?, l))
}

impl Curve {
    pub fn read(file: &File, id: u32) -> Result<Curve, String> {
        Curve::nested(file, id, 0)
    }
    fn nested(file: &File, id: u32, depth: usize) -> Result<Curve, String> {
        let e = file.get(id)?;
        if e.0.len() > 1 {
            return spline(file, &e);
        }
        let p = e.first();
        Ok(match p.name {
            "LINE" => Curve::Line {
                o: point(file, p.id(1)?)?,
                d: vector(file, p.id(2)?)?,
            },
            "CIRCLE" => Curve::Ellipse {
                f: frame(file, p.id(1)?)?,
                a: size(p, 2)?,
                b: size(p, 2)?,
            },
            "ELLIPSE" => Curve::Ellipse {
                f: frame(file, p.id(1)?)?,
                a: size(p, 2)?,
                b: size(p, 3)?,
            },
            "HYPERBOLA" => Curve::Hyperbola {
                f: frame(file, p.id(1)?)?,
                a: size(p, 2)?,
                b: size(p, 3)?,
            },
            "PARABOLA" => Curve::Parabola {
                f: frame(file, p.id(1)?)?,
                focal: size(p, 2)?,
            },
            // The edge's own ends trim it.
            "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "TRIMMED_CURVE"
                if depth < 8 =>
            {
                Curve::nested(file, p.id(1)?, depth + 1)?
            }
            "POLYLINE" => {
                let points: Result<Vec<V>, String> = p.ids(1).map(|i| point(file, i)).collect();
                let points = points?;
                if points.len() < 2 || points.len() > POLES {
                    return Err("a polyline without points".into());
                }
                Curve::Polyline(points)
            }
            _ => return spline(file, &e),
        })
    }
    pub fn at(&self, t: f64) -> V {
        self.both(t).0
    }
    /// Point and derivative.
    pub fn both(&self, t: f64) -> (V, V) {
        match self {
            Curve::Line { o, d } => (add(*o, mul(*d, t)), *d),
            Curve::Ellipse { f, a, b } => {
                let (s, c) = t.sin_cos();
                (f.out([a * c, b * s, 0.0]), f.dir([-a * s, b * c, 0.0]))
            }
            Curve::Hyperbola { f, a, b } => {
                let (s, c) = (t.sinh(), t.cosh());
                (f.out([a * c, b * s, 0.0]), f.dir([a * s, b * c, 0.0]))
            }
            Curve::Parabola { f, focal } => (
                f.out([focal * t * t, 2.0 * focal * t, 0.0]),
                f.dir([2.0 * focal * t, 2.0 * focal, 0.0]),
            ),
            Curve::Spline { basis, poles, .. } => {
                let (lo, hi) = basis.range();
                let (first, n, d) = basis.weights(wrap(t, (lo, hi), self.period()));
                let (mut s, mut e) = ([0.0; 4], [0.0; 4]);
                for (i, q) in poles[first..=first + basis.degree].iter().enumerate() {
                    for k in 0..4 {
                        s[k] += n[i] * q[k];
                        e[k] += d[i] * q[k];
                    }
                }
                project(s, e)
            }
            Curve::Polyline(p) => {
                let i = (t.max(0.0) as usize).min(p.len() - 2);
                let d = sub(p[i + 1], p[i]);
                (add(p[i], mul(d, t - i as f64)), d)
            }
        }
    }
    pub fn period(&self) -> Option<f64> {
        match self {
            Curve::Ellipse { .. } => Some(TAU),
            Curve::Spline { basis, closed, .. } => {
                let (lo, hi) = basis.range();
                closed.then_some(hi - lo)
            }
            Curve::Polyline(p) => {
                (dist(p[0], p[p.len() - 1]) < 1e-9).then_some(p.len() as f64 - 1.0)
            }
            _ => None,
        }
    }
    /// Parameters between which the curve has no kink; the first and the last bound it.
    /// `None` for a curve without end.
    pub fn spans(&self) -> Option<Vec<f64>> {
        match self {
            Curve::Ellipse { .. } => Some((0..=8).map(|i| f64::from(i) * FRAC_PI_4).collect()),
            Curve::Spline { basis, .. } => Some(basis.spans()),
            Curve::Polyline(p) => Some((0..p.len()).map(|i| i as f64).collect()),
            _ => None,
        }
    }
    /// The parameter of a point on the curve.
    pub fn param(&self, p: V) -> f64 {
        match self {
            Curve::Line { o, d } => dot(sub(p, *o), *d) / dot(*d, *d),
            Curve::Ellipse { f, a, b } => {
                let q = f.local(p);
                (q[1] / b).atan2(q[0] / a)
            }
            Curve::Hyperbola { f, b, .. } => (f.local(p)[1] / b).asinh(),
            Curve::Parabola { f, focal } => f.local(p)[1] / (2.0 * focal),
            _ => {
                let map = |p: V| p;
                nearest(self, &map, &samples(self, &map), p, None).0
            }
        }
    }
    /// The points between `a` and `b`, which are not part of the result.
    /// `forward`: the parameter grows on the way. `whole`: the edge starts and ends in the same vertex.
    pub fn chords(&self, a: V, b: V, forward: bool, whole: bool, tol: f64) -> Vec<V> {
        if matches!(self, Curve::Line { .. }) {
            return Vec::new();
        }
        let (from, to) = if forward { (a, b) } else { (b, a) };
        let (lo, mut hi) = (self.param(from), self.param(to));
        if let Some(period) = self.period() {
            if whole {
                hi = lo + period;
            } else {
                hi = lo + (hi - lo).rem_euclid(period);
                // Rounding must not turn a tiny arc into a full turn.
                if period - (hi - lo) < 1e-6 * period && dist(a, b) < 1e-5 * self.extent() {
                    hi = lo;
                }
            }
        }
        let mut out = Vec::new();
        if let Curve::Ellipse { a: r, b, .. } = self {
            let n = steps(r.max(*b), hi - lo, tol);
            out.extend((1..n).map(|i| self.at(lo + (hi - lo) * i as f64 / n as f64)));
        } else {
            let mut t = vec![lo];
            let period = self.period().unwrap_or(f64::INFINITY);
            for k in self.spans().unwrap_or_default() {
                t.extend(
                    [k, k + period]
                        .into_iter()
                        .filter(|k| lo + 1e-9 < *k && *k < hi - 1e-9),
                );
            }
            t.push(hi);
            t.sort_by(f64::total_cmp);
            for (i, w) in t.windows(2).enumerate() {
                if i > 0 {
                    out.push(self.at(w[0]));
                }
                let least = if whole && t.len() < 5 { 2 } else { 0 };
                let ends = [(w[0], self.at(w[0])), (w[1], self.at(w[1]))];
                self.split(ends, tol, least, 12, &mut out);
            }
        }
        if !forward {
            out.reverse();
        }
        out
    }
    fn extent(&self) -> f64 {
        match self {
            Curve::Ellipse { a, b, .. } => a.max(*b),
            _ => 1.0,
        }
    }
    fn split(&self, [a, b]: [(f64, V); 2], tol: f64, least: u32, depth: u32, out: &mut Vec<V>) {
        let t = |k: f64| a.0 + (b.0 - a.0) * k;
        let m = (t(0.5), self.at(t(0.5)));
        let flat = [t(0.25), t(0.75)].map(|t| off_chord(self.at(t), a.1, b.1));
        let off = flat[0].max(flat[1]).max(off_chord(m.1, a.1, b.1));
        if (off > tol || least > 0) && depth > 0 && out.len() < CHORDS {
            self.split([a, m], tol, least.saturating_sub(1), depth - 1, out);
            out.push(m.1);
            self.split([m, b], tol, least.saturating_sub(1), depth - 1, out);
        }
    }
}
/// Chords for an arc; a radius near the tolerance gets a coarse polygon.
pub fn steps(r: f64, angle: f64, tol: f64) -> usize {
    let most = if r > 2.0 * tol {
        FRAC_PI_4
    } else {
        2.0 * FRAC_PI_4
    };
    let step = (2.0 * (1.0 - tol / r).clamp(-1.0, 1.0).acos()).min(most);
    let n = (angle.abs() / step.max(1e-3) - 1e-6).ceil();
    (n as usize).clamp(1, CHORDS)
}
/// Brings a parameter into the range of a curve or surface.
pub fn wrap(t: f64, (lo, hi): (f64, f64), period: Option<f64>) -> f64 {
    match period {
        Some(p) if !(lo..=hi).contains(&t) => lo + (t - lo).rem_euclid(p),
        _ => t.clamp(lo, hi),
    }
}

/// Points along a bounded curve, where the search for the nearest one starts.
/// `map` may project the curve first, for example onto a plane.
pub fn samples(curve: &Curve, map: &impl Fn(V) -> V) -> Vec<(f64, V)> {
    let spans = curve.spans().unwrap_or_default();
    let parts = 64_usize.div_ceil(spans.len().max(1)).max(4);
    let inner = spans.windows(2).flat_map(|w| {
        let (a, d) = (w[0], w[1] - w[0]);
        (0..parts).map(move |i| a + d * i as f64 / parts as f64)
    });
    let all = inner.chain(spans.last().copied());
    all.map(|t| (t, map(curve.at(t)))).collect()
}
/// Parameter of the point nearest to `target`, which is already mapped, and the distance.
pub fn nearest(
    curve: &Curve,
    map: &impl Fn(V) -> V,
    samples: &[(f64, V)],
    target: V,
    hint: Option<f64>,
) -> (f64, f64) {
    let near = hint.map(|t| newton(curve, map, target, t));
    if let Some(n) = near.filter(|n| n.1 < 1e-7) {
        return n;
    }
    let far = |s: &(f64, V)| dist(s.1, target);
    let best = samples
        .iter()
        .min_by(|a, b| far(a).total_cmp(&far(b)))
        .map_or((0.0, f64::MAX), |s| newton(curve, map, target, s.0));
    near.filter(|n| n.1 <= best.1).unwrap_or(best)
}
fn newton(curve: &Curve, map: &impl Fn(V) -> V, target: V, mut t: f64) -> (f64, f64) {
    let k = curve.spans().unwrap_or_default();
    let (Some(&lo), Some(&hi)) = (k.first(), k.last()) else {
        return (t, f64::MAX);
    };
    let h = (hi - lo) * 1e-6;
    let at = |t: f64| map(curve.at(t));
    let mut best = (t, dist(at(t), target));
    for _ in 0..12 {
        let d = mul(sub(at(t + h), at(t - h)), 0.5 / h);
        let l = dot(d, d);
        if l <= 0.0 {
            break;
        }
        let dt = dot(sub(target, at(t)), d) / l;
        t += dt;
        if curve.period().is_none() {
            t = t.clamp(lo, hi);
        }
        let far = dist(at(t), target);
        if far < best.1 {
            best = (t, far);
        }
        if dt.abs() < 1e-12 * (hi - lo) {
            break;
        }
    }
    best
}

fn spline(file: &File, e: &Entity) -> Result<Curve, String> {
    let points = |p: &Part, i: usize| -> Result<Vec<V>, String> {
        p.ids(i).map(|i| point(file, i)).collect()
    };
    let known = e.part("B_SPLINE_CURVE_WITH_KNOTS");
    // In an instance of several types each part has only its own arguments, without the name.
    let (degree, points, knots) = match (e.part("B_SPLINE_CURVE"), known) {
        (Some(b), Some(k)) => (b.num(0)?, points(b, 1)?, Some((k.nums(0), k.nums(1)))),
        (Some(b), None) if e.part("BEZIER_CURVE").is_some() => (b.num(0)?, points(b, 1)?, None),
        (None, Some(k)) => (k.num(1)?, points(k, 2)?, Some((k.nums(6), k.nums(7)))),
        _ => match e.part("BEZIER_CURVE") {
            Some(b) => (b.num(1)?, points(b, 2)?, None),
            None => return Err(format!("unsupported curve {}", e.name())),
        },
    };
    let basis = match knots {
        Some((m, k)) => Basis::new(degree, &m, &k, points.len())?,
        None => Basis::bezier(degree, points.len())?,
    };
    let weights = e
        .part("RATIONAL_B_SPLINE_CURVE")
        .map_or(Vec::new(), |p| p.nums(0));
    let mut c = Curve::Spline {
        basis,
        poles: poles(points, &weights)?,
        closed: false,
    };
    let ends = c.spans().unwrap_or_default();
    let shut = dist(c.at(ends[0]), c.at(ends[ends.len() - 1])) < 1e-6;
    if let Curve::Spline { closed, .. } = &mut c {
        *closed = shut;
    }
    Ok(c)
}
/// Degrees, control points row by row, their number per row and the knots of a spline surface.
pub type Net = (Basis, Basis, Vec<[f64; 4]>, usize);
pub fn net(file: &File, e: &Entity) -> Result<Net, String> {
    let known = e.part("B_SPLINE_SURFACE_WITH_KNOTS");
    let bezier = e.part("BEZIER_SURFACE");
    let (p, at, knots) = match (e.part("B_SPLINE_SURFACE"), known) {
        (Some(b), Some(k)) => (b, 0, Some((k, 0))),
        (Some(b), None) if bezier.is_some() => (b, 0, None),
        (None, Some(k)) => (k, 1, Some((k, 8))),
        _ => match bezier {
            Some(b) => (b, 1, None),
            None => return Err(format!("unsupported surface {}", e.name())),
        },
    };
    let rows = p.list(at + 2);
    let wide = rows.first().map_or(0, |r| r.list().len());
    if wide == 0 || rows.iter().any(|r| r.list().len() != wide) || rows.len() * wide > POLES {
        return Err("a spline surface has uneven rows".into());
    }
    let ids = rows.iter().flat_map(|r| r.list()).filter_map(Val::id);
    let points: Result<Vec<V>, String> = ids.map(|i| point(file, i)).collect();
    let points = points?;
    if points.len() != rows.len() * wide {
        return Err("a spline surface has uneven rows".into());
    }
    let (u, v) = (p.num(at)?, p.num(at + 1)?);
    let (u, v) = match knots {
        Some((k, i)) => (
            Basis::new(u, &k.nums(i), &k.nums(i + 2), rows.len())?,
            Basis::new(v, &k.nums(i + 1), &k.nums(i + 3), wide)?,
        ),
        None => (Basis::bezier(u, rows.len())?, Basis::bezier(v, wide)?),
    };
    let weights: Vec<f64> = e.part("RATIONAL_B_SPLINE_SURFACE").map_or(Vec::new(), |p| {
        p.list(0).iter().flat_map(|r| numbers(r.list())).collect()
    });
    Ok((u, v, poles(points, &weights)?, wide))
}
