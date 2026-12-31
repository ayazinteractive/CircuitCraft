//! Dragging tracks and vias together with what hangs on them, and the old way a new track replaces.
use super::geometry::{in_pad, on_layer, pad_ring, path45, seg_pts, spans, to_board};
use cc_geom::{dist, dist_pt_seg, in_ring};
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
/// The point of a–z next to the line c–d, and how far that line is from it. An end of a–z wins a tie.
fn nearest((a, z): (Pt, Pt), (c, d): (Pt, Pt)) -> (f64, Pt) {
    let (v, w) = (vec(a, z), vec(c, d));
    let long = dot(v, v);
    let foot = |q: Pt| {
        let k = if long > 0.0 {
            dot(vec(a, q), v) / long
        } else {
            0.0
        };
        let p = go(a, v, k.clamp(0.0, 1.0));
        (dist(p, q), p)
    };
    let turn = cross(v, w);
    let (k, m) = (cross(vec(a, c), w) / turn, cross(vec(a, c), v) / turn);
    let meet = (turn != 0.0 && (0.0..=1.0).contains(&k) && (0.0..=1.0).contains(&m))
        .then(|| (0.0, go(a, v, k)));
    let ends = [a, z].map(|q| (dist_pt_seg(q, c, d), q));
    let all = ends.into_iter().chain([foot(c), foot(d)]).chain(meet);
    all.reduce(|x, y| if y.0 < x.0 { y } else { x })
        .unwrap_or((f64::MAX, a))
}
/// Where the pad touches the line a–z that is `reach` wide to each side.
fn on_pad(f: &Placed, p: &Pad, line: (Pt, Pt), reach: f64) -> Option<Pt> {
    let c = to_board(f, p.at);
    let (off, foot) = nearest(line, (c, c));
    if !matches!(p.shape, PadShape::Polygon(_))
        && off > dist(p.size, Pt::default()) / 2.0 + reach + NEAR
    {
        return None;
    }
    let r = pad_ring(f, p);
    if let Some(q) = [line.0, line.1, foot].into_iter().find(|q| in_ring(*q, &r)) {
        return Some(q);
    }
    let sides = (0..r.len()).map(|i| nearest(line, (r[i], r[(i + 1) % r.len()])));
    let best = sides.min_by(|x, y| x.0.total_cmp(&y.0))?;
    (best.0 <= reach).then_some(best.1)
}
/// Where the via touches the line; an end that is on the via counts first.
fn on_via(v: &Via, line: (Pt, Pt), reach: f64) -> Option<Pt> {
    let r = v.size.0 as f64 / 2.0;
    let end = [line.0, line.1].into_iter().find(|q| dist(v.at, *q) <= r);
    let (off, foot) = nearest(line, (v.at, v.at));
    end.or((off <= r + reach).then_some(foot))
}
fn half(t: &Track) -> f64 {
    t.width.0 as f64 / 2.0
}
/// Where a track touches the line.
fn on_track(o: &Track, line: (Pt, Pt), reach: f64) -> Option<Pt> {
    let reach = reach + half(o);
    let apart = |a: Nm, z: Nm, c: Nm, d: Nm| {
        (a.min(z).0 - c.max(d).0).max(c.min(d).0 - a.max(z).0) as f64 > reach
    };
    let near = |c: Pt, d: Pt| {
        let (a, z) = line;
        !apart(a.x, z.x, c.x, d.x) && !apart(a.y, z.y, c.y, d.y)
    };
    let best = match o.seg {
        Seg::Line { a, b } => near(a, b).then(|| nearest(line, (a, b)))?,
        Seg::Arc { .. } => seg_pts(&o.seg)
            .windows(2)
            .filter(|w| near(w[0], w[1]))
            .map(|w| nearest(line, (w[0], w[1])))
            .min_by(|x, y| x.0.total_cmp(&y.0))?,
    };
    (best.0 <= reach).then_some(best.1)
}
/// Every place where other copper of its net touches the middle line of a track, with the track that does it.
type Touch<'a> = (Pt, Option<(TrackId, &'a Track)>);
fn touching<'a>(b: &'a Board, id: TrackId, t: &Track, line: (Pt, Pt)) -> Vec<Touch<'a>> {
    let r = half(t);
    let tracks = b
        .tracks
        .iter()
        .filter(|(i, o)| **i != id && o.layer == t.layer);
    let tracks = tracks.filter_map(|(i, o)| {
        let q = on_track(o, line, r)?;
        (o.net == t.net).then_some((q, Some((*i, o))))
    });
    let vias = b
        .vias
        .values()
        .filter(|v| spans(v, t.layer) && v.net == t.net);
    let vias = vias.filter_map(|v| Some((on_via(v, line, r)?, None)));
    let pads = b.footprints.values().flat_map(|f| {
        let own = f.footprint.pads.iter();
        let own =
            own.filter(|p| on_layer(f, p, t.layer) && f.nets.get(&p.number) == t.net.as_ref());
        own.filter_map(move |p| Some((on_pad(f, p, line, r)?, None)))
    });
    tracks.chain(vias).chain(pads).collect()
}
/// The place next to `q` on the way to `far` where other copper touches the track, or `far`.
fn stop(b: &Board, id: TrackId, t: &Track, (q, far): (Pt, Pt), skip: impl Fn(Pt) -> bool) -> Pt {
    let all = touching(b, id, t, (q, far)).into_iter().map(|x| x.0);
    let all = all.filter(|p| dist(*p, q) > NEAR && !skip(*p));
    all.chain([far])
        .min_by(|x, y| dist(*x, q).total_cmp(&dist(*y, q)))
        .unwrap_or(far)
}
/// The end of a track at `q` that is drawn on when `q` moves, and its other end.
fn follows(o: &Track, q: Pt) -> Option<(Pt, Pt)> {
    let (a, z) = line(o).filter(|_| !o.locked)?;
    [(a, z), (z, a)].into_iter().find(|e| dist(e.0, q) <= NEAR)
}

