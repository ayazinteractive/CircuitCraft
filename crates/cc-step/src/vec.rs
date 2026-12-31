//! Vectors and coordinate systems.
pub type V = [f64; 3];

pub fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn mul(a: V, k: f64) -> V {
    a.map(|v| v * k)
}
pub fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn len(a: V) -> f64 {
    dot(a, a).sqrt()
}
pub fn dist(a: V, b: V) -> f64 {
    len(sub(a, b))
}
pub fn unit(a: V) -> Option<V> {
    let l = len(a);
    (l > 1e-300 && l.is_finite()).then(|| mul(a, 1.0 / l))
}
/// Distance from `p` to the segment `a`-`b`.
pub fn off_chord(p: V, a: V, b: V) -> f64 {
    let d = sub(b, a);
    let l = dot(d, d);
    let t = if l > 0.0 { dot(sub(p, a), d) / l } else { 0.0 };
    dist(p, add(a, mul(d, t.clamp(0.0, 1.0))))
}

/// A right-handed orthonormal system; also the rigid motion that moves the world axes onto it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub o: V,
    pub x: V,
    pub y: V,
    pub z: V,
}
impl Frame {
    pub const WORLD: Frame = Frame {
        o: [0.0; 3],
        x: [1.0, 0.0, 0.0],
        y: [0.0, 1.0, 0.0],
        z: [0.0, 0.0, 1.0],
    };
    /// `x` is only a hint, as in STEP: its part along `z` is removed.
    pub fn new(o: V, z: V, x: Option<V>) -> Frame {
        let z = unit(z).unwrap_or(Frame::WORLD.z);
        let flat = |x: V| {
            let x = unit(x)?;
            let f = sub(x, mul(z, dot(x, z)));
            (len(f) > 1e-9).then(|| unit(f)).flatten()
        };
        let x = x
            .and_then(flat)
            .or_else(|| flat(Frame::WORLD.x))
            .or_else(|| flat(Frame::WORLD.y))
            .unwrap_or(Frame::WORLD.x);
        let y = cross(z, x);
        Frame { o, x, y, z }
    }
    pub fn dir(&self, v: V) -> V {
        add(add(mul(self.x, v[0]), mul(self.y, v[1])), mul(self.z, v[2]))
    }
    pub fn out(&self, v: V) -> V {
        add(self.o, self.dir(v))
    }
    /// World to local.
    pub fn local(&self, p: V) -> V {
        let d = sub(p, self.o);
        [dot(d, self.x), dot(d, self.y), dot(d, self.z)]
    }
    pub fn inverse(&self) -> Frame {
        let t = |k: usize| [self.x[k], self.y[k], self.z[k]];
        Frame {
            o: self.local([0.0; 3]),
            x: t(0),
            y: t(1),
            z: t(2),
        }
    }
    /// First `other`, then `self`.
    pub fn then(&self, other: &Frame) -> Frame {
        Frame {
            o: self.out(other.o),
            x: self.dir(other.x),
            y: self.dir(other.y),
            z: self.dir(other.z),
        }
    }
}
