//! Tracks that go on in the same direction become one, so that a part can be dragged often without leaving crumbs.
use super::{on_layer, on_pad};
use cc_geom::{dist, dist_pt_seg};
use cc_model::*;

/// Rounding to whole nanometres bends a sloping line by this much.
const NEAR: f64 = 3.0;

fn line(t: &Track) -> Option<(Pt, Pt)> {
    match t.seg {
        Seg::Line { a, b } if a != b && !t.locked => Some((a, b)),
        _ => None,
    }
}
/// The line that covers both, if they run in one direction and share a stretch or an end; `true` if only an end.
fn union((a, b): (Pt, Pt), (c, d): (Pt, Pt)) -> Option<((Pt, Pt), bool)> {
    let far = [(a, b), (c, d), (a, c), (a, d), (b, c), (b, d)];
    let all = far
        .into_iter()
        .max_by(|x, y| dist(x.0, x.1).total_cmp(&dist(y.0, y.1)))?;
    let straight = |q: &Pt| dist_pt_seg(*q, all.0, all.1) <= NEAR;
    let spare = dist(a, b) + dist(c, d) - dist(all.0, all.1);
    ([a, b, c, d].iter().all(straight) && spare >= -NEAR).then_some((all, spare <= NEAR))
}
/// Joins the tracks that are new or changed in `b` with those they run on or go on in. A place where a via, a pad or a third
/// track is stays an end: there both sides can still be moved on their own.
pub fn tidy(old: &Board, b: &mut Board) {
    let changed = |(id, t): (&TrackId, &Track)| (old.tracks.get(id) != Some(t)).then_some(*id);
    let mut todo: Vec<TrackId> = b.tracks.iter().filter_map(changed).collect();
    while let Some(id) = todo.pop() {
        let Some((t, own)) = b.tracks.get(&id).and_then(|t| Some((t, line(t)?))) else {
            continue;
        };
        let same = |o: &Track| (&o.net, o.layer, o.width) == (&t.net, t.layer, t.width);
        let end = |q: Pt| {
            let ends = b
                .tracks
                .values()
                .filter(|o| (&o.net, o.layer) == (&t.net, t.layer));
            let ends = ends.filter(|o| {
                let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = o.seg;
                dist(a, q) <= NEAR || dist(b, q) <= NEAR
            });
            let pad = |f: &Placed| {
                let own = |p: &&Pad| f.nets.get(&p.number) == t.net.as_ref() && t.net.is_some();
                let near = |p: &&Pad| {
                    let at = cc_geom::place(p.at, f.at, f.rot, f.back);
                    dist(at, q) <= (p.size.x.0 as f64).hypot(p.size.y.0 as f64)
                };
                let mut pads = f.footprint.pads.iter().filter(own).filter(near);
                pads.any(|p| on_layer(f, p, t.layer) && on_pad(f, p, q))
            };
            ends.count() > 2
                || b.vias
                    .values()
                    .any(|v| v.net == t.net && dist(v.at, q) <= NEAR)
                || b.footprints.values().any(pad)
        };
        let others = b.tracks.iter().filter(|(i, o)| **i != id && same(o));
        let found = others.into_iter().find_map(|(i, o)| {
            let other = line(o)?;
            let (all, only_end) = union(own, other)?;
            let meet = [own.0, own.1]
                .into_iter()
                .find(|q| dist(*q, other.0).min(dist(*q, other.1)) <= NEAR);
            (!only_end || !meet.is_some_and(end)).then_some((*i, all))
        });
        let Some((other, all)) = found else { continue };
        // The one that was there before keeps its id.
        let (keep, gone) = if old.tracks.contains_key(&other) {
            (other, id)
        } else {
            (id, other)
        };
        b.tracks.remove(&gone);
        if let Some(k) = b.tracks.get_mut(&keep) {
            k.seg = Seg::Line { a: all.0, b: all.1 };
        }
        todo.push(keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_straight_runs_without_a_branch_are_joined() {
        let track = |i: u128, a: (f64, f64), b: (f64, f64)| {
            let t = Track {
                net: Some(NetName("A".into())),
                layer: F_CU,
                width: Nm::mm(0.2),
                seg: Seg::Line {
                    a: Pt::mm(a.0, a.1),
                    b: Pt::mm(b.0, b.1),
                },
                locked: false,
            };
            (TrackId(i), t)
        };
        let run = |all: Vec<(TrackId, Track)>, old: usize, via: bool| {
            let mut b = Board::default();
            b.tracks.extend(all.iter().take(old).cloned());
            let was = b.clone();
            b.tracks.extend(all);
            if via {
                let v = Via {
                    net: Some(NetName("A".into())),
                    at: Pt::mm(1.0, 0.0),
                    size: Nm::mm(0.6),
                    drill: Nm::mm(0.3),
                    from: F_CU,
                    to: B_CU,
                    locked: false,
                    finish: Default::default(),
                };
                b.vias.insert(ViaId(1), v);
            }
            tidy(&was, &mut b);
            b.tracks
        };
        let row = || {
            vec![
                track(1, (0., 0.), (1., 0.)),
                track(2, (2., 0.), (1., 0.)),
                track(3, (2., 0.), (3., 0.)),
            ]
        };
        let one = run(row(), 1, false);
        assert_eq!(one.len(), 1);
        assert_eq!(long(&one[&TrackId(1)]), 3e6);
        assert_eq!(run(row(), 1, true).len(), 2, "a via between");
        assert_eq!(run(row(), 3, false).len(), 3, "nothing is new");
        // A corner, two on top of each other, a third track.
        let bent = vec![track(1, (0., 0.), (1., 0.)), track(2, (1., 0.), (2., 1.))];
        assert_eq!(run(bent, 0, false).len(), 2);
        let back = vec![track(1, (0., 0.), (2., 0.)), track(2, (3., 0.), (1., 0.))];
        let one = run(back, 1, true);
        assert_eq!((one.len(), long(&one[&TrackId(1)])), (1, 3e6));
        let mut fork = row();
        fork.push(track(4, (1., 0.), (1., 1.)));
        assert_eq!(run(fork, 0, false).len(), 3);
    }
    fn long(t: &Track) -> f64 {
        line(t).map_or(0.0, |(a, b)| dist(a, b))
    }
}
