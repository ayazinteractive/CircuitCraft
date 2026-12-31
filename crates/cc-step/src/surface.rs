//! Surfaces: evaluation and the parameters of a point. The normal is always du × dv.
use crate::curve::{Basis, Curve, frame, nearest, net, point, project, samples, size, wrap};
use crate::part21::File;
use crate::vec::*;
use std::f64::consts::{FRAC_PI_2, TAU};

pub type Uv = [f64; 2];

pub enum Surface {
    Plane(Frame),
    /// Radius at the origin and its growth along z; a cylinder has no growth.
    Cone {
        f: Frame,
        r: f64,
        grow: f64,
    },
    Sphere {
        f: Frame,
        r: f64,
    },
    Torus {
        f: Frame,
        major: f64,
        r: f64,
    },
    Spline(Box<Spline>),
    /// A curve turned around z of the frame; u is the angle. If the curve lies in a plane with the axis,
    /// `side` is the direction away from the axis there.
    Revolution {
        f: Frame,
        curve: Curve,
        samples: Vec<(f64, V)>,
        side: Option<V>,
    },
    /// A curve moved along `d`; u belongs to the curve.
    Extrusion {
        curve: Curve,
        d: V,
        samples: Vec<(f64, V)>,
    },
}
pub struct Spline {
    u: Basis,
    v: Basis,
    poles: Vec<[f64; 4]>,
    wide: usize,
    closed: [bool; 2],
    samples: Vec<(Uv, V)>,
    /// Edges that shrink to a point: the direction that stays free, and the parameter of the other one.
    tips: Vec<(usize, f64, V)>,
}
impl Spline {
    fn both(&self, [u, v]: Uv) -> (V, V, V) {
        let (i, nu, du) = self.u.weights(u);
        let (j, nv, dv) = self.v.weights(v);
        let mut s = [[0.0; 4]; 3];
        for a in 0..=self.u.degree {
            let row = &self.poles[(i + a) * self.wide + j..][..=self.v.degree];
            for (b, q) in row.iter().enumerate() {
                let w = [nu[a] * nv[b], du[a] * nv[b], nu[a] * dv[b]];
                for (s, w) in s.iter_mut().zip(w) {
                    for k in 0..4 {
                        s[k] += w * q[k];
                    }
                }
            }
        }
        let (p, u) = project(s[0], s[1]);
        (p, u, project(s[0], s[2]).1)
    }
    fn range(&self) -> [(f64, f64); 2] {
        [self.u.range(), self.v.range()]
    }
    fn period(&self) -> [Option<f64>; 2] {
        let r = self.range();
        [0, 1].map(|k| self.closed[k].then_some(r[k].1 - r[k].0))
    }
    fn wrap(&self, uv: Uv) -> Uv {
        let (r, p) = (self.range(), self.period());
        [0, 1].map(|k| wrap(uv[k], r[k], p[k]))
    }
    fn prepare(&mut self) {
        let fine = |b: &Basis| {
            let k = b.spans();
            let n = (b.degree + 1).max(8_usize.div_ceil(k.len()));
            let inner = k.windows(2).flat_map(|w| {
                let (a, d) = (w[0], w[1] - w[0]);
                (0..n).map(move |i| a + d * i as f64 / n as f64)
            });
            inner.chain([k[k.len() - 1]]).collect::<Vec<f64>>()
        };
        let (us, vs) = (fine(&self.u), fine(&self.v));
        // A coarser grid on huge surfaces: the search starts further away, but stays affordable.
        let skip = (us.len() * vs.len()).div_ceil(20_000);
        for u in us.iter().step_by(skip) {
            for v in &vs {
                self.samples.push(([*u, *v], self.both([*u, *v]).0));
            }
        }
        let [ur, vr] = self.range();
        let apart = |a: Uv, b: Uv| dist(self.both(a).0, self.both(b).0);
        let most =
            |f: &dyn Fn(f64) -> f64| (0..=8).map(|i| f(f64::from(i) / 8.0)).fold(0.0, f64::max);
        let mix = |r: (f64, f64), k: f64| r.0 + (r.1 - r.0) * k;
        let closed = [
            most(&|k| apart([ur.0, mix(vr, k)], [ur.1, mix(vr, k)])) < 1e-5,
            most(&|k| apart([mix(ur, k), vr.0], [mix(ur, k), vr.1])) < 1e-5,
        ];
        let mut tips = Vec::new();
        for v in [vr.0, vr.1] {
            if most(&|k| apart([ur.0, v], [mix(ur, k), v])) < 1e-6 {
                tips.push((0, v, self.both([ur.0, v]).0));
            }
        }
        for u in [ur.0, ur.1] {
            if most(&|k| apart([u, vr.0], [u, mix(vr, k)])) < 1e-6 {
                tips.push((1, u, self.both([u, vr.0]).0));
            }
        }
        (self.closed, self.tips) = (closed, tips);
    }
    fn param(&self, p: V, hint: Option<Uv>) -> Uv {
        let near = hint.map(|h| self.newton(p, h));
        if let Some(n) = near.filter(|n| n.1 < 1e-3) {
            return n.0;
        }
        let mut best = near.unwrap_or(([0.0; 2], f64::MAX));
        // The nearest samples may lie on another part of a folded surface.
        let mut order: Vec<(f64, Uv)> = self.samples.iter().map(|s| (dist(s.1, p), s.0)).collect();
        let n = order.len().min(4);
        if order.len() > n {
            order.select_nth_unstable_by(n, |a, b| a.0.total_cmp(&b.0));
        }
        order[..n].sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, uv) in &order[..n] {
            let q = self.newton(p, *uv);
            if q.1 < best.1 {
                best = q;
            }
            if best.1 < 1e-6 {
                break;
            }
        }
        best.0
    }
    fn newton(&self, p: V, start: Uv) -> (Uv, f64) {
        let mut uv = self.wrap(start);
        let mut best = (uv, f64::MAX);
        for _ in 0..20 {
            let (s, du, dv) = self.both(uv);
            let r = sub(p, s);
            let l = len(r);
            if l < best.1 {
                best = (uv, l);
            }
            let (a, b, c) = (dot(du, du), dot(du, dv), dot(dv, dv));
            let (e, f) = (dot(r, du), dot(r, dv));
            let det = a * c - b * b;
            let step = if det > 1e-12 * a * c {
                [(e * c - f * b) / det, (f * a - e * b) / det]
            } else {
                [
                    if a > 0.0 { e / a } else { 0.0 },
                    if c > 0.0 { f / c } else { 0.0 },
                ]
            };
            let next = self.wrap([uv[0] + step[0], uv[1] + step[1]]);
            let moved = [0, 1].map(|k| (next[k] - uv[k]).abs() / (1e-300 + 1.0 + uv[k].abs()));
            uv = next;
            if l < 1e-10 || moved[0].max(moved[1]) < 1e-13 {
                break;
            }
        }
        best
    }
}

