//! Integer geometry. The unit is the nanometre.
pub mod ops;
pub mod units;
use serde::{Deserialize, Serialize};
use std::ops::{Add, Sub};

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Nm(pub i64);
impl Nm {
    pub fn mm(v: f64) -> Self {
        Nm((v * 1e6).round() as i64)
    }
    pub fn to_mm(self) -> f64 {
        self.0 as f64 / 1e6
    }
}
impl Add for Nm {
    type Output = Nm;
    fn add(self, o: Nm) -> Nm {
        Nm(self.0.saturating_add(o.0))
    }
}
impl Sub for Nm {
    type Output = Nm;
    fn sub(self, o: Nm) -> Nm {
        Nm(self.0.saturating_sub(o.0))
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct Pt {
    pub x: Nm,
    pub y: Nm,
}
impl Pt {
    pub const fn new(x: i64, y: i64) -> Self {
        Pt { x: Nm(x), y: Nm(y) }
    }
    pub fn mm(x: f64, y: f64) -> Self {
        Pt {
            x: Nm::mm(x),
            y: Nm::mm(y),
        }
    }
}
impl Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        Pt {
            x: self.x + o.x,
            y: self.y + o.y,
        }
    }
}
impl Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        Pt {
            x: self.x - o.x,
            y: self.y - o.y,
        }
    }
}

/// Thousandths of a degree. Positive is counterclockwise on screen; the y axis points DOWN.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Angle(pub i32);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Seg {
    Line { a: Pt, b: Pt },
    Arc { a: Pt, mid: Pt, b: Pt },
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Poly {
    pub outer: Vec<Pt>,
    pub holes: Vec<Vec<Pt>>,
}

/// Moves a local point to world space: mirror (x -> -x), then rotation, then translation. Multiples of 90 degrees stay exact integers.
pub fn place(p: Pt, at: Pt, rot: Angle, mirror: bool) -> Pt {
    let (x, y) = (if mirror { -p.x.0 } else { p.x.0 }, p.y.0);
    let (rx, ry) = match rot.0.rem_euclid(360_000) {
        0 => (x, y),
        90_000 => (y, -x),
        180_000 => (-x, -y),
        270_000 => (-y, x),
        r => {
            let (s, c) = (f64::from(r) / 1000.0).to_radians().sin_cos();
            let (fx, fy) = (x as f64, y as f64);
            (
                (fx * c + fy * s).round() as i64,
                (fy * c - fx * s).round() as i64,
            )
        }
    };
    at + Pt::new(rx, ry)
}
pub fn cross(a: Pt, b: Pt, c: Pt) -> i128 {
    let d = |p: Pt, q: Pt| {
        (
            i128::from(q.x.0) - i128::from(p.x.0),
            i128::from(q.y.0) - i128::from(p.y.0),
        )
    };
    let ((ux, uy), (vx, vy)) = (d(a, b), d(a, c));
    ux * vy - uy * vx
}
/// Is p on segment ab and different from its ends? Exact integer test.
pub fn strictly_inside(p: Pt, a: Pt, b: Pt) -> bool {
    p != a
        && p != b
        && cross(a, b, p) == 0
        && p.x >= a.x.min(b.x)
        && p.x <= a.x.max(b.x)
        && p.y >= a.y.min(b.y)
        && p.y <= a.y.max(b.y)
}
pub fn segments_touch(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let s = |v: i128| v.signum();
    let (o1, o2, o3, o4) = (
        s(cross(a, b, c)),
        s(cross(a, b, d)),
        s(cross(c, d, a)),
        s(cross(c, d, b)),
    );
    (o1 * o2 < 0 && o3 * o4 < 0)
        || [a, b].contains(&c)
        || [a, b].contains(&d)
        || strictly_inside(c, a, b)
        || strictly_inside(d, a, b)
        || strictly_inside(a, c, d)
        || strictly_inside(b, c, d)
}
pub fn dist(a: Pt, b: Pt) -> f64 {
    ((a.x.0 - b.x.0) as f64).hypot((a.y.0 - b.y.0) as f64)
}
pub fn dist_pt_seg(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64);
    let (px, py) = ((p.x.0 - a.x.0) as f64, (p.y.0 - a.y.0) as f64);
    let l = dx * dx + dy * dy;
    let t = if l == 0.0 {
        0.0
    } else {
        ((px * dx + py * dy) / l).clamp(0.0, 1.0)
    };
    (px - t * dx).hypot(py - t * dy)
}
pub fn dist_seg_seg(a: Pt, b: Pt, c: Pt, d: Pt) -> f64 {
    if segments_touch(a, b, c, d) {
        return 0.0;
    }
    dist_pt_seg(a, c, d)
        .min(dist_pt_seg(b, c, d))
        .min(dist_pt_seg(c, a, b))
        .min(dist_pt_seg(d, a, b))
}
pub fn in_ring(p: Pt, ring: &[Pt]) -> bool {
    let mut inside = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if p == a || strictly_inside(p, a, b) {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) && ((cross(a, b, p) > 0) == (b.y > a.y)) {
            inside = !inside;
        }
    }
    inside
}
