//! Dragging tracks and vias together with what hangs on them, and the old way a new track replaces.
use super::geometry::{in_pad, on_layer, pad_ring, path45, spans, to_board};
use cc_geom::{dist, dist_pt_seg};
use cc_model::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Two points closer than this are the same place: half coordinates are rounded.
const NEAR: f64 = 3.0;
/// A track to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub layer: LayerId,
    pub net: Option<NetName>,
    pub width: Nm,
    pub path: Vec<Pt>,
}
/// What a drag changes: these tracks give way to those pieces, and the via moves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slide {
    pub remove: Vec<TrackId>,
    pub pieces: Vec<Piece>,
    pub via: Option<(ViaId, Pt)>,
    /// The dragged track in its new place.
    pub main: Option<(Pt, Pt)>,
}
type V = (f64, f64);
fn vec(a: Pt, b: Pt) -> V {
    ((b.x.0 - a.x.0) as f64, (b.y.0 - a.y.0) as f64)
}
fn dot(a: V, b: V) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn cross(a: V, b: V) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn go(p: Pt, d: V, k: f64) -> Pt {
    p + Pt::new((d.0 * k).round() as i64, (d.1 * k).round() as i64)
}
fn line(t: &Track) -> Option<(Pt, Pt)> {
    match t.seg {
        Seg::Line { a, b } if a != b => Some((a, b)),
        _ => None,
    }
}
fn ends(t: &Track) -> [Pt; 2] {
    let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = t.seg;
    [a, b]
}
fn piece(t: &Track, mut path: Vec<Pt>) -> Piece {
    path.dedup();
    Piece {
        layer: t.layer,
        net: t.net.clone(),
        width: t.width,
        path,
    }
}
fn pad_at(b: &Board, l: LayerId, q: Pt) -> bool {
    b.footprints.values().any(|f| {
        let mut pads = f.footprint.pads.iter().filter(|p| on_layer(f, p, l));
        pads.any(|p| in_pad(q, &pad_ring(f, p), 0.0))
    })
}
fn via_at(b: &Board, l: LayerId, q: Pt) -> bool {
    let mut all = b.vias.values().filter(|v| spans(v, l));
    all.any(|v| dist(v.at, q) <= v.size.0 as f64 / 2.0)
}
/// The part of a track between the pads and vias it runs through that holds `at`.
fn between(b: &Board, t: &Track, (a, z): (Pt, Pt), at: Pt) -> (Pt, Pt) {
    let d = vec(a, z);
    let long = dot(d, d);
    let pads = b.footprints.values().flat_map(|f| {
        let on = f.footprint.pads.iter().filter(|p| on_layer(f, p, t.layer));
        on.map(|p| to_board(f, p.at))
    });
    let vias = b.vias.values().filter(|v| spans(v, t.layer)).map(|v| v.at);
    let here = dot(vec(a, at), d) / long;
    let (mut lo, mut hi) = ((0.0, a), (1.0, z));
    for q in pads.chain(vias) {
        let k = dot(vec(a, q), d) / long;
        if dist_pt_seg(q, a, z) > NEAR || dist(q, a) <= NEAR || dist(q, z) <= NEAR {
            continue;
        }
        if k <= here && k > lo.0 {
            lo = (k, q);
        } else if k > here && k < hi.0 {
            hi = (k, q);
        }
    }
    (lo.1, hi.1)
}

/// One end of a dragged segment.
enum End<'a> {
    /// Nothing is there: it moves along.
    Loose,
    /// It hangs on a pad, a via or several tracks: a new piece at 45° joins it.
    Fixed,
    /// A single track goes on from here; it is made longer or shorter.
    Next(TrackId, &'a Track, Pt),
}
fn end<'a>(b: &'a Board, id: TrackId, t: &Track, q: Pt) -> End<'a> {
    let mut found = None;
    for (i, o) in b
        .tracks
        .iter()
        .filter(|(i, o)| **i != id && o.layer == t.layer)
    {
        let far = match ends(o) {
            [a, z] if a == q => z,
            [a, z] if z == q => a,
            // It passes by or ends close to here.
            [a, z] if dist_pt_seg(q, a, z) <= NEAR => return End::Fixed,
            _ => continue,
        };
        if found.is_some() || o.locked || o.net != t.net || line(o).is_none() {
            return End::Fixed;
        }
        found = Some(End::Next(*i, o, far));
    }
    if pad_at(b, t.layer, q) || via_at(b, t.layer, q) {
        return End::Fixed;
    }
    found.unwrap_or(End::Loose)
}