/// Distance from the axis, and height. With a side the distance is negative behind the axis, so that a curve
/// that crosses it has no kink.
fn meridian(f: &Frame, side: Option<V>, p: V) -> V {
    let q = f.local(p);
    let r = side.map_or(q[0].hypot(q[1]), |s| q[0] * s[0] + q[1] * s[1]);
    [r, q[2], 0.0]
}
fn flat(d: V, p: V) -> V {
    sub(p, mul(d, dot(p, d) / dot(d, d)))
}

impl Surface {
    /// The surface, and whether its normal is opposite to the one the file means.
    /// `angle`: radians per angle unit of the file.
    pub fn read(file: &File, id: u32, angle: f64) -> Result<(Surface, bool), String> {
        let e = file.get(id)?;
        let p = e.first();
        let s = match p.name {
            _ if e.0.len() > 1 => Surface::spline(net(file, &e)?),
            "PLANE" => Surface::Plane(frame(file, p.id(1)?)?),
            "CYLINDRICAL_SURFACE" => Surface::Cone {
                f: frame(file, p.id(1)?)?,
                r: size(p, 2)?,
                grow: 0.0,
            },
            "CONICAL_SURFACE" => {
                let grow = (p.num(3)? * angle).tan();
                if !(-1e6..1e6).contains(&grow) || p.num(2)? < 0.0 {
                    return Err("CONICAL_SURFACE with a wrong angle or radius".into());
                }
                Surface::Cone {
                    f: frame(file, p.id(1)?)?,
                    r: p.num(2)?,
                    grow,
                }
            }
            "SPHERICAL_SURFACE" => Surface::Sphere {
                f: frame(file, p.id(1)?)?,
                r: size(p, 2)?,
            },
            "TOROIDAL_SURFACE" | "DEGENERATE_TOROIDAL_SURFACE" => Surface::Torus {
                f: frame(file, p.id(1)?)?,
                major: size(p, 2)?,
                r: size(p, 3)?,
            },
            "SURFACE_OF_REVOLUTION" => {
                return Surface::turned(Curve::read(file, p.id(1)?)?, frame(file, p.id(2)?)?);
            }
            "SURFACE_OF_LINEAR_EXTRUSION" => {
                let curve = Curve::read(file, p.id(1)?)?;
                let v = file.get(p.id(2)?)?;
                let d =
                    unit(point(file, v.first().id(1)?)?).ok_or("an extrusion without direction")?;
                match curve {
                    Curve::Line { o, d: x } => Surface::Plane(Frame::new(o, cross(x, d), Some(x))),
                    curve if curve.spans().is_none() => {
                        return Err("SURFACE_OF_LINEAR_EXTRUSION of an open conic".into());
                    }
                    curve => {
                        let samples = samples(&curve, &|p| flat(d, p));
                        Surface::Extrusion { curve, d, samples }
                    }
                }
            }
            _ => Surface::spline(net(file, &e)?),
        };
        Ok((s, false))
    }
    fn spline((u, v, poles, wide): crate::curve::Net) -> Surface {
        let mut s = Spline {
            u,
            v,
            poles,
            wide,
            closed: [false; 2],
            samples: Vec::new(),
            tips: Vec::new(),
        };
        s.prepare();
        Surface::Spline(Box::new(s))
    }
    fn turned(curve: Curve, f: Frame) -> Result<(Surface, bool), String> {
        if let Curve::Line { o, d } = curve {
            let (a, b) = (f.local(o), f.local(add(o, d)));
            // The point of the line nearest to the axis gives its radius at any height.
            let radius = |p: V| p[0].hypot(p[1]);
            let skew = (a[0] * b[1] - a[1] * b[0]).abs();
            if skew > 1e-9 * (1.0 + radius(a)) * (1.0 + radius(b)) {
                return Err("SURFACE_OF_REVOLUTION of a skew line".into());
            }
            let along = if radius(a) > radius(b) { a } else { b };
            let r = radius(along).max(1e-300);
            let side = |p: V| (p[0] * along[0] + p[1] * along[1]) / r;
            let (dr, dz) = (side(b) - side(a), b[2] - a[2]);
            if dz.abs() < 1e-9 * dr.abs() {
                let o = f.out([0.0, 0.0, a[2]]);
                // u × v points down when the line leads away from the axis.
                return Ok((Surface::Plane(Frame { o, ..f }), dr > 0.0));
            }
            // Measured at the height of the line's own point, where the radius is positive.
            let o = f.out([0.0, 0.0, a[2]]);
            let cone = Surface::Cone {
                f: Frame { o, ..f },
                r: side(a).max(0.0),
                grow: dr / dz,
            };
            return Ok((cone, dz < 0.0));
        }
        if curve.spans().is_none() {
            return Err("SURFACE_OF_REVOLUTION of an open conic".into());
        }
        let points = samples(&curve, &|p| f.local(p));
        let far = |p: &V| p[0].hypot(p[1]);
        let out = points
            .iter()
            .map(|p| p.1)
            .max_by(|a, b| far(a).total_cmp(&far(b)));
        let side = out.and_then(|p| unit([p[0], p[1], 0.0]));
        let flat = |s: &V| {
            points
                .iter()
                .all(|(_, p)| (p[0] * s[1] - p[1] * s[0]).abs() < 1e-6)
        };
        let side = side.filter(flat);
        let samples = samples(&curve, &|p| meridian(&f, side, p));
        Ok((
            Surface::Revolution {
                f,
                curve,
                samples,
                side,
            },
            false,
        ))
    }
    pub fn flat(&self) -> bool {
        matches!(self, Surface::Plane(_))
    }
    /// Straight along v, so a line in v needs no points between its ends.
    pub fn ruled(&self) -> bool {
        matches!(
            self,
            Surface::Plane(_) | Surface::Cone { .. } | Surface::Extrusion { .. }
        )
    }
    pub fn period(&self) -> [Option<f64>; 2] {
        match self {
            Surface::Plane(_) => [None; 2],
            Surface::Cone { .. } | Surface::Sphere { .. } => [Some(TAU), None],
            Surface::Torus { .. } => [Some(TAU); 2],
            Surface::Spline(s) => s.period(),
            Surface::Revolution { curve, .. } => [Some(TAU), curve.period()],
            Surface::Extrusion { curve, .. } => [curve.period(), None],
        }
    }
    pub fn at(&self, uv: Uv) -> V {
        let [u, v] = uv;
        let (s, c) = u.sin_cos();
        match self {
            Surface::Plane(f) => f.out([u, v, 0.0]),
            Surface::Cone { f, r, grow } => {
                let r = r + grow * v;
                f.out([r * c, r * s, v])
            }
            Surface::Sphere { f, r } => {
                let (sv, cv) = v.sin_cos();
                f.out([r * cv * c, r * cv * s, r * sv])
            }
            Surface::Torus { f, major, r } => {
                let (sv, cv) = v.sin_cos();
                let q = major + r * cv;
                f.out([q * c, q * s, r * sv])
            }
            Surface::Spline(s) => s.both(s.wrap(uv)).0,
            Surface::Revolution { f, curve, .. } => {
                let q = f.local(curve.at(v));
                f.out([q[0] * c - q[1] * s, q[0] * s + q[1] * c, q[2]])
            }
            Surface::Extrusion { curve, d, .. } => add(curve.at(u), mul(*d, v)),
        }
    }
    /// The direction of the surface, up to its sign; at a tip the one right beside it, and zero if there is none.
    /// `scale`: lengths on the surface per parameter.
    pub fn normal(&self, uv: Uv, scale: Uv) -> [f32; 3] {
        const STEP: f64 = 1e-4;
        let at = |[u, v]: Uv| {
            let along = |k: usize| {
                let mut ends = [[u, v]; 2];
                ends[0][k] -= STEP / scale[k];
                ends[1][k] += STEP / scale[k];
                sub(self.at(ends[1]), self.at(ends[0]))
            };
            let n = cross(along(0), along(1));
            // Much shorter than the usual step in one direction is a tip.
            unit(n).filter(|_| len(n) > 1e-3 * STEP * STEP)
        };
        let beside = [[0.0, 0.0], [0.0, 1.0], [0.0, -1.0], [1.0, 0.0], [-1.0, 0.0]];
        let near = |d: Uv| at([0, 1].map(|k| uv[k] + d[k] * 100.0 * STEP / scale[k]));
        let n = beside.into_iter().find_map(near).unwrap_or_default();
        n.map(|v| v as f32)
    }
    /// Where a whole line of parameters is one point: the direction that is free there, and the
    /// parameter of the other direction.
    pub fn tip(&self, p: V) -> Option<(usize, f64)> {
        match self {
            Surface::Cone { f, r, grow } if *grow != 0.0 => {
                let q = f.local(p);
                (q[0].hypot(q[1]) < 1e-6).then(|| (0, -r / grow))
            }
            Surface::Sphere { f, r } => {
                let q = f.local(p);
                (q[0].hypot(q[1]) < 1e-6 * (1.0 + r)).then(|| (0, FRAC_PI_2.copysign(q[2])))
            }
            Surface::Torus { f, major, r } if r >= major => {
                let q = f.local(p);
                let v = (-major / r).acos();
                (q[0].hypot(q[1]) < 1e-6).then(|| (0, v.copysign(q[2])))
            }
            Surface::Spline(s) => {
                let t = s.tips.iter().find(|t| dist(t.2, p) < 1e-5)?;
                Some((t.0, t.1))
            }
            Surface::Revolution { f, .. } => {
                let m = meridian(f, None, p);
                (m[0] < 1e-6).then(|| (0, self.param(p, None)[1]))
            }
            _ => None,
        }
    }
    /// The tip a loop around u closes over when nothing else bounds the face there.
    pub fn end(&self, up: bool, from: Uv) -> Option<(f64, V)> {
        let v = match self {
            Surface::Cone { r, grow, .. } if *grow != 0.0 => {
                Some(-r / grow).filter(|v| (*v > from[1]) == up)?
            }
            Surface::Sphere { .. } => FRAC_PI_2.copysign(if up { 1.0 } else { -1.0 }),
            Surface::Torus { major, r, .. } if r >= major => {
                (-major / r).acos().copysign(if up { 1.0 } else { -1.0 })
            }
            Surface::Spline(s) => {
                let mut tips = s.tips.iter().filter(|t| t.0 == 0);
                tips.find(|t| (t.1 > from[1]) == up)?.1
            }
            Surface::Revolution { f, curve, .. } => {
                let k = curve.spans()?;
                let v = if up { k[k.len() - 1] } else { k[0] };
                Some(v).filter(|v| meridian(f, None, curve.at(*v))[0] < 1e-6)?
            }
            _ => return None,
        };
        Some((v, self.at([from[0], v])))
    }
    /// The parameters of a point near the surface. `hint` is the previous point of the same loop.
    pub fn param(&self, p: V, hint: Option<Uv>) -> Uv {
        match self {
            Surface::Plane(f) => {
                let q = f.local(p);
                [q[0], q[1]]
            }
            Surface::Cone { f, r, grow } => {
                let q = f.local(p);
                // Past the tip the radius is negative.
                let k = if r + grow * q[2] < 0.0 { -1.0 } else { 1.0 };
                [(q[1] * k).atan2(q[0] * k), q[2]]
            }
            Surface::Sphere { f, .. } => {
                let q = f.local(p);
                [q[1].atan2(q[0]), q[2].atan2(q[0].hypot(q[1]))]
            }
            Surface::Torus { f, major, .. } => {
                let q = f.local(p);
                [q[1].atan2(q[0]), q[2].atan2(q[0].hypot(q[1]) - major)]
            }
            Surface::Spline(s) => s.param(p, hint),
            Surface::Revolution {
                f,
                curve,
                samples,
                side,
            } => {
                let map = |p: V| meridian(f, *side, p);
                let [r, z, _] = meridian(f, None, p);
                let find = |r: f64| nearest(curve, &map, samples, [r, z, 0.0], hint.map(|h| h[1]));
                let (a, b) = (find(r), side.map(|_| find(-r)));
                let v = b.filter(|b| b.1 < a.1).unwrap_or(a).0;
                let (q, c) = (f.local(p), f.local(curve.at(v)));
                [q[1].atan2(q[0]) - c[1].atan2(c[0]), v]
            }
            Surface::Extrusion { curve, d, samples } => {
                let map = |p: V| flat(*d, p);
                let u = nearest(curve, &map, samples, map(p), hint.map(|h| h[0])).0;
                [u, dot(sub(p, curve.at(u)), *d)]
            }
        }
    }
}
