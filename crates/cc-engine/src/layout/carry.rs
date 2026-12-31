//! Copper that follows the parts it hangs on.
use super::{on_layer, on_pad};
use cc_geom::{dist, dist_pt_seg, place};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Two points closer than this are the same place: half coordinates are rounded.
const NEAR: f64 = 3.0;
type Net = Option<NetName>;

/// How a part moved.
struct Motion<'a> {
    old: &'a Placed,
    new: &'a Placed,
}
impl Motion<'_> {
    fn go(&self, q: Pt) -> Pt {
        let (old, new) = (self.old, self.new);
        if old.back == new.back {
            let turn = new.rot.0.rem_euclid(360_000) - old.rot.0.rem_euclid(360_000);
            return place(q - old.at, new.at, Angle(turn), false);
        }
        place(super::local(old, q), new.at, new.rot, new.back)
    }
}
/// What is at the end of a track.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Spot {
    /// A pad of a part that moves: the motion, and the pad.
    Pad(usize, usize),
    /// Something that stays.
    Fixed,
    Via(ViaId),
    At(LayerId, Pt),
}
/// A pad: how its part moves, its index, where it is and how far it reaches.
type Land<'a> = (Option<usize>, usize, &'a Placed, &'a Pad, Pt, f64);
/// A track between two contacts.
struct Piece {
    of: TrackId,
    ends: [Pt; 2],
    mid: Option<Pt>,
    spots: [Spot; 2],
}
fn ends(s: &Seg) -> [Pt; 2] {
    let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = *s;
    [a, b]
}
fn spans(v: &Via, l: LayerId) -> bool {
    (v.from.min(v.to)..=v.from.max(v.to)).contains(&l)
}
fn on_via(v: &Via, l: LayerId, q: Pt) -> bool {
    spans(v, l) && dist(v.at, q) <= v.size.0 as f64 / 2.0
}
/// The point of a line nearest to `q`.
fn nearest(a: Pt, b: Pt, q: Pt) -> Pt {
    let (x, y) = ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64);
    let k = ((q.x.0 - a.x.0) as f64 * x + (q.y.0 - a.y.0) as f64 * y) / (x * x + y * y).max(1.0);
    let k = k.clamp(0.0, 1.0);
    a + Pt::new((x * k).round() as i64, (y * k).round() as i64)
}
/// One diagonal and one straight piece; `straight`: the straight one first.
fn path45(a: Pt, b: Pt, straight: bool) -> Vec<Pt> {
    let d = b - a;
    let m = d.x.0.abs().min(d.y.0.abs());
    let d = Pt::new(d.x.0.signum() * m, d.y.0.signum() * m);
    let mut v = vec![a, if straight { b - d } else { a + d }, b];
    v.dedup();
    v
}
/// Where two tracks cross between their ends; the same point whichever comes first.
fn crossing(x: (Pt, Pt), y: (Pt, Pt)) -> Option<Pt> {
    let ((a, b), (c, d)) = (x.min(y), x.max(y));
    let out = |p: Nm, q: Nm, r: Nm, s: Nm| p.max(q) < r.min(s) || r.max(s) < p.min(q);
    if out(a.x, b.x, c.x, d.x) || out(a.y, b.y, c.y, d.y) {
        return None;
    }
    let of = |p: Pt| cc_geom::cross(a, b, p) as f64;
    let (e, f) = (of(c), of(d));
    let side = |p: Pt| cc_geom::cross(c, d, p).signum();
    if e * f >= 0.0 || side(a) * side(b) >= 0 {
        return None;
    }
    let (k, v) = (e / (e - f), d - c);
    let by = |v: Nm| (v.0 as f64 * k).round() as i64;
    Some(c + Pt::new(by(v.x), by(v.y)))
}
fn dir(a: Pt, b: Pt) -> (f64, f64) {
    let long = dist(a, b).max(1.0);
    ((b.x.0 - a.x.0) as f64 / long, (b.y.0 - a.y.0) as f64 / long)
}
/// Where the line through `a` along `u` meets the one that arrives at `b` along `v`; both must be ahead.
fn meet(a: Pt, u: (f64, f64), b: Pt, v: (f64, f64)) -> Option<Pt> {
    let k = u.0 * v.1 - u.1 * v.0;
    if k.abs() < 1e-3 {
        return None;
    }
    let (x, y) = ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64);
    let (s, t) = ((x * v.1 - y * v.0) / k, (u.0 * y - u.1 * x) / k);
    let at = Pt::new((u.0 * s).round() as i64, (u.1 * s).round() as i64);
    // `t` counts forward from the meeting point.
    (s >= 0.0 && t >= 0.0).then(|| a + at)
}
/// Shorter, straighter and closer to the old way is better.
fn cost(path: &[Pt], dropped: f64) -> f64 {
    let mut out = dropped * 0.3;
    for w in path.windows(2) {
        out += dist(w[0], w[1]);
    }
    for w in path.windows(3) {
        let (u, v) = (dir(w[0], w[1]), dir(w[1], w[2]));
        let along = u.0 * v.0 + u.1 * v.1;
        out += match along {
            k if k > 0.99 => 0.0,
            // An acute corner is an acid trap.
            k if k < -0.01 => 10e6,
            k if k < 0.5 => 0.8e6,
            _ => 0.3e6,
        };
    }
    out
}
/// The ways from the start of `old` to `to`, best first. `old` ends where the pad was.
fn ways(old: &[Pt], to: Pt) -> Vec<Vec<Pt>> {
    let mut out: Vec<(f64, Vec<Pt>)> = Vec::new();
    let mut add = |mut path: Vec<Pt>, dropped: f64| {
        path.dedup();
        out.push((cost(&path, dropped), path));
    };
    let n = old.len();
    if let [.., a, corner, last] = old
        && let Some(x) = meet(*a, dir(*a, *corner), to, dir(*corner, *last))
    {
        // The corner slides: both directions stay.
        let mut path = old[..n - 2].to_vec();
        path.extend([x, to]);
        add(path, 0.0);
    }
    let mut dropped = 0.0;
    for j in (0..n - 1).rev() {
        for straight in [false, true] {
            let mut path = old[..j].to_vec();
            path.extend(path45(old[j], to, straight));
            add(path, dropped);
        }
        if j > 0 {
            dropped += dist(old[j - 1], old[j]);
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|x| x.1).collect()
}

/// Brings the tracks and vias on every part that differs between `old` and `b` along. Returns what stays behind, by
/// name. `faults` counts the clearance faults of a track on the finished board without the tracks being drawn.
pub fn carry(
    old: &Board,
    b: &mut Board,
    faults: impl Fn(&Board, &[Track]) -> usize,
) -> BTreeSet<String> {
    let left = std::cell::RefCell::new(BTreeSet::new());
    let after = b.footprints.clone();
    let placed = |f: &Placed| (f.at, f.rot, f.back);
    let moves: Vec<(FootprintId, Motion)> = (old.footprints.iter())
        .filter_map(|(id, f)| {
            Some((
                *id,
                Motion {
                    old: f,
                    new: after.get(id)?,
                },
            ))
        })
        .filter(|(_, m)| placed(m.old) != placed(m.new))
        .collect();
    if moves.is_empty() {
        return left.into_inner();
    }
    let by_id: BTreeMap<FootprintId, usize> =
        moves.iter().enumerate().map(|(i, m)| (m.0, i)).collect();
    let net_of = |f: &Placed, p: &Pad| -> Net { f.nets.get(&p.number).cloned() };
    // What was moved together with the parts.
    let mut took: BTreeMap<TrackId, Pt> = BTreeMap::new();
    for (id, t) in &old.tracks {
        if let Some(n) = b.tracks.get(id).filter(|n| n.seg != t.seg) {
            took.insert(*id, ends(&n.seg)[0] - ends(&t.seg)[0]);
        }
    }
    let mut via_by: BTreeMap<ViaId, Pt> = BTreeMap::new();
    for (id, v) in &old.vias {
        if let Some(n) = b.vias.get(id).filter(|n| n.at != v.at) {
            via_by.insert(*id, n.at - v.at);
        }
    }
    let mut nets: BTreeSet<Net> = (moves.iter())
        .flat_map(|(_, m)| m.old.footprint.pads.iter().map(|p| net_of(m.old, p)))
        .collect();
    nets.extend(
        took.keys()
            .filter_map(|id| Some(old.tracks.get(id)?.net.clone())),
    );
    nets.extend(
        via_by
            .keys()
            .filter_map(|id| Some(old.vias.get(id)?.net.clone())),
    );

    // Pads, tracks and vias of those nets.
    let mut pads: HashMap<Net, Vec<Land>> = HashMap::new();
    for (id, f) in &old.footprints {
        for (k, p) in f.footprint.pads.iter().enumerate() {
            let net = net_of(f, p);
            if nets.contains(&net) {
                let reach = (p.size.x.0 as f64).hypot(p.size.y.0 as f64);
                let reach = match &p.shape {
                    PadShape::Polygon(v) => v
                        .iter()
                        .map(|q| dist(*q, Pt::default()))
                        .fold(reach, f64::max),
                    _ => reach,
                };
                let at = place(p.at, f.at, f.rot, f.back);
                let row = (by_id.get(id).copied(), k, f, p, at, reach);
                pads.entry(net).or_default().push(row);
            }
        }
    }
    let vias: Vec<(&ViaId, &Via)> = old
        .vias
        .iter()
        .filter(|v| nets.contains(&v.1.net))
        .collect();
    let tracks: Vec<(&TrackId, &Track)> = old
        .tracks
        .iter()
        .filter(|t| nets.contains(&t.1.net))
        .collect();
    // The track ends of each net and layer from left to right.
    let mut stops: HashMap<(&Net, LayerId), Vec<Pt>> = HashMap::new();
    for (_, t) in &tracks {
        stops
            .entry((&t.net, t.layer))
            .or_default()
            .extend(ends(&t.seg));
    }
    stops.values_mut().for_each(|v| v.sort());
    let between = |net: &Net, l: LayerId, lo: Nm, hi: Nm| {
        let v = stops.get(&(net, l)).map_or(&[][..], Vec::as_slice);
        let from = v.partition_point(|q| q.x.0 < lo.0 - 3);
        let to = v.partition_point(|q| q.x.0 <= hi.0 + 3);
        v[from..to.max(from)].to_vec()
    };
    let pinned: Vec<&Track> = tracks.iter().map(|x| x.1).filter(|t| t.locked).collect();
    let locked = |id: &TrackId| old.tracks.get(id).is_some_and(|t| t.locked);
    let name = |m: usize, k: usize| {
        let f = moves[m].1.old;
        format!("{}.{}", f.designator, f.footprint.pads[k].number)
    };
    // Vias that touch each other are one, under the id of the first.
    let mut heap: BTreeMap<ViaId, ViaId> = BTreeMap::new();
    for (i, (id, v)) in vias.iter().enumerate() {
        let touch = |w: &Via| {
            let reach = (w.size.0 + v.size.0) as f64 / 2.0;
            w.net == v.net
                && dist(w.at, v.at) <= reach
                && (spans(w, v.from) || spans(w, v.to) || spans(v, w.from))
        };
        let near = vias[..i].iter().filter(|x| touch(x.1));
        let roots: Vec<ViaId> = near.filter_map(|x| heap.get(x.0).copied()).collect();
        let root = roots.iter().min().copied().unwrap_or(**id);
        heap.insert(**id, root);
        for r in heap.values_mut().filter(|r| roots.contains(r)) {
            *r = root;
        }
    }
    // Places on a pad that moves and on one that stays: the copper stays and a new piece reaches for the first pad.
    let tied = std::cell::RefCell::new(BTreeMap::new());
    let spot = |net: &Net, l: LayerId, q: Pt| -> Spot {
        let (mut fixed, mut moved) = (false, None);
        for (m, k, f, p, at, reach) in pads.get(net).into_iter().flatten() {
            if dist(*at, q) > *reach || !on_layer(f, p, l) || !on_pad(f, p, q) {
                continue;
            }
            match m {
                Some(m) if on_layer(moves[*m].1.new, p, l) => {
                    moved = moved.or(Some((*m, *k)));
                }
                Some(m) => {
                    left.borrow_mut().insert(name(*m, *k));
                    fixed = true;
                }
                None => fixed = true,
            }
        }
        match (moved, fixed) {
            (Some(x), true) => {
                tied.borrow_mut().insert((l, q), x);
                return Spot::Fixed;
            }
            (Some((m, k)), false) => return Spot::Pad(m, k),
            (None, true) => return Spot::Fixed,
            (None, false) => {}
        }
        let on = vias.iter().find(|(_, v)| v.net == *net && on_via(v, l, q));
        if let Some((id, v)) = on {
            return if v.locked {
                Spot::Fixed
            } else {
                Spot::Via(heap[*id])
            };
        }
        let held = pinned.iter().filter(|t| t.layer == l && t.net == *net);
        for t in held {
            if let Seg::Line { a, b } = t.seg
                && dist_pt_seg(q, a, b) <= NEAR
            {
                return Spot::Fixed;
            }
        }
        // A bundle of ends within the rounding is one place.
        let close = between(net, l, q.x, q.x).into_iter();
        let at = close.filter(|e| dist(*e, q) <= NEAR).min();
        let at = at.unwrap_or(q).min(q);
        Spot::At(l, at)
    };

    // Vias on a pad go with it, and what touches them off centre turns with them.
    let mut via_with: BTreeMap<ViaId, usize> = BTreeMap::new();
    // What a via on a pad is on all its layers.
    let mut via_is: BTreeMap<ViaId, Spot> = BTreeMap::new();
    let mut heaps: BTreeMap<ViaId, Vec<(ViaId, &Via)>> = BTreeMap::new();
    for (id, v) in &vias {
        heaps.entry(heap[*id]).or_default().push((**id, *v));
    }
    for (root, all) in &heaps {
        let on = |v: &Via| [v.from, v.to].map(|l| spot(&v.net, l, v.at));
        let spots: Vec<Spot> = all.iter().flat_map(|x| on(x.1)).collect();
        let pad = spots.iter().find(|s| matches!(s, Spot::Pad(..)));
        let stays = spots.contains(&Spot::Fixed) || all.iter().any(|x| x.1.locked);
        let picked = all.iter().filter(|x| via_by.contains_key(&x.0)).count();
        if stays {
            via_is.insert(*root, Spot::Fixed);
            for (_, v) in all {
                for (l, s) in [v.from, v.to].into_iter().zip(on(v)) {
                    if let Spot::Pad(m, k) = s {
                        tied.borrow_mut().insert((l, v.at), (m, k));
                    }
                }
            }
        }
        if stays || (picked > 0 && picked < all.len()) {
            // A picked via on a pad or via that stays would be torn off.
            for (id, v) in all {
                if via_by.remove(id).is_some() {
                    b.vias.insert(*id, (*v).clone());
                }
            }
        }
        if let (Some(Spot::Pad(m, k)), false) = (pad, stays) {
            for (id, v) in all {
                via_by.insert(*id, moves[*m].1.go(v.at) - v.at);
            }
            via_with.insert(*root, *m);
            via_is.insert(*root, Spot::Pad(*m, *k));
        }
    }
    // Every track, cut where something else touches it on the way.
    let mut pieces: Vec<Piece> = Vec::new();
    for (id, t) in &tracks {
        let [a, z] = ends(&t.seg);
        let mut at = vec![(0.0, a), (dist(a, z), z)];
        let mid = match t.seg {
            Seg::Arc { mid, .. } => Some(mid),
            Seg::Line { .. } => {
                let lo = Pt {
                    x: a.x.min(z.x),
                    y: a.y.min(z.y),
                };
                let hi = Pt {
                    x: a.x.max(z.x),
                    y: a.y.max(z.y),
                };
                let touch = |q: Pt, reach: f64| {
                    let r = Nm(reach.ceil() as i64);
                    let out = q.x + r < lo.x || q.y + r < lo.y || q.x - r > hi.x || q.y - r > hi.y;
                    if out || dist_pt_seg(q, a, z) > reach {
                        return None;
                    }
                    let c = if reach <= NEAR { q } else { nearest(a, z, q) };
                    Some((dist(a, c), c)).filter(|x| x.0 > NEAR && dist(c, z) > NEAR)
                };
                let near = between(&t.net, t.layer, lo.x, hi.x).into_iter();
                at.extend(near.filter_map(|q| touch(q, NEAR)));
                let same = |o: &&(&TrackId, &Track)| o.1.net == t.net && o.1.layer == t.layer;
                for (_, o) in tracks.iter().filter(same).filter(|o| o.0 != *id) {
                    if let Seg::Line { a: c, b: d } = o.seg
                        && let Some(q) = crossing((a, z), (c, d))
                    {
                        at.extend(touch(q, NEAR));
                    }
                }
                for (_, v) in vias
                    .iter()
                    .filter(|(_, v)| v.net == t.net && spans(v, t.layer))
                {
                    at.extend(touch(v.at, v.size.0 as f64 / 2.0));
                }
                for (_, _, f, p, c, reach) in pads.get(&t.net).into_iter().flatten() {
                    if on_layer(f, p, t.layer)
                        && let Some(x) = touch(*c, *reach)
                        && on_pad(f, p, x.1)
                    {
                        at.push(x);
                    }
                }
                None
            }
        };
        at.sort_by(|x, y| x.0.total_cmp(&y.0));
        at.dedup_by(|x, y| (x.0 - y.0).abs() <= NEAR);
        if let Some(last) = at.last_mut() {
            last.1 = z;
        }
        for w in at.windows(2) {
            let ends = [w[0].1, w[1].1];
            let spots = ends.map(|q| match spot(&t.net, t.layer, q) {
                Spot::Via(id) => via_is.get(&id).copied().unwrap_or(Spot::Via(id)),
                s => s,
            });
            pieces.push(Piece {
                of: **id,
                ends,
                mid,
                spots,
            });
        }
    }
    // A picked track that hangs on something that stays is stretched like the others.
    let stays = |s: &Spot| match s {
        Spot::Fixed => true,
        Spot::Via(id) => !via_by.contains_key(id),
        _ => false,
    };
    for p in &pieces {
        if p.spots.iter().any(stays)
            && took.remove(&p.of).is_some()
            && let (Some(now), Some(was)) = (b.tracks.get_mut(&p.of), old.tracks.get(&p.of))
        {
            now.seg = was.seg.clone();
        }
    }

    // What lies between two pads that move in the same way keeps its shape.
    let same_way = moves.iter().all(|(_, m)| {
        let first = &moves[0].1;
        let test = [Pt::default(), Pt::mm(100.0, 0.0), Pt::mm(0.0, 100.0)];
        test.iter().all(|q| dist(m.go(*q), first.go(*q)) <= NEAR)
    });
    let mut stiff: BTreeSet<usize> = BTreeSet::new();
    if same_way {
        stiff = (0..pieces.len())
            .filter(|i| !locked(&pieces[*i].of) && !took.contains_key(&pieces[*i].of))
            .collect();
        loop {
            let mut count: HashMap<Spot, usize> = HashMap::new();
            for i in &stiff {
                for s in pieces[*i].spots {
                    *count.entry(s).or_default() += 1;
                }
            }
            let held = |s: &Spot| match s {
                Spot::Pad(..) => true,
                Spot::Fixed => false,
                s => count[s] > 1,
            };
            let before = stiff.len();
            stiff.retain(|i| pieces[*i].spots.iter().all(held));
            if stiff.len() == before {
                break;
            }
        }
        // Rings of track that hang on fewer than two of the pads stay.
        let mut group: Vec<usize> = (0..pieces.len()).collect();
        fn root(g: &mut [usize], mut i: usize) -> usize {
            while g[i] != i {
                g[i] = g[g[i]];
                i = g[i];
            }
            i
        }
        let mut seen: HashMap<Spot, usize> = HashMap::new();
        for i in &stiff {
            for s in pieces[*i]
                .spots
                .into_iter()
                .filter(|s| !matches!(s, Spot::Pad(..)))
            {
                let k = *seen.entry(s).or_insert(*i);
                let (x, y) = (root(&mut group, k), root(&mut group, *i));
                group[x] = y;
            }
        }
        let mut hold: HashMap<usize, BTreeSet<Spot>> = HashMap::new();
        for i in &stiff {
            let g = root(&mut group, *i);
            let on = pieces[*i]
                .spots
                .into_iter()
                .filter(|s| matches!(s, Spot::Pad(..)));
            hold.entry(g).or_default().extend(on);
        }
        stiff.retain(|i| hold[&root(&mut group, *i)].len() > 1);
        for i in &stiff {
            for s in pieces[*i].spots {
                if let Spot::Via(root) = s {
                    via_with.insert(root, 0);
                    for (id, v) in heaps.get(&root).into_iter().flatten() {
                        via_by.entry(*id).or_insert(moves[0].1.go(v.at) - v.at);
                    }
                }
            }
        }
    }
    let mut goes: HashMap<Spot, Option<Pt>> = HashMap::new();
    for i in &stiff {
        goes.extend(pieces[*i].spots.map(|s| (s, None)));
    }
    for p in &pieces {
        if let Some(by) = took.get(&p.of) {
            goes.extend(p.spots.map(|s| (s, Some(*by))));
        }
    }
    let goal = |s: &Spot, q: Pt| -> Option<Pt> {
        match s {
            Spot::Pad(m, _) => Some(moves[*m].1.go(q)),
            Spot::Fixed => None,
            Spot::Via(id) => match via_with.get(id) {
                Some(m) => Some(moves[*m].1.go(q)),
                None => via_by.get(id).map(|by| q + *by),
            },
            s => goes.get(s).map(|by| match by {
                Some(by) => q + *by,
                None => moves[0].1.go(q),
            }),
        }
    };
    let ways_to: Vec<[Option<Pt>; 2]> = pieces
        .iter()
        .map(|p| [0, 1].map(|i| goal(&p.spots[i], p.ends[i])))
        .collect();

    // The new shape of each piece that changes, and extra tracks from locked copper.
    let mut count: HashMap<Spot, Vec<usize>> = HashMap::new();
    for (i, p) in pieces.iter().enumerate() {
        for s in p.spots {
            count.entry(s).or_default().push(i);
        }
    }
    let mut shape: BTreeMap<usize, Vec<Seg>> = BTreeMap::new();
    let mut extra: Vec<Track> = Vec::new();
    let mut open: Vec<(Vec<usize>, Vec<Pt>, Pt)> = Vec::new();
    let line = |v: &[Pt]| -> Vec<Seg> {
        let v = v.windows(2).filter(|w| w[0] != w[1]);
        v.map(|w| Seg::Line { a: w[0], b: w[1] }).collect()
    };
    let level = |a: Pt, b: Pt| {
        let d = b - a;
        let (x, y) = (d.x.0.abs(), d.y.0.abs());
        x < 3 || y < 3 || (x - y).abs() < 3
    };
    let plain = |i: usize| {
        let p = &pieces[i];
        !locked(&p.of) && !took.contains_key(&p.of) && !stiff.contains(&i)
    };
    for (i, p) in pieces.iter().enumerate() {
        if took.contains_key(&p.of) {
            continue;
        }
        let to = ways_to[i];
        let t = &old.tracks[&p.of];
        if locked(&p.of) || (p.mid.is_some() && to.iter().flatten().count() == 1) {
            // It stays, so a new piece reaches for the pad.
            for k in [0, 1] {
                if let Some(q) = to[k].filter(|q| *q != p.ends[k]) {
                    let path = path45(p.ends[k], q, false);
                    let new = line(&path).into_iter();
                    extra.extend(new.map(|seg| Track {
                        seg,
                        locked: false,
                        ..t.clone()
                    }));
                }
            }
            continue;
        }
        match to {
            [None, None] => {}
            [Some(a), Some(z)] => {
                let mid = p.mid.map(|q| moves[0].1.go(q));
                let new = match (p.spots, mid) {
                    (_, Some(mid)) if stiff.contains(&i) => vec![Seg::Arc { a, mid, b: z }],
                    ([Spot::Pad(m, _), Spot::Pad(n, _)], _) if m == n => match p.mid {
                        Some(q) => vec![Seg::Arc {
                            a,
                            mid: moves[m].1.go(q),
                            b: z,
                        }],
                        None => line(&[a, z]),
                    },
                    _ if stiff.contains(&i) || level(a, z) || !level(p.ends[0], p.ends[1]) => {
                        line(&[a, z])
                    }
                    _ => line(&path45(a, z, false)),
                };
                shape.insert(i, new);
            }
            [a, z] => {
                let near = usize::from(a.is_none());
                let Some(q) = a.or(z) else { continue };
                if q == p.ends[near] {
                    continue;
                }
                open.push((vec![i], vec![p.ends[near], p.ends[1 - near]], q));
            }
        }
    }
    let mut tied = tied.into_inner();
    for p in &pieces {
        let t = &old.tracks[&p.of];
        for q in p.ends {
            if let Some((m, _)) = tied.remove(&(t.layer, q)) {
                let new = line(&path45(q, moves[m].1.go(q), false)).into_iter();
                extra.extend(new.map(|seg| Track {
                    seg,
                    locked: false,
                    ..t.clone()
                }));
            }
        }
    }
    for ((layer, q), (m, k)) in tied {
        // Only a via was there; half its size makes a good track.
        let Some((_, v)) = vias.iter().find(|x| x.1.at == q) else {
            left.borrow_mut().insert(name(m, k));
            continue;
        };
        for seg in line(&path45(q, moves[m].1.go(q), false)) {
            extra.push(Track {
                net: v.net.clone(),
                layer,
                width: Nm(v.size.0 / 2),
                seg,
                locked: false,
            });
        }
    }
    // Corners with nothing else on them may move too.
    let mut used: BTreeSet<usize> = open.iter().map(|x| x.0[0]).collect();
    for (own, path, _) in &mut open {
        while own.len() < 4 {
            let i = own[own.len() - 1];
            let (p, end) = (&pieces[i], path[path.len() - 1]);
            let s = p.spots[usize::from(p.ends[0] != end)];
            let next = match count.get(&s).map(Vec::as_slice) {
                Some([x, y]) if matches!(s, Spot::At(..)) && x != y => {
                    if *x == i {
                        *y
                    } else {
                        *x
                    }
                }
                _ => break,
            };
            let n = &pieces[next];
            let k = usize::from(n.spots[0] != s);
            let like = old.tracks[&n.of].width == old.tracks[&p.of].width;
            let still = ways_to[next] == [None, None];
            if !plain(next) || !like || !still || n.mid.is_some() || !used.insert(next) {
                break;
            }
            own.push(next);
            path.push(n.ends[1 - k]);
        }
        path.reverse();
    }
    // The board with everything in place but the tracks that are still to be drawn.
    let mut now = b.clone();
    for (id, by) in &via_by {
        if let (Some(v), Some(was)) = (now.vias.get_mut(id), old.vias.get(id)) {
            v.at = was.at + *by;
        }
    }
    let mut base = now.clone();
    for (i, p) in pieces.iter().enumerate() {
        if shape.contains_key(&i) || used.contains(&i) {
            base.tracks.remove(&p.of);
        }
    }
    for (own, path, to) in open {
        let t = &old.tracks[&pieces[own[0]].of];
        let ways = ways(&path, to);
        let mut best: Option<(usize, &Vec<Pt>)> = None;
        for w in &ways {
            let new: Vec<Track> = line(w)
                .into_iter()
                .map(|seg| Track { seg, ..t.clone() })
                .collect();
            let n = faults(&base, &new);
            if best.is_none_or(|b| n < b.0) {
                best = Some((n, w));
            }
            if n == 0 {
                break;
            }
        }
        for i in &own {
            shape.insert(*i, Vec::new());
        }
        if let Some((_, w)) = best {
            shape.insert(own[0], line(w));
        }
    }
    let mut done: BTreeMap<TrackId, Vec<Seg>> = BTreeMap::new();
    let changed: BTreeSet<TrackId> = shape.keys().map(|i| pieces[*i].of).collect();
    let mut last_kept: Option<(TrackId, bool)> = None;
    for (i, p) in pieces
        .iter()
        .enumerate()
        .filter(|(_, p)| changed.contains(&p.of))
    {
        let out = done.entry(p.of).or_default();
        match shape.remove(&i) {
            Some(v) => {
                out.extend(v);
                last_kept = None;
            }
            // Uncut again where nothing changed on either side.
            None => {
                let [a, z] = p.ends;
                match out.last_mut() {
                    Some(Seg::Line { b, .. }) if last_kept == Some((p.of, true)) => *b = z,
                    _ => out.push(Seg::Line { a, b: z }),
                }
                last_kept = Some((p.of, true));
            }
        }
    }
    for (id, segs) in done {
        let Some(t) = now.tracks.remove(&id) else {
            continue;
        };
        for (i, seg) in segs.into_iter().enumerate() {
            let id = if i == 0 { id } else { TrackId::new() };
            now.tracks.insert(id, Track { seg, ..t.clone() });
        }
    }
    now.tracks
        .extend(extra.into_iter().map(|t| (TrackId::new(), t)));
    *b = now;
    left.into_inner()
}
/// The pads of `ids` that a track or via hangs on.
pub fn hanging(b: &Board, ids: &BTreeSet<FootprintId>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for f in ids.iter().filter_map(|id| b.footprints.get(id)) {
        for p in &f.footprint.pads {
            let net = f.nets.get(&p.number).cloned();
            let track = |t: &Track| {
                t.net == net
                    && on_layer(f, p, t.layer)
                    && ends(&t.seg).into_iter().any(|q| on_pad(f, p, q))
            };
            let via = |v: &Via| {
                v.net == net
                    && (on_layer(f, p, v.from) || on_layer(f, p, v.to))
                    && on_pad(f, p, v.at)
            };
            if b.tracks.values().any(track) || b.vias.values().any(via) {
                out.insert(format!("{}.{}", f.designator, p.number));
            }
        }
    }
    out
}
