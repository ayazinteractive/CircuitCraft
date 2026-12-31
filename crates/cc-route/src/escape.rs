//! Ways out of ball grids: which layer each ring of balls leaves on, and a routing grid that meets the places
//! between the balls. The search itself then makes the dog bones.
use super::*;

/// A ball grid in nodes of the routing grid, and the layer for a net that comes from inside.
pub(super) struct Way {
    lo: (i64, i64),
    hi: (i64, i64),
    layer: usize,
}
impl Way {
    pub fn wrong(&self, x: i64, y: i64, layer: usize) -> bool {
        layer != self.layer
            && (self.lo.0..=self.hi.0).contains(&x)
            && (self.lo.1..=self.hi.1).contains(&y)
    }
}
struct Balls {
    pitch: i64,
    /// Rings from the edge inwards, per pad of the footprint.
    ring: Vec<usize>,
    /// Balls per side.
    side: (i64, i64),
}
/// Surface pads in rows and columns of one pitch, at least 6 x 6.
fn balls(f: &Placed) -> Option<Balls> {
    let pads = &f.footprint.pads;
    if pads.len() < 32 || pads.iter().any(|p| p.drill.is_some()) {
        return None;
    }
    let line = |of: fn(&Pad) -> i64| -> Option<(i64, i64, i64)> {
        let all: BTreeSet<i64> = pads.iter().map(of).collect();
        let (first, last) = (*all.first()?, *all.last()?);
        let steps = all.iter().zip(all.iter().skip(1)).map(|(a, b)| b - a);
        Some((first, last, steps.min()?))
    };
    let (x, y) = (line(|p| p.at.x.0)?, line(|p| p.at.y.0)?);
    let pitch = x.2;
    let even = |p: &Pad| (p.at.x.0 - x.0) % pitch == 0 && (p.at.y.0 - y.0) % pitch == 0;
    let side = ((x.1 - x.0) / pitch + 1, (y.1 - y.0) / pitch + 1);
    if y.2 != pitch || side.0.min(side.1) < 6 || !pads.iter().all(even) {
        return None;
    }
    let ring = |p: &Pad| {
        let (i, j) = ((p.at.x.0 - x.0) / pitch, (p.at.y.0 - y.0) / pitch);
        i.min(side.0 - 1 - i).min(j).min(side.1 - 1 - j) as usize
    };
    Some(Balls {
        pitch,
        ring: pads.iter().map(ring).collect(),
        side,
    })
}
/// A cell that puts nodes in the middle between the balls, when the usual one does not.
pub(super) fn cell(b: &Board) -> Option<i64> {
    let half = b.footprints.values().filter_map(balls).map(|b| b.pitch / 2);
    let half = half.filter(|h| h % CELLS[0] != 0).min()?;
    (1..=20)
        .filter(|k| half % k == 0)
        .map(|k| half / k)
        .find(|c| (60_000..=CELLS[1]).contains(c))
}
/// The layer for each net out of the grids that have more signals than the first layer lets out.
pub(super) fn ways(
    p: &Project,
    g: &Grid,
    drc: &Drc,
    poured: &[Fill],
) -> BTreeMap<NetName, Vec<Way>> {
    let mut out: BTreeMap<NetName, Vec<Way>> = BTreeMap::new();
    for f in p.board.iter().flat_map(|b| b.footprints.values()) {
        let Some(b) = balls(f) else { continue };
        let signal = |n: &&NetName| !poured.iter().any(|f| f.net == **n);
        let of = |p: &Pad| f.nets.get(&p.number).filter(signal);
        let pads = f.footprint.pads.iter().zip(&b.ring);
        let mut count: BTreeMap<&NetName, (usize, usize)> = BTreeMap::new();
        for (n, r) in pads.filter_map(|(p, r)| Some((of(p)?, *r))) {
            let e = count.entry(n).or_insert((0, r));
            *e = (e.0 + 1, e.1.min(r));
        }
        let Some(pad) = f.footprint.pads.first() else {
            continue;
        };
        let l = drc.limits_for(count.keys().next().copied(), F_CU, f.at);
        let clear = l.clearance.unwrap_or_default().0;
        let room = b.pitch - pad.size.x.0.max(pad.size.y.0) - clear;
        let between = (room / (neck(&l).0 + clear)).max(0);
        let outer = 2 * (b.side.0 + b.side.1) - 4;
        if between == 0 || count.len() as i64 <= outer * (1 + between) {
            continue;
        }
        // Its own side first, then the other one, then inner layers without a plane.
        let last = g.cu.len() - 1;
        let mut layers = if f.back { vec![last, 0] } else { vec![0, last] };
        layers.dedup();
        layers.extend((1..last).filter(|l| !poured.iter().any(|f| f.layer == *l)));
        let at = f.footprint.pads.iter();
        let at: Vec<Pt> = at.map(|q| place(q.at, f.at, f.rot, f.back)).collect();
        let xs = || at.iter().map(|p| (p.x - g.min.x).0 / g.cell);
        let ys = || at.iter().map(|p| (p.y - g.min.y).0 / g.cell);
        let (Some(x0), Some(x1), Some(y0), Some(y1)) =
            (xs().min(), xs().max(), ys().min(), ys().max())
        else {
            continue;
        };
        for (n, (_, ring)) in count {
            if let Some(layer) = layers.get(ring / (1 + between as usize)) {
                out.entry(n.clone()).or_default().push(Way {
                    lo: (x0, y0),
                    hi: (x1, y1),
                    layer: *layer,
                });
            }
        }
    }
    out
}
