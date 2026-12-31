//! Teardrops: copper that widens a track where it meets a pad or via.
//!
//! The model has no item for them, so each one is a zone with a reserved priority. A teardrop is only copper while
//! its joint is still there and nothing else came too close: `cc-pour` fills it when `Drc::teardrop_fits` says so.
use super::*;

/// Zones from this priority up are teardrops.
pub const TEARDROP: u32 = 1_000_000;
/// Rounding may differ between platforms.
const SAME: f64 = 10.0;

/// A pad or via that tracks run into.
struct Joint {
    shape: Shape,
    /// Its smaller side.
    size: f64,
}
impl Joint {
    fn contains(&self, p: Pt) -> bool {
        self.shape.seg_dist(p, p) <= self.shape.r
            || (self.shape.closed && in_ring(p, &self.shape.pts))
    }
}
fn joints(b: &Board, net: &NetName, layer: LayerId) -> Vec<Joint> {
    let mut out = Vec::new();
    for v in b.vias.values().filter(|v| v.net.as_ref() == Some(net)) {
        out.push(Joint {
            shape: via_shape(v),
            size: v.size.0 as f64,
        });
    }
    for f in b.footprints.values() {
        for p in &f.footprint.pads {
            // shortcut: pads of free shape get none; find their width at the joint when someone needs it.
            if f.nets.get(&p.number) == Some(net)
                && !bare_hole(p)
                && !matches!(p.shape, PadShape::Polygon(_))
            {
                out.push(Joint {
                    shape: pad_shape(f, p),
                    size: p.size.x.min(p.size.y).0 as f64,
                });
            }
        }
    }
    out.retain(|j| j.shape.mask & bit(layer) != 0);
    out
}
/// The outline for a track that starts (`path[0]`) in the joint; the two middle points lie on the track.
fn outline(path: &[Pt], width: Nm, j: &Joint) -> Option<Vec<Pt>> {
    let (half, r) = (width.0 as f64 / 2.0, j.size / 2.0);
    if half >= 0.8 * r || !j.contains(*path.first()?) {
        return None;
    }
    let i = path.iter().position(|p| !j.contains(*p))?;
    let (mut a, mut b) = (0.0, 1.0);
    for _ in 0..40 {
        let m = (a + b) / 2.0;
        if j.contains(area::along(path[i - 1], path[i], m)) {
            a = m;
        } else {
            b = m;
        }
    }
    let exit = area::along(path[i - 1], path[i], b);
    // The tip lies half a pad further on, or at the end of the track.
    let (mut left, mut tip) = (r, exit);
    for &p in &path[i..] {
        let d = dist(tip, p);
        if d >= left {
            tip = area::along(tip, p, left / d);
            left = 0.0;
            break;
        }
        (left, tip) = (left - d, p);
    }
    let len = dist(exit, tip);
    if r - left < half || len < 1.0 {
        return None;
    }
    let dir = (
        (tip.x - exit.x).0 as f64 / len,
        (tip.y - exit.y).0 as f64 / len,
    );
    let at = |p: Pt, on: f64, side: f64| {
        let (x, y) = (dir.0 * on - dir.1 * side, dir.1 * on + dir.0 * side);
        p + Pt::new(x.round() as i64, y.round() as i64)
    };
    [0.9, 0.7, 0.5].iter().map(|k| k * r).find_map(|h| {
        let (p, q) = (at(exit, -r, h), at(exit, -r, -h));
        (h > half && j.contains(p) && j.contains(q))
            .then(|| vec![p, at(tip, 0.0, half), at(tip, 0.0, -half), q])
    })
}
/// One for each end of the track that lies in a joint.
fn of_track<'a>(t: &Track, joints: &'a [Joint]) -> impl Iterator<Item = Vec<Pt>> + use<'a> {
    let path = flatten(&t.seg);
    let back: Vec<Pt> = path.iter().rev().copied().collect();
    let width = t.width;
    joints
        .iter()
        .flat_map(move |j| [outline(&path, width, j), outline(&back, width, j)])
        .flatten()
}

impl Drc {
    /// Teardrops for the nets that `ours` accepts, where they pass the rules. They have no fill yet.
    pub fn teardrops(&self, ours: &dyn Fn(&Option<NetName>) -> bool) -> Vec<Zone> {
        let Some(b) = &self.project.board else {
            return Vec::new();
        };
        let shape =
            |z: &Zone, l: LayerId| Shape::new(z.outline.clone(), true, 0.0, bit(l), z.net.clone());
        let old = b.zones.values().filter(|z| z.priority >= TEARDROP);
        let mut taken: Vec<Shape> = old
            .flat_map(|z| z.layers.iter().map(|l| shape(z, *l)))
            .collect();
        let mut known: BTreeMap<(&NetName, LayerId), Vec<Joint>> = BTreeMap::new();
        let mut out: Vec<Zone> = Vec::new();
        for t in b.tracks.values().filter(|t| ours(&t.net)) {
            let Some(net) = &t.net else { continue };
            let joints = known
                .entry((net, t.layer))
                .or_insert_with(|| joints(b, net, t.layer));
            for outline in of_track(t, joints) {
                let z = Zone {
                    net: t.net.clone(),
                    layers: vec![t.layer],
                    outline,
                    priority: TEARDROP,
                    keepout: false,
                    fill: Default::default(),
                    filled_at: None,
                };
                let s = shape(&z, t.layer);
                let free = taken.iter().all(|o| {
                    if s.mask & o.mask == 0 || s.net == o.net {
                        return true;
                    }
                    let need = self.spots(s.net.as_ref(), o.net.as_ref());
                    let need = need.areas.iter().map(|a| a.1).fold(need.out, Nm::max);
                    s.gap(o) >= need.0 as f64
                });
                if free && self.clear(&s) && !out.iter().any(|o| o.outline == z.outline) {
                    taken.push(s);
                    out.push(z);
                }
            }
        }
        out
    }
    fn clear(&self, s: &Shape) -> bool {
        self.hits(s, None).is_empty() && self.keepout_hits(s, None).is_empty()
    }
    /// Is the track still where this teardrop was made for it, and does the copper pass the rules?
    pub fn teardrop_fits(&self, z: &Zone) -> bool {
        let (Some(b), Some(net), [layer]) = (&self.project.board, &z.net, &z.layers[..]) else {
            return false;
        };
        let [p, q, ..] = z.outline.get(1..).unwrap_or_default() else {
            return false;
        };
        let tip = area::along(*p, *q, 0.5);
        let near = |t: &&Track| {
            t.layer == *layer && t.net.as_ref() == Some(net) && {
                let s = track_shape(t);
                s.seg_dist(tip, tip) <= s.r
            }
        };
        let same = |o: &Vec<Pt>| {
            o.len() == z.outline.len() && o.iter().zip(&z.outline).all(|(a, b)| dist(*a, *b) < SAME)
        };
        let mut tracks = b.tracks.values().filter(near).peekable();
        if tracks.peek().is_none() {
            return false;
        }
        let joints = joints(b, net, *layer);
        let alive = tracks.any(|t| of_track(t, &joints).any(|o| same(&o)));
        alive
            && self.clear(&Shape::new(
                z.outline.clone(),
                true,
                0.0,
                bit(*layer),
                z.net.clone(),
            ))
    }
}
