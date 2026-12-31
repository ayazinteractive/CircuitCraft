//! Signal and power integrity of a board: DC drop solved by ngspice, and estimates from published formulas.
pub mod drop;
mod mesh;
pub mod signal;
#[cfg(test)]
mod tests;
use cc_drc::TEARDROP;
use cc_geom::place;
use cc_model::*;

/// Free space, in mm per ps.
pub(crate) const LIGHT: f64 = 0.299_792_458;

/// Does a zone wait for its copper? Without it every result would be wrong.
pub fn stale(b: &Board) -> bool {
    let mut zones = b.zones.values();
    zones.any(|z| !z.keepout && z.filled_at.is_none())
}
/// Copper layers from top to bottom, with the height of the middle of each in nm from the top one.
pub(crate) fn stack(b: &Board) -> Vec<(LayerId, Nm, f64)> {
    let (mut out, mut z) = (Vec::new(), 0.0);
    for l in &b.layers {
        let t = l.thickness.0.max(0) as f64;
        match l.kind {
            LayerKind::Copper => {
                out.push((l.id, l.thickness, z + t / 2.0));
                z += t;
            }
            LayerKind::Dielectric => z += t,
            _ => {}
        }
    }
    out
}
pub(crate) fn is_pour(z: &Zone) -> bool {
    !z.keepout && z.priority < TEARDROP
}

/// The copper of a pad where it lies on the board.
pub(crate) struct PadCopper<'a> {
    pub footprint: FootprintId,
    pub number: &'a str,
    pub net: &'a NetName,
    pub at: Pt,
    pub ring: Vec<Pt>,
    /// `None`: a plated hole, which joins all layers.
    pub layers: Option<Vec<LayerId>>,
}
impl PadCopper<'_> {
    pub fn on(&self, l: LayerId) -> bool {
        self.layers.as_ref().is_none_or(|v| v.contains(&l))
    }
}
pub(crate) fn pads(b: &Board) -> impl Iterator<Item = PadCopper<'_>> {
    b.footprints.iter().flat_map(|(id, f)| {
        let pads = f.footprint.pads.iter().filter(|p| !cc_drc::bare_hole(p));
        pads.filter_map(move |p| {
            let world = |q| place(place(q, p.at, p.rot, false), f.at, f.rot, f.back);
            let side = |l: &LayerId| match *l {
                F_CU if f.back => B_CU,
                B_CU if f.back => F_CU,
                l => l,
            };
            let plated = p.drill.as_ref().is_some_and(|d| d.plated);
            Some(PadCopper {
                footprint: *id,
                number: &p.number,
                net: f.nets.get(&p.number)?,
                at: world(Pt::default()),
                ring: cc_fab::common::outline(p).into_iter().map(world).collect(),
                layers: (!plated).then(|| p.layers.iter().map(side).collect()),
            })
        })
    })
}

/// Tells whether a point is on copper: the edges of the polygons sorted into strips.
pub(crate) struct Covered {
    from: i64,
    strips: Vec<Vec<(Pt, Pt)>>,
}
const STRIP: i64 = 250_000;
impl Covered {
    pub fn new<'a>(polys: impl Iterator<Item = &'a Poly>) -> Self {
        let rings = polys.flat_map(|p| std::iter::once(&p.outer).chain(&p.holes));
        let edges: Vec<(Pt, Pt)> = rings
            .flat_map(|r| r.iter().copied().zip(r.iter().copied().cycle().skip(1)))
            .filter(|e| e.0.y != e.1.y)
            .collect();
        let ys = || edges.iter().flat_map(|e| [e.0.y.0, e.1.y.0]);
        let (from, to) = (ys().min().unwrap_or(0), ys().max().unwrap_or(0));
        let mut strips = vec![Vec::new(); ((to - from) / STRIP + 1) as usize];
        for e in edges {
            let (a, b) = (e.0.y.min(e.1.y).0 - from, e.0.y.max(e.1.y).0 - from);
            for s in &mut strips[(a / STRIP) as usize..=(b / STRIP) as usize] {
                s.push(e);
            }
        }
        Covered { from, strips }
    }
    fn strip(&self, y: Nm) -> &[(Pt, Pt)] {
        let strip = (y.0 - self.from).div_euclid(STRIP);
        let strip = usize::try_from(strip).ok().and_then(|i| self.strips.get(i));
        strip.map_or(&[], Vec::as_slice)
    }
    pub fn contains(&self, p: Pt) -> bool {
        let right = |&&(a, b): &&(Pt, Pt)| {
            (a.y > p.y) != (b.y > p.y) && (cc_geom::cross(a, b, p) > 0) == (b.y > a.y)
        };
        self.strip(p.y).iter().filter(right).count() % 2 == 1
    }
    /// How far the copper goes to the left and to the right of a point on it.
    pub fn reach(&self, p: Pt) -> (f64, f64) {
        let crossed = self
            .strip(p.y)
            .iter()
            .filter(|(a, b)| (a.y > p.y) != (b.y > p.y));
        crossed.fold((f64::INFINITY, f64::INFINITY), |m, (a, b)| {
            let t = (p.y.0 - a.y.0) as f64 / (b.y.0 - a.y.0) as f64;
            let x = (a.x.0 - p.x.0) as f64 + (b.x.0 - a.x.0) as f64 * t;
            if x < 0.0 {
                (m.0.min(-x), m.1)
            } else {
                (m.0, m.1.min(x))
            }
        })
    }
}
/// The point at a distance along a path.
pub(crate) fn along(path: &[Pt], mut s: f64) -> Pt {
    for w in path.windows(2) {
        let l = cc_geom::dist(w[0], w[1]);
        if s <= l && l > 0.0 {
            return toward(w[0], w[1], s / l);
        }
        s -= l;
    }
    path.last().copied().unwrap_or_default()
}
pub(crate) fn toward(a: Pt, b: Pt, t: f64) -> Pt {
    let f = |a: Nm, b: Nm| ((b.0 - a.0) as f64 * t).round() as i64;
    a + Pt::new(f(a.x, b.x), f(a.y, b.y))
}