/// Moves a track sideways by the part of `by` across it. Its own direction and those of its neighbours stay.
pub fn slide_track(b: &Board, id: TrackId, at: Pt, by: Pt) -> Option<Slide> {
    let t = b.tracks.get(&id).filter(|t| !t.locked)?;
    let whole = line(t)?;
    let (a, z) = between(b, t, whole, at);
    let d = vec(a, z);
    let long = d.0.hypot(d.1);
    if long < 1.0 {
        return None;
    }
    let d = (d.0 / long, d.1 / long);
    let n = (-d.1, d.0);
    let off = dot((by.x.0 as f64, by.y.0 as f64), n);
    let sides = [(a, whole.0, 1.0), (z, whole.1, -1.0)].map(|(q, outer, dir)| {
        let e = if q == outer {
            end(b, id, t, q)
        } else {
            End::Fixed
        };
        (q, dir, e)
    });
    // Tracks that end somewhere along this one are drawn on to it.
    let mut hang = Vec::new();
    for (i, o) in b
        .tracks
        .iter()
        .filter(|(i, o)| **i != id && o.layer == t.layer)
    {
        for (q, far) in [(ends(o)[0], ends(o)[1]), (ends(o)[1], ends(o)[0])] {
            let along = dot(vec(a, q), d);
            if o.net == t.net
                && !o.locked
                && line(o).is_some()
                && along > NEAR
                && along < long - NEAR
                && dist_pt_seg(q, a, z) <= NEAR
            {
                hang.push((*i, o, q, far));
            }
        }
    }
    let attempt = |off: f64, steep: bool| -> Option<Slide> {
        let base = go(a, n, off);
        let mut out = Slide {
            remove: vec![id],
            ..Default::default()
        };
        // Where a line through q with direction v meets the moved track.
        let meet = |q: Pt, v: V| {
            let k = cross(d, v);
            (k.abs() > 1e-6 * v.0.hypot(v.1)).then(|| {
                let s = -cross(d, vec(base, q)) / k;
                (go(q, v, s), s)
            })
        };
        let mut heads: Vec<(Vec<Pt>, Option<&Track>)> = Vec::new();
        let across = |q: Pt| cross(d, vec(q, base));
        for (q, dir, e) in &sides {
            let join = |from: Pt| {
                let h = across(from);
                let inward = if steep { 0.0 } else { h.abs() * dir };
                let to = go(go(from, n, h), d, inward);
                vec![from, to]
            };
            heads.push(match e {
                End::Loose => (vec![go(*q, n, off)], None),
                End::Fixed => (join(*q), None),
                End::Next(i, o, far) => {
                    let v = vec(*far, *q);
                    match meet(*far, v) {
                        Some((x, s)) => {
                            out.remove.push(*i);
                            if s > 0.0 {
                                (vec![*far, x], Some(*o))
                            } else {
                                (join(*far), None)
                            }
                        }
                        None => (join(*q), None),
                    }
                }
            });
        }
        let (tail, head) = (heads.pop()?, heads.pop()?);
        let (x, y) = (*head.0.last()?, *tail.0.last()?);
        if dot(vec(x, y), d) <= 0.0 {
            return None;
        }
        out.main = Some((x, y));
        // One run as long as the width is the same.
        let mut run: Vec<Pt> = Vec::new();
        match head.1.filter(|o| o.width != t.width) {
            Some(o) => out.pieces.push(piece(o, head.0)),
            None => run = head.0,
        }
        run.extend([x, y]);
        let mut back = tail.0;
        back.reverse();
        let other = tail.1.filter(|o| o.width != t.width);
        if other.is_none() {
            run.append(&mut back);
        }
        out.pieces.push(piece(t, run));
        out.pieces.extend(other.map(|o| piece(o, back)));
        for (p, q) in [(whole.0, a), (z, whole.1)] {
            out.pieces.push(piece(t, vec![p, q]));
        }
        for (i, o, q, far) in &hang {
            let v = vec(*far, *q);
            if let Some((x, s)) = meet(*far, v)
                && s > 0.0
                && !out.remove.contains(i)
            {
                out.remove.push(*i);
                out.pieces.push(piece(o, vec![*far, x]));
            }
        }
        out.pieces.retain(|p| p.path.len() > 1);
        Some(out)
    };
    // Pieces that join a fixed end go at 45° if there is room, else straight across.
    let any = |off: f64| attempt(off, false).or_else(|| attempt(off, true));
    // Between neighbours that run together the track cannot go further than their meeting point.
    any(off).or_else(|| {
        let (mut ok, mut bad) = (0.0, 1.0);
        for _ in 0..24 {
            let k = (ok + bad) / 2.0;
            *(if any(off * k).is_some() {
                &mut ok
            } else {
                &mut bad
            }) = k;
        }
        any(off * ok)
    })
}