/// One end of a dragged segment.
enum End<'a> {
    /// Nothing is there: it moves along.
    Loose,
    /// It hangs on a pad, a via or several tracks: a new piece at 45° joins it.
    Fixed,
    /// A single track goes on from here; it is made longer or shorter, down to the first place where something else
    /// touches it (the last point). The one before is its other end.
    Next(TrackId, &'a Track, Pt, Pt),
}
fn end<'a>(b: &'a Board, t: &Track, q: Pt, all: &[Touch<'a>]) -> End<'a> {
    let mut here = all.iter().filter(|x| dist(x.0, q) <= NEAR);
    match (here.next(), here.next()) {
        (None, _) => {
            let mut fills = b.zones.values().filter(|z| z.net == t.net && !z.keepout);
            let poured = fills.any(|z| {
                let mut on = z.fill.iter().filter(|x| *x.0 == t.layer).flat_map(|x| x.1);
                on.any(|p| in_ring(q, &p.outer) && !p.holes.iter().any(|h| in_ring(q, h)))
            });
            if poured { End::Fixed } else { End::Loose }
        }
        (Some((_, Some((i, o)))), None) => match follows(o, q) {
            Some((near, far)) if near == q => {
                End::Next(*i, o, far, stop(b, *i, o, (q, far), |_| false))
            }
            _ => End::Fixed,
        },
        _ => End::Fixed,
    }
}

/// Moves a track sideways by the part of `by` across it. Its own direction and those of its neighbours stay.
pub fn slide_track(b: &Board, id: TrackId, at: Pt, by: Pt) -> Option<Slide> {
    let t = b.tracks.get(&id).filter(|t| !t.locked)?;
    let whole = line(t)?;
    let all = touching(b, id, t, whole);
    // What cannot be drawn on holds the track where it touches; only the part around `at` is dragged.
    let along = |q: Pt| dot(vec(whole.0, q), vec(whole.0, whole.1));
    let (mut a, mut z) = whole;
    for (q, o) in &all {
        if o.is_some_and(|(_, o)| follows(o, *q).is_some()) {
            continue;
        }
        if along(*q) <= along(at) && along(*q) > along(a) {
            a = *q;
        } else if along(*q) > along(at) && along(*q) < along(z) {
            z = *q;
        }
    }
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
            end(b, t, q, &all)
        } else {
            End::Fixed
        };
        (q, dir, e)
    });
    // Tracks that end somewhere along this one are drawn on to it.
    let mut hang = Vec::new();
    for (p, o) in &all {
        let Some((i, o)) = *o else { continue };
        let k = dot(vec(a, *p), d);
        if let Some((q, far)) = follows(o, *p)
            && k > NEAR
            && k < long - NEAR
        {
            hang.push((i, o, q, far, stop(b, i, o, (q, far), |_| false)));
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
        let mut rest = Vec::new();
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
                End::Next(i, o, far, stop) => {
                    let v = vec(*far, *q);
                    match meet(*far, v) {
                        Some((x, _)) => {
                            out.remove.push(*i);
                            // A straight track is not cut where something touches it.
                            if dot(vec(*stop, x), v) > 0.0 {
                                (vec![*far, x], Some(*o))
                            } else {
                                rest.push(piece(o, vec![*far, *stop]));
                                (join(*stop), None)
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
        let on = |p: Pt| dot(vec(x, p), d) >= 0.0 && dot(vec(p, y), d) >= 0.0;
        for (i, o, q, far, stop) in &hang {
            if out.remove.contains(i) {
                continue;
            }
            let foot = go(*q, n, off);
            let v = vec(*far, *q);
            match meet(*far, v).filter(|(x, _)| dot(vec(*stop, *x), v) > 0.0 && on(*x)) {
                Some((x, _)) => {
                    out.remove.push(*i);
                    out.pieces.push(piece(o, vec![*far, x]));
                }
                // It cannot reach the new place in its direction: a piece straight across joins them.
                None if on(foot) => out.pieces.push(piece(o, vec![*q, foot])),
                None => return None,
            }
        }
        out.pieces.append(&mut rest);
        merge(&mut out.pieces);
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

/// The nets of a differential pair by name: `USB_P` and `USB_N`, `D+` and `D-`.
fn mates(a: &NetName, b: &NetName) -> bool {
    let split = |n: &NetName| {
        let mut c = n.0.chars();
        let last = c.next_back()?;
        // A letter counts only on its own, not at the end of a word such as `AMP`.
        let own = !last.is_alphabetic() || !c.as_str().ends_with(char::is_alphabetic);
        own.then(|| (c.as_str().to_owned(), last.to_ascii_uppercase()))
    };
    let (Some((x, i)), Some((y, k))) = (split(a), split(b)) else {
        return false;
    };
    x == y && matches!((i, k), ('P', 'N') | ('N', 'P') | ('+', '-') | ('-', '+'))
}
/// As `slide_track`; the track of the other net of a differential pair that runs beside it moves as far.
/// `pairs`: the pairs the design rules name.
pub fn slide_pair(
    b: &Board,
    id: TrackId,
    at: Pt,
    by: Pt,
    pairs: &[(NetName, NetName)],
) -> Option<Slide> {
    let first = slide_track(b, id, at, by)?;
    let beside = || -> Option<(TrackId, Pt)> {
        let t = b.tracks.get(&id)?;
        let (net, (a, z)) = (t.net.as_ref()?, line(t)?);
        let d = vec(a, z);
        let long = d.0.hypot(d.1);
        let near = |(i, o): (&TrackId, &Track)| {
            let other = o.net.as_ref()?;
            let named = pairs
                .iter()
                .any(|p| (&p.0, &p.1) == (net, other) || (&p.0, &p.1) == (other, net));
            if o.layer != t.layer || o.locked || !(named || mates(net, other)) {
                return None;
            }
            let (c, e) = line(o)?;
            let w = vec(c, e);
            let foot = nearest((c, e), (at, at)).1;
            let v = vec(at, foot);
            // Parallel, and beside this place.
            let level = cross(d, w).abs() <= 1e-3 * long * w.0.hypot(w.1);
            let square = dot(d, v).abs() <= 1e-2 * long * v.0.hypot(v.1) + long * NEAR;
            let gap = dist(at, foot) - half(t) - half(o);
            (level && square && gap <= half(t).max(half(o)) * 6.0).then_some((gap, *i, foot))
        };
        let all = b.tracks.iter().filter_map(near);
        all.min_by(|x, y| x.0.total_cmp(&y.0)).map(|x| (x.1, x.2))
    };
    let Some((mate, there)) = beside() else {
        return Some(first);
    };
    // A track may stop early between its neighbours: both go as far as the one that stops first.
    let went = |s: &Slide, id: TrackId| {
        let (a, z) = b.tracks.get(&id).and_then(line)?;
        let (d, v) = (vec(a, z), vec(a, s.main?.0));
        let k = cross(d, v) / dot(d, d);
        Some(Pt::new((-d.1 * k).round() as i64, (d.0 * k).round() as i64))
    };
    let mut one = first;
    let far = went(&one, id)?;
    let mut two = slide_track(b, mate, there, far)?;
    let less = went(&two, mate)?;
    if dist(less, far) > 2.0 * NEAR {
        one = slide_track(b, id, at, less)?;
        let last = went(&one, id)?;
        two = slide_track(b, mate, there, last)?;
    }
    one.remove.append(&mut two.remove);
    one.pieces.append(&mut two.pieces);
    Some(one)
}

/// Moves a via; the tracks on it follow with their first direction kept. What cannot follow gets a piece to the new place.
pub fn slide_via(b: &Board, id: ViaId, by: Pt) -> Option<Slide> {
    let v = b.vias.get(&id).filter(|v| !v.locked)?;
    let to = v.at + by;
    let r = v.size.0 as f64 / 2.0;
    let mut out = Slide {
        via: Some((id, by)),
        ..Default::default()
    };
    let mut stubs = Vec::new();
    let tracks = b.tracks.iter().filter(|(_, t)| spans(v, t.layer));
    for (i, t) in tracks {
        let pts = seg_pts(&t.seg);
        let touch = pts.windows(2).map(|w| nearest((w[0], w[1]), (v.at, v.at)));
        let Some((off, c)) = touch.min_by(|x, y| x.0.total_cmp(&y.0)) else {
            continue;
        };
        if off > r + half(t) || t.net != v.net {
            continue;
        }
        let on = |q: Pt| dist(q, v.at) <= r;
        // The parts that follow, each from its far end to the via.
        let parts = match line(t).filter(|_| !t.locked) {
            Some((a, z)) => match (on(a) || c == a, on(z) || c == z) {
                (true, false) => vec![(z, a)],
                (false, true) => vec![(a, z)],
                (false, false) => vec![(a, c), (z, c)],
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        if parts.is_empty() {
            if !on_seg(&pts, to, r + half(t)) {
                stubs.push(piece(t, path45(c, to, false)));
            }
            continue;
        }
        out.remove.push(*i);
        for (end, near) in parts {
            let far = stop(b, *i, t, (near, end), on);
            let d = vec(end, near);
            let keeps = |straight: &bool| {
                let p = path45(far, to, *straight);
                let e = vec(p[0], *p.get(1).unwrap_or(&p[0]));
                cross(d, e).abs() <= 1e-6 * d.0.hypot(d.1) * e.0.hypot(e.1) && dot(d, e) > 0.0
            };
            let tidy = d.0 == 0.0 || d.1 == 0.0 || (d.0.abs() - d.1.abs()).abs() <= NEAR;
            let straight = [false, true].into_iter().find(keeps);
            let mut path = match straight {
                _ if !tidy => vec![far, to],
                Some(straight) => path45(far, to, straight),
                None => path45(far, to, false),
            };
            // A straight track is not cut where something touches it.
            if tidy && straight.is_some() {
                path[0] = end;
            } else {
                stubs.push(piece(t, vec![end, far]));
            }
            out.pieces.push(piece(t, path));
        }
    }
    let stub = |layer: LayerId, from: Pt| Piece {
        layer,
        net: v.net.clone(),
        width: (out.pieces.iter().find(|p| p.layer == layer)).map_or(v.drill, |p| p.width),
        path: path45(from, to, false),
    };
    for f in b.footprints.values() {
        for p in &f.footprint.pads {
            let mut layers = b.layers.iter().map(|l| l.id).filter(|l| spans(v, *l));
            if f.nets.get(&p.number) == v.net.as_ref()
                && on_pad(f, p, (v.at, v.at), r).is_some()
                && on_pad(f, p, (to, to), r).is_none()
                && let Some(l) = layers.find(|l| on_layer(f, p, *l))
            {
                let c = to_board(f, p.at);
                let inside = in_pad(v.at, &pad_ring(f, p), 0.0);
                stubs.push(stub(l, if inside { v.at } else { c }));
            }
        }
    }
    for (_, o) in b.vias.iter().filter(|(i, o)| **i != id && o.net == v.net) {
        let reach = r + o.size.0 as f64 / 2.0;
        if (spans(o, v.from) || spans(v, o.from))
            && dist(o.at, v.at) <= reach
            && dist(o.at, to) > reach
        {
            let l = if spans(o, v.from) { v.from } else { o.from };
            stubs.push(stub(l, o.at));
        }
    }
    out.pieces.append(&mut stubs);
    merge(&mut out.pieces);
    Some(out)
}
/// Takes off the ends of pieces that lie on another one: tracks that run together would double with every drag.
fn merge(all: &mut Vec<Piece>) {
    for i in 0..all.len() {
        let mut p = std::mem::take(&mut all[i].path);
        let covered = |a: Pt, z: Pt| {
            all.iter().any(|o| {
                let same = o.layer == all[i].layer && o.width >= all[i].width;
                let mut legs = o.path.windows(2);
                same && legs.any(|w| [a, z].iter().all(|q| dist_pt_seg(*q, w[0], w[1]) <= 1.0))
            })
        };
        while let [.., a, z] = p[..]
            && covered(a, z)
        {
            p.pop();
        }
        while let [a, z, ..] = p[..]
            && covered(a, z)
        {
            p.remove(0);
        }
        all[i].path = p;
    }
    all.retain(|p| p.path.len() > 1);
}
fn on_seg(pts: &[Pt], q: Pt, reach: f64) -> bool {
    pts.windows(2).any(|w| dist_pt_seg(q, w[0], w[1]) <= reach)
}
/// The copper of one net alone.
fn only(b: &Board, net: &NetName) -> Board {
    let own = Some(net);
    let mut out = Board {
        layers: b.layers.clone(),
        ..Default::default()
    };
    let tracks = b.tracks.iter().filter(|t| t.1.net.as_ref() == own);
    out.tracks = tracks.map(|(i, t)| (*i, t.clone())).collect();
    let vias = b.vias.iter().filter(|v| v.1.net.as_ref() == own);
    out.vias = vias.map(|(i, v)| (*i, v.clone())).collect();
    let zones = b.zones.iter().filter(|z| z.1.net.as_ref() == own);
    out.zones = zones.map(|(i, z)| (*i, z.clone())).collect();
    for (i, f) in b
        .footprints
        .iter()
        .filter(|f| f.1.nets.values().any(|n| n == net))
    {
        let mut f = f.clone();
        f.nets.retain(|_, n| n == net);
        out.footprints.insert(*i, f);
    }
    out
}
impl Slide {
    /// A net that lost a connection between two states of the board. Copper areas count as they were before: the edit
    /// itself makes them expire.
    pub fn cut(before: &Board, after: &Board) -> Option<NetName> {
        let mut nets = BTreeSet::new();
        for (x, y) in [(before, after), (after, before)] {
            let tracks = x.tracks.iter().filter(|(i, t)| y.tracks.get(i) != Some(t));
            nets.extend(tracks.filter_map(|(_, t)| t.net.clone()));
            let vias = x.vias.iter().filter(|(i, v)| y.vias.get(i) != Some(v));
            nets.extend(vias.filter_map(|(_, v)| v.net.clone()));
        }
        let open = |b: &Board| cc_net::ratsnest(b).len();
        nets.into_iter().find(|n| {
            let (old, mut new) = (only(before, n), only(after, n));
            new.zones = old.zones.clone();
            let left = open(&new);
            if left > open(&old) {
                return true;
            }
            // A new connection elsewhere can hide a lost one: then the old copper still joins two parts.
            let changed = old
                .tracks
                .iter()
                .filter(|(i, t)| new.tracks.get(i) != Some(t));
            let changed: Vec<_> = changed.map(|(_, t)| (TrackId::new(), t.clone())).collect();
            let moved = old.vias.iter().filter(|(i, v)| new.vias.get(i) != Some(v));
            let moved: Vec<_> = moved.map(|(_, v)| (ViaId::new(), v.clone())).collect();
            new.tracks.extend(changed);
            new.vias.extend(moved);
            open(&new) < left
        })
    }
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
    // A track also touches a pad or via that only its edge reaches.
    let joint = |l: LayerId, q: Pt, wide: f64| {
        let pad = pads
            .iter()
            .find(|(_, f, p, r)| on_layer(f, p, l) && in_pad(q, r, wide));
        if let Some((j, ..)) = pad {
            return *j;
        }
        let on = |v: &&(&ViaId, &Via)| {
            spans(v.1, l) && dist(v.1.at, q) <= v.1.size.0 as f64 / 2.0 + wide
        };
        match vias.iter().find(on) {
            Some((id, _)) => Joint::Via(**id),
            None => Joint::At(l, q),
        }
    };
    let (start, goal) = (joint(from.0, from.1, 0.0), joint(to.0, to.1, 0.0));
    if start == goal {
        return None;
    }
    // Every track, cut where another one or the new one meets it.
    let mut cuts: Vec<(LayerId, Pt)> = vec![from, to];
    cuts.extend(old.iter().flat_map(|(_, t)| ends(t).map(|q| (t.layer, q))));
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
            let own = pads.iter().filter(|(_, f, p, _)| on_layer(f, p, t.layer));
            let own = own.filter_map(|(_, f, p, _)| on_pad(f, p, (a, z), half(t)));
            let through = vias.iter().filter(|(_, v)| spans(v, t.layer));
            let through = through.filter_map(|(_, v)| on_via(v, (a, z), half(t)));
            at.extend(own.chain(through).map(|q| (dist(a, q), q)));
        }
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        at.dedup_by(|a, b| (a.0 - b.0).abs() <= NEAR);
        parts.extend(at.windows(2).map(|w| (**id, w[0].1, w[1].1)));
    }
    let mut near: BTreeMap<Joint, Vec<(usize, Joint)>> = BTreeMap::new();
    for (i, (id, a, z)) in parts.iter().enumerate() {
        let t = b.tracks.get(id)?;
        let (a, z) = (*a, *z);
        let (a, z) = (joint(t.layer, a, half(t)), joint(t.layer, z, half(t)));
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
    let rest: Vec<Piece> = rest.collect();
    gone.extend(out.into_iter().map(Item::Track));
    // Copper that only crosses or overlaps the old way hangs on it too: without the way, the net may fall in two, not
    // more.
    let mut left = only(b, net);
    let open = cc_net::ratsnest(&left).len();
    for i in &gone {
        match i {
            Item::Track(id) => drop(left.tracks.remove(id)),
            Item::Via(id) => drop(left.vias.remove(id)),
            _ => {}
        }
    }
    let kept = rest
        .iter()
        .flat_map(|p| p.path.windows(2).map(move |w| (p, w)));
    left.tracks.extend(kept.map(|(p, w)| {
        let seg = Seg::Line { a: w[0], b: w[1] };
        let t = Track {
            net: p.net.clone(),
            layer: p.layer,
            width: p.width,
            seg,
            locked: false,
        };
        (TrackId::new(), t)
    }));
    if cc_net::ratsnest(&left).len() > open + 1 {
        return None;
    }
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
                not_fitted: false,
                value: String::new(),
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
    fn both_tracks_of_a_pair_are_dragged() {
        let net = |t: &str| NetName(t.into());
        for (a, b, yes) in [
            ("USB_P", "USB_N", true),
            ("D-", "D+", true),
            ("USB_P", "USB_P", false),
            ("AMP", "AMN", false),
            ("A_P", "B_N", false),
        ] {
            assert_eq!(mates(&net(a), &net(b)), yes, "{a} {b}");
        }
        // Two tracks 0.4 mm apart with a corner at both ends.
        let lay = |b: &mut Board, name: &str, id: u128, y: f64| {
            let all = [(0., y - 5.), (0., y), (20., y), (20., y - 5.)];
            // The inner one turns earlier.
            let x = 0.4 - y;
            let all = [(x, 0.), (x, all[1].1), (20. - x, y), (20. - x, 0.)];
            for (i, w) in all.windows(2).enumerate() {
                b.tracks
                    .insert(TrackId(id + i as u128), track(name, w[0], w[1]));
            }
        };
        let mut b = Board::default();
        lay(&mut b, "D+", 0, 10.4);
        lay(&mut b, "D-", 10, 10.0);
        let gap = |s: &Slide| {
            let y = |net: &str| {
                let q = s.pieces.iter().find(|q| q.net == n(net)).unwrap();
                let legs = q.path.windows(2).filter(|w| w[0].y == w[1].y);
                legs.max_by_key(|w| (w[1].x.0 - w[0].x.0).abs()).unwrap()[0].y
            };
            (y("D+") - y("D-")).to_mm()
        };
        let drag = |id: u128, y: f64, by: f64, pairs: &[(NetName, NetName)]| {
            slide_pair(&b, TrackId(id), p((8., y)), p((0., by)), pairs).unwrap()
        };
        for (id, y) in [(1, 10.4), (11, 10.0)] {
            for by in [-2.0, 3.0] {
                let s = drag(id, y, by, &[]);
                assert!((gap(&s) - 0.4).abs() < 1e-5, "{s:?}");
                assert_eq!(s.pieces.len(), 2);
            }
        }
        // Other names need a rule; and a track that is far away stays.
        b.tracks
            .values_mut()
            .filter(|t| t.net == n("D-"))
            .for_each(|t| t.net = n("X"));
        let alone = |pairs: &[(NetName, NetName)]| {
            let s = slide_pair(&b, TrackId(1), p((8., 10.4)), p((0., 1.)), pairs).unwrap();
            s.pieces.iter().all(|q| q.net == n("D+"))
        };
        assert!(alone(&[]));
        assert!(!alone(&[(net("X"), net("D+"))]));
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
            finish: Default::default(),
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

    fn via(at: (f64, f64)) -> Via {
        Via {
            net: n("A"),
            at: p(at),
            size: Nm::mm(0.8),
            drill: Nm::mm(0.4),
            from: F_CU,
            to: B_CU,
            locked: false,
            finish: Default::default(),
        }
    }
    /// The board after the drag, as the commands leave it.
    fn done(b: &Board, s: &Slide) -> Board {
        let mut out = b.clone();
        for i in &s.remove {
            out.tracks.remove(i);
        }
        if let Some((id, by)) = s.via {
            let v = out.vias.get_mut(&id).unwrap();
            v.at = v.at + by;
        }
        for q in &s.pieces {
            for w in q.path.windows(2) {
                let t = Track {
                    net: q.net.clone(),
                    layer: q.layer,
                    width: q.width,
                    seg: Seg::Line { a: w[0], b: w[1] },
                    locked: false,
                };
                out.tracks.insert(TrackId::new(), t);
            }
        }
        out
    }
    /// Which copper that stays is connected, found by comparing everything with everything.
    fn groups(b: &Board, stays: &dyn Fn(&Item) -> bool) -> BTreeSet<Vec<String>> {
        type Copper = (String, bool, (u16, u16), Vec<Pt>, f64);
        let mut all: Vec<Copper> = Vec::new();
        for (i, t) in &b.tracks {
            let l = (t.layer.0, t.layer.0);
            all.push((
                format!("{i:?}"),
                stays(&Item::Track(*i)),
                l,
                cc_model::flatten(&t.seg),
                half(t),
            ));
        }
        for (i, v) in &b.vias {
            let l = (v.from.0, v.to.0);
            all.push((
                format!("{i:?}"),
                true,
                l,
                vec![v.at; 2],
                v.size.0 as f64 / 2.0,
            ));
        }
        for (i, f) in &b.footprints {
            for q in &f.footprint.pads {
                let mut r = pad_ring(f, q);
                r.push(r[0]);
                r.push(r[2]);
                all.push((format!("{i:?}"), true, (0, 0), r, 0.0));
            }
        }
        let touch = |x: &Copper, y: &Copper| {
            x.2.0 <= y.2.1
                && y.2.0 <= x.2.1
                && x.3.windows(2).any(|v| {
                    let mut w = y.3.windows(2);
                    w.any(|w| cc_geom::dist_seg_seg(v[0], v[1], w[0], w[1]) <= x.4 + y.4)
                })
        };
        let mut left: Vec<usize> = (0..all.len()).collect();
        let mut out = BTreeSet::new();
        while let Some(i) = left.pop() {
            let mut found = vec![i];
            let mut k = 0;
            while k < found.len() {
                let (yes, no) = left.iter().partition(|j| touch(&all[found[k]], &all[**j]));
                found.extend::<Vec<usize>>(yes);
                left = no;
                k += 1;
            }
            let names = found
                .iter()
                .filter(|i| all[**i].1)
                .map(|i| all[*i].0.clone());
            let mut names: Vec<_> = names.collect();
            names.sort();
            out.insert(names);
        }
        out
    }
    /// Is copper that both boards have in one piece before, and in several after?
    fn apart(old: &Board, new: &Board) -> bool {
        let stays =
            |i: &Item| matches!(i, Item::Track(t) if old.tracks.get(t) == new.tracks.get(t));
        let (old, new) = (groups(old, &stays), groups(new, &stays));
        old.iter()
            .any(|g| !g.is_empty() && !new.iter().any(|h| g.iter().all(|x| h.contains(x))))
    }
    #[test]
    fn a_drag_keeps_what_hangs_on_the_copper() {
        let check = |b: &Board, s: Slide| {
            let after = done(b, &s);
            assert_eq!(
                cc_net::ratsnest(&after).len(),
                cc_net::ratsnest(b).len(),
                "{s:?}"
            );
            assert_eq!(Slide::cut(b, &after), None);
        };
        // A via on the middle of a track, with a track on the back.
        let mut b = board(&[], &[(5., 5.), (25., 5.)]);
        let back = Track {
            layer: B_CU,
            ..track("A", (15., 5.), (15., 20.))
        };
        b.tracks.insert(TrackId(8), back);
        b.vias.insert(ViaId(1), via((15., 5.)));
        check(&b, slide_via(&b, ViaId(1), p((0., 2.))).unwrap());
        for t in b.tracks.values_mut() {
            t.locked = true;
        }
        check(&b, slide_via(&b, ViaId(1), p((3., 2.))).unwrap());
        // A branch on the neighbour that gets shorter.
        let mut b = board(&[], &[(26., 22.), (26., 14.), (30., 10.)]);
        b.tracks
            .insert(TrackId(8), track("A", (27., 13.), (10., 13.)));
        check(&b, slide(&b, 0, (26., 18.), (2., 0.)));
        // A locked branch, and an arc.
        let mut b = board(&[], &[(0., 0.), (20., 0.)]);
        b.tracks
            .insert(TrackId(8), track("A", (10., 0.), (10., 9.)));
        b.tracks.get_mut(&TrackId(8)).unwrap().locked = true;
        check(&b, slide(&b, 0, (5., 0.), (0., -2.)));
        let (a, mid, z) = (p((10., 0.)), p((13., 3.)), p((10., 6.)));
        b.tracks.get_mut(&TrackId(8)).unwrap().seg = Seg::Arc { a, mid, b: z };
        check(&b, slide(&b, 0, (5., 0.), (0., -2.)));
        // A pad beside the middle line.
        let b = board(&[(0., 0.), (5., 0.3), (10., 0.)], &[(0., 0.), (10., 0.)]);
        check(&b, slide(&b, 0, (3., 0.), (0., -3.)));
    }
    #[test]
    fn a_pad_under_the_old_track_keeps_it() {
        let net = NetName("A".into());
        for y in [0., 0.3, 0.55] {
            let b = board(&[(0., 0.), (5., y), (10., 0.)], &[(0., 0.), (10., 0.)]);
            let find = |a, z| replaced(&b, &net, (F_CU, p(a)), (F_CU, p(z)), &[]);
            assert_eq!(find((0., 0.), (10., 0.)), None);
            // Between two pads the piece goes, the rest stays.
            let (gone, rest) = find((0., 0.), (5., y)).unwrap();
            assert_eq!((gone.len(), rest.len()), (1, 1));
        }
        // Another track runs across the old one.
        let mut b = board(&[(0., 0.), (10., 0.)], &[(0., 0.), (10., 0.)]);
        b.tracks.insert(TrackId(8), track("A", (5., -3.), (5., 3.)));
        assert_eq!(
            replaced(&b, &net, (F_CU, p((0., 0.))), (F_CU, p((10., 0.))), &[]),
            None
        );
    }
    /// A routed net: pads, bends, tees, vias on ends and on the middle of tracks, locked pieces and arcs.
    fn routed(r: &mut dyn FnMut(u64) -> u64) -> Board {
        let spot = |r: &mut dyn FnMut(u64) -> u64| (r(24) as f64, r(24) as f64);
        let mut pads: Vec<_> = (0..3 + r(4)).map(|_| spot(r)).collect();
        for q in &mut pads {
            // Not always on the grid of the tracks.
            q.1 += r(3) as f64 * 0.2;
        }
        let mut b = board(&pads, &[]);
        let mut open: Vec<(LayerId, Pt)> = vec![(F_CU, p(pads[0]))];
        for i in 0..6 + r(8) {
            let (mut l, from) = open[r(open.len() as u64) as usize];
            let to = pads
                .get(1 + i as usize)
                .map_or_else(|| p(spot(r)), |q| p(*q));
            if i as usize + 1 >= pads.len() && r(2) == 0 {
                l = if l == F_CU { B_CU } else { F_CU };
                let v = Via {
                    at: from,
                    locked: r(8) == 0,
                    ..via((0., 0.))
                };
                b.vias.insert(ViaId::new(), v);
            }
            if l == B_CU && i as usize + 1 < pads.len() {
                continue;
            }
            for w in path45(from, to, r(2) == 0).windows(2) {
                let (a, z) = (w[0], w[1]);
                let seg = if r(8) == 0 {
                    let mid = go(a, vec(a, z), 0.5);
                    let mid = go(mid, (vec(a, z).1, -vec(a, z).0), 0.2);
                    Seg::Arc { a, mid, b: z }
                } else {
                    open.push((l, go(a, vec(a, z), 0.25 * (1 + r(3)) as f64)));
                    Seg::Line { a, b: z }
                };
                let width = Nm::mm([0.2, 0.2, 0.5][r(3) as usize]);
                let t = Track {
                    layer: l,
                    seg,
                    width,
                    locked: r(8) == 0,
                    ..track("A", (0., 0.), (0., 0.))
                };
                b.tracks.insert(TrackId::new(), t);
                open.push((l, z));
            }
        }
        b
    }
    #[test]
    fn random_drags_and_replacements_never_cut_in_silence() {
        let mut seed = 7u64;
        let mut r = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let (mut drags, mut refused, mut swaps, mut kept) = (0, 0, 0, 0);
        for _ in 0..700 {
            let mut b = routed(&mut r);
            for _ in 0..4 {
                let by = p(((r(41) as f64 - 20.) / 5., (r(41) as f64 - 20.) / 5.));
                let vias: Vec<_> = b.vias.keys().copied().collect();
                let tracks: Vec<_> = b.tracks.keys().copied().collect();
                let s = if !vias.is_empty() && r(3) == 0 {
                    slide_via(&b, vias[r(vias.len() as u64) as usize], by)
                } else {
                    let id = tracks[r(tracks.len() as u64) as usize];
                    let [a, z] = ends(&b.tracks[&id]);
                    slide_track(&b, id, go(a, vec(a, z), r(100) as f64 / 100.), by)
                };
                let Some(s) = s else { continue };
                let after = done(&b, &s);
                let cut = Slide::cut(&b, &after).is_some();
                let more = cc_net::ratsnest(&after).len() > cc_net::ratsnest(&b).len();
                assert!(cut || !(more || apart(&b, &after)), "{s:?}\n{b:?}");
                drags += 1;
                refused += usize::from(cut);
                if !cut {
                    b = after;
                }
            }
            // A new way between two ends of copper takes the place of the old one.
            let tracks: Vec<_> = b.tracks.values().cloned().collect();
            let mut pick = || {
                let t = &tracks[r(tracks.len() as u64) as usize];
                (t.layer, ends(t)[0])
            };
            let (from, to) = (pick(), pick());
            let net = NetName("A".into());
            let Some((gone, rest)) = replaced(&b, &net, from, to, &[]).filter(|_| from.0 == to.0)
            else {
                continue;
            };
            let mut s = Slide {
                pieces: rest,
                ..Default::default()
            };
            let mut after = b.clone();
            for i in gone {
                match i {
                    Item::Track(i) => s.remove.push(i),
                    Item::Via(i) => drop(after.vias.remove(&i)),
                    _ => unreachable!(),
                }
            }
            s.pieces.push(Piece {
                layer: from.0,
                net: n("A"),
                width: Nm::mm(0.2),
                path: path45(from.1, to.1, false),
            });
            let after = done(&after, &s);
            let cut = Slide::cut(&b, &after).is_some();
            let more = cc_net::ratsnest(&after).len() > cc_net::ratsnest(&b).len();
            assert!(cut || !more, "{s:?}\n{b:?}");
            swaps += 1;
            kept += usize::from(cut);
        }
        println!("{drags} drags, {refused} refused; {swaps} replaced, {kept} kept");
        assert!(
            drags > 2000 && refused * 1000 < drags,
            "{refused} of {drags}"
        );
        assert!(swaps > 50 && kept * 50 < swaps, "{kept} of {swaps}");
    }
    /// `cargo test -p cc-canvas --release drag_time -- --ignored --nocapture`
    #[test]
    #[ignore = "timing"]
    fn drag_time_with_20000_tracks_of_one_net() {
        let mut b = board(&[(0., 0.), (100., 0.)], &[]);
        for i in 0..20_000u32 {
            let (x, y) = (f64::from(i % 200), f64::from(i / 200));
            b.tracks
                .insert(TrackId(i.into()), track("A", (x, y), (x + 1., y)));
        }
        let t = std::time::Instant::now();
        let s = slide(&b, 10_050, (50.5, 50.), (0., 0.4));
        println!("a frame {:?}", t.elapsed());
        let after = done(&b, &s);
        let t = std::time::Instant::now();
        assert_eq!(Slide::cut(&b, &after), None);
        println!("the drop {:?}", t.elapsed());
    }
}