/// Moves a via; the tracks on it follow with their first direction kept.
pub fn slide_via(b: &Board, id: ViaId, by: Pt) -> Option<Slide> {
    let v = b.vias.get(&id).filter(|v| !v.locked)?;
    let to = v.at + by;
    let mut out = Slide {
        via: Some((id, by)),
        ..Default::default()
    };
    for (i, t) in b
        .tracks
        .iter()
        .filter(|(_, t)| spans(v, t.layer) && t.net == v.net && !t.locked)
    {
        let on = |q: Pt| dist(q, v.at) <= v.size.0 as f64 / 2.0;
        let Some((a, z)) = line(t) else { continue };
        let (far, near) = match (on(a), on(z)) {
            (true, false) => (z, a),
            (false, true) => (a, z),
            _ => continue,
        };
        let d = vec(far, near);
        let keeps = |straight: &bool| {
            let p = path45(far, to, *straight);
            let e = vec(p[0], *p.get(1).unwrap_or(&p[0]));
            cross(d, e).abs() <= 1e-6 * d.0.hypot(d.1) * e.0.hypot(e.1) && dot(d, e) > 0.0
        };
        let tidy = d.0 == 0.0 || d.1 == 0.0 || (d.0.abs() - d.1.abs()).abs() <= NEAR;
        let path = match [false, true].into_iter().find(keeps) {
            _ if !tidy => vec![far, to],
            Some(straight) => path45(far, to, straight),
            None => path45(far, to, false),
        };
        out.remove.push(*i);
        out.pieces.push(piece(t, path));
    }
    Some(out)
}
/// The board items of a drag, for the preview. The first pieces take the place of the removed tracks.
pub(super) fn ghost(b: &Board, s: &Slide) -> Board {
    let mut out = Board {
        layers: b.layers.clone(),
        ..Default::default()
    };
    if let Some((id, by)) = s.via
        && let Some(v) = b.vias.get(&id)
    {
        let mut v = v.clone();
        v.at = v.at + by;
        out.vias.insert(id, v);
    }
    let new = s
        .pieces
        .iter()
        .flat_map(|p| p.path.windows(2).map(move |w| (p, w)));
    let mut ids = s.remove.iter().copied();
    // The dragged track keeps its id, so it stays marked as selected.
    let own = s.main.and_then(|m| Some((m, ids.next()?)));
    for (p, w) in new {
        let track = Track {
            net: p.net.clone(),
            layer: p.layer,
            width: p.width,
            seg: Seg::Line { a: w[0], b: w[1] },
            locked: false,
        };
        let id = own.filter(|(m, _)| *m == (w[0], w[1])).map(|m| m.1);
        // The default id is 0, not a new one.
        let id = id.or_else(|| ids.next()).or(Some(TrackId::new()));
        out.tracks.extend(id.map(|id| (id, track)));
    }
    for id in ids {
        // Hidden on the board: a point at the start of what took its place.
        if let Some((mut t, p)) = b.tracks.get(&id).cloned().zip(s.pieces.first()) {
            t.seg = Seg::Line {
                a: p.path[0],
                b: p.path[0],
            };
            out.tracks.insert(id, t);
        }
    }
    out
}

/// A place where copper of one net meets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Joint {
    Pad(FootprintId, usize),
    Via(ViaId),
    At(LayerId, Pt),
}
/// The connection a new track from `from` to `to` makes needless: a chain of tracks and vias between the two that
/// nothing else hangs on. `drawn` was drawn just now and is not looked at. The pieces are what stays of cut tracks.
pub fn replaced(
    b: &Board,
    net: &NetName,
    from: (LayerId, Pt),
    to: (LayerId, Pt),
    drawn: &[Item],
) -> Option<(Vec<Item>, Vec<Piece>)> {
    let own = Some(net);
    let old: Vec<(&TrackId, &Track)> = (b.tracks.iter())
        .filter(|(id, t)| t.net.as_ref() == own && !drawn.contains(&Item::Track(**id)))
        .collect();
    let vias: Vec<_> = (b.vias.iter())
        .filter(|(id, v)| v.net.as_ref() == own && !drawn.contains(&Item::Via(**id)))
        .collect();
    let mut pads = Vec::new();
    for (id, f) in &b.footprints {
        for (i, p) in f.footprint.pads.iter().enumerate() {
            if f.nets.get(&p.number) == own {
                pads.push((Joint::Pad(*id, i), f, p, pad_ring(f, p)));
            }
        }
    }
    let joint = |l: LayerId, q: Pt| {
        let pad = pads
            .iter()
            .find(|(_, f, p, r)| on_layer(f, p, l) && in_pad(q, r, 0.0));
        if let Some((j, ..)) = pad {
            return *j;
        }
        let on = |v: &&(&ViaId, &Via)| spans(v.1, l) && dist(v.1.at, q) <= v.1.size.0 as f64 / 2.0;
        match vias.iter().find(on) {
            Some((id, _)) => Joint::Via(**id),
            None => Joint::At(l, q),
        }
    };
    let (start, goal) = (joint(from.0, from.1), joint(to.0, to.1));
    if start == goal {
        return None;
    }
    // Every track, cut where another one or the new one meets it.
    let mut cuts: Vec<(LayerId, Pt)> = vec![from, to];
    cuts.extend(old.iter().flat_map(|(_, t)| ends(t).map(|q| (t.layer, q))));
    cuts.extend(vias.iter().flat_map(|(_, v)| {
        b.layers
            .iter()
            .filter(|l| spans(v, l.id))
            .map(|l| (l.id, v.at))
    }));
    let mut parts: Vec<(TrackId, Pt, Pt)> = Vec::new();
    for (id, t) in &old {
        let [a, z] = ends(t);
        let mut at = vec![(0.0, a), (dist(a, z), z)];
        if line(t).is_some() {
            let inside = cuts.iter().filter(|(l, q)| {
                *l == t.layer
                    && dist(*q, a) > NEAR
                    && dist(*q, z) > NEAR
                    && dist_pt_seg(*q, a, z) <= NEAR
            });
            at.extend(inside.map(|(_, q)| (dist(a, *q), *q)));
        }
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        at.dedup_by(|a, b| (a.0 - b.0).abs() <= NEAR);
        parts.extend(at.windows(2).map(|w| (**id, w[0].1, w[1].1)));
    }
    let layer = |id: &TrackId| b.tracks.get(id).map(|t| t.layer);
    let mut near: BTreeMap<Joint, Vec<(usize, Joint)>> = BTreeMap::new();
    for (i, (id, a, z)) in parts.iter().enumerate() {
        let l = layer(id)?;
        let (a, z) = (joint(l, *a), joint(l, *z));
        if a != z {
            near.entry(a).or_default().push((i, z));
            near.entry(z).or_default().push((i, a));
        }
    }
    let mut came: BTreeMap<Joint, (usize, Joint)> = BTreeMap::new();
    let mut queue = VecDeque::from([start]);
    while let Some(j) = queue.pop_front() {
        for (i, k) in near.get(&j).into_iter().flatten() {
            if *k != start && !came.contains_key(k) {
                came.insert(*k, (*i, j));
                queue.push_back(*k);
            }
        }
    }
    // Copper areas hang on vias without a track.
    let poured = b
        .zones
        .values()
        .any(|z| !super::is_teardrop(z) && z.net.as_ref() == own);
    let (mut way, mut gone) = (BTreeSet::new(), Vec::new());
    let mut j = goal;
    while j != start {
        let (i, k) = *came.get(&j)?;
        way.insert(i);
        if k != start {
            let busy = near.get(&k).map_or(0, Vec::len) > 2;
            match k {
                Joint::Pad(..) => return None,
                Joint::Via(_) if poured => return None,
                _ if busy => return None,
                Joint::Via(id) => gone.push(Item::Via(id)),
                Joint::At(..) => {}
            }
        }
        j = k;
    }
    let mut out: BTreeSet<TrackId> = BTreeSet::new();
    for i in &way {
        out.insert(parts[*i].0);
    }
    let locked = |i: &Item| matches!(i, Item::Via(id) if b.vias.get(id).is_some_and(|v| v.locked));
    if out
        .iter()
        .any(|id| b.tracks.get(id).is_none_or(|t| t.locked))
        || gone.iter().any(locked)
    {
        return None;
    }
    let rest = parts
        .iter()
        .enumerate()
        .filter(|(i, p)| out.contains(&p.0) && !way.contains(i));
    let rest = rest.filter_map(|(_, (id, a, z))| Some(piece(b.tracks.get(id)?, vec![*a, *z])));
    let rest = rest.collect();
    gone.extend(out.into_iter().map(Item::Track));
    Some((gone, rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(v: (f64, f64)) -> Pt {
        Pt::mm(v.0, v.1)
    }
    fn n(s: &str) -> Option<NetName> {
        Some(NetName(s.into()))
    }
    fn track(net: &str, a: (f64, f64), b: (f64, f64)) -> Track {
        Track {
            net: n(net),
            layer: F_CU,
            width: Nm::mm(0.2),
            seg: Seg::Line { a: p(a), b: p(b) },
            locked: false,
        }
    }
    /// Pads of net A at the places, tracks of net A between the points.
    fn board(pads: &[(f64, f64)], path: &[(f64, f64)]) -> Board {
        let mut b = Board::default();
        for (i, at) in pads.iter().enumerate() {
            let pad = Pad {
                margin: Default::default(),
                number: "1".into(),
                at: Pt::default(),
                rot: Angle(0),
                size: Pt::mm(1.0, 1.0),
                shape: PadShape::Rect,
                drill: None,
                layers: vec![F_CU],
            };
            let f = Placed {
                symbol: None,
                designator: format!("R{i}"),
                footprint: Footprint {
                    pads: vec![pad],
                    ..Default::default()
                },
                at: p(*at),
                rot: Angle(0),
                back: false,
                locked: false,
                nets: [("1".to_string(), NetName("A".into()))].into(),
            };
            b.footprints.insert(FootprintId(i as u128), f);
        }
        for (i, w) in path.windows(2).enumerate() {
            b.tracks.insert(TrackId(i as u128), track("A", w[0], w[1]));
        }
        b.layers = [F_CU, B_CU]
            .map(|id| Layer {
                id,
                name: String::new(),
                kind: LayerKind::Copper,
                thickness: Nm(35_000),
                epsilon_r: None,
            })
            .to_vec();
        b
    }
    fn paths(s: &Slide) -> Vec<Vec<Pt>> {
        s.pieces.iter().map(|q| q.path.clone()).collect()
    }
    fn slide(b: &Board, id: u128, at: (f64, f64), by: (f64, f64)) -> Slide {
        slide_track(b, TrackId(id), p(at), p(by)).unwrap()
    }
    #[test]
    fn a_track_between_pads_gets_two_sloping_ends() {
        let b = board(&[(0., 0.), (10., 0.)], &[(0., 0.), (10., 0.)]);
        // Only the part of the drag across the track counts.
        let s = slide(&b, 0, (5., 0.), (3., 2.));
        assert_eq!(
            paths(&s),
            [[(0., 0.), (2., 2.), (8., 2.), (10., 0.)].map(p)]
        );
        assert_eq!(s.main, Some((p((2., 2.)), p((8., 2.)))));
        // Without the room for slopes it goes straight across.
        let s = slide(&b, 0, (5., 0.), (0., 7.));
        assert_eq!(
            paths(&s),
            [[(0., 0.), (0., 7.), (10., 7.), (10., 0.)].map(p)]
        );
    }
    #[test]
    fn neighbours_keep_their_direction() {
        let path = [(0., 0.), (3., 3.), (9., 3.), (9., 9.)];
        let b = board(&[(0., 0.), (9., 9.)], &path);
        let s = slide(&b, 1, (6., 3.), (0., 2.));
        assert_eq!(paths(&s), [[(0., 0.), (5., 5.), (9., 5.), (9., 9.)].map(p)]);
        assert_eq!(s.remove.len(), 3);
        // Past the end of the sloping neighbour that one is gone, and a new piece starts there.
        let s = slide(&b, 1, (6., 3.), (0., -5.));
        assert_eq!(
            paths(&s),
            [[(0., 0.), (2., -2.), (9., -2.), (9., 9.)].map(p)]
        );
        // Two slopes that meet stop the drag.
        let b = board(&[], &[(0., 0.), (3., 3.), (7., 3.), (10., 0.)]);
        let s = slide(&b, 1, (5., 3.), (0., 9.));
        let top = s.main.unwrap().0;
        assert!(
            top.y > Pt::mm(0., 4.9).y && top.y <= Pt::mm(0., 5.0).y,
            "{top:?}"
        );
    }
    #[test]
    fn a_branch_and_a_pad_on_the_way_stay_connected() {
        let mut b = board(&[(0., 0.), (6., 0.), (12., 0.)], &[(0., 0.), (12., 0.)]);
        b.tracks.insert(TrackId(8), track("A", (9., 0.), (9., -4.)));
        let s = slide(&b, 0, (8., 0.), (0., 1.));
        let want = [
            [(6., 0.), (7., 1.), (11., 1.), (12., 0.)].map(p).to_vec(),
            [(0., 0.), (6., 0.)].map(p).to_vec(),
            [(9., -4.), (9., 1.)].map(p).to_vec(),
        ];
        assert_eq!(paths(&s), want);
        // A locked track is not dragged.
        b.tracks.get_mut(&TrackId(0)).unwrap().locked = true;
        assert_eq!(slide_track(&b, TrackId(0), p((8., 0.)), p((0., 1.))), None);
    }
    #[test]
    fn tracks_follow_a_via() {
        let mut b = board(&[], &[(0., 0.), (5., 0.)]);
        let mut back = track("A", (5., 0.), (9., 4.));
        back.layer = B_CU;
        b.tracks.insert(TrackId(5), back);
        let via = Via {
            net: n("A"),
            at: p((5., 0.)),
            size: Nm::mm(0.8),
            drill: Nm::mm(0.4),
            from: F_CU,
            to: B_CU,
            locked: false,
        };
        b.vias.insert(ViaId(1), via);
        let s = slide_via(&b, ViaId(1), p((1., 1.))).unwrap();
        let want = [
            [(0., 0.), (5., 0.), (6., 1.)].map(p).to_vec(),
            [(9., 4.), (6., 1.)].map(p).to_vec(),
        ];
        assert_eq!(paths(&s), want);
        let g = ghost(&b, &s);
        assert_eq!((g.tracks.len(), g.vias[&ViaId(1)].at), (3, p((6., 1.))));
    }
    #[test]
    fn a_new_way_replaces_the_old_one_only_when_nothing_hangs_on_it() {
        let net = NetName("A".into());
        let path = [(0., 0.), (5., 0.), (5., 5.), (10., 5.)];
        let mut b = board(&[(0., 0.), (10., 5.)], &path);
        let find = |b: &Board, a, z| replaced(b, &net, (F_CU, p(a)), (F_CU, p(z)), &[]);
        let (gone, rest) = find(&b, (0., 0.), (10., 5.)).unwrap();
        assert_eq!((gone.len(), rest.len()), (3, 0));
        // From the middle of a track to the middle of another: both keep their outer half.
        let (gone, rest) = find(&b, (3., 0.), (7., 5.)).unwrap();
        assert_eq!(gone.len(), 3);
        let rest: Vec<_> = rest.into_iter().map(|q| q.path).collect();
        assert_eq!(
            rest,
            [[(0., 0.), (3., 0.)].map(p), [(7., 5.), (10., 5.)].map(p)]
        );
        // Nothing is there yet, or something else needs the old way.
        assert_eq!(find(&b, (0., 0.), (20., 0.)), None);
        b.tracks.insert(TrackId(9), track("A", (5., 2.), (8., 2.)));
        assert_eq!(find(&b, (0., 0.), (10., 5.)), None);
        b.tracks.remove(&TrackId(9));
        b.tracks.get_mut(&TrackId(1)).unwrap().locked = true;
        assert_eq!(find(&b, (0., 0.), (10., 5.)), None);
    }
}
