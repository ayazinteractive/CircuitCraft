//! Two parallel tracks around one centre line.
use super::walk::{along, simplify};
use super::*;
use cc_geom::{dist_seg_seg, place};

/// A pad farther than this from the end of the path is not joined.
const REACH: f64 = 5_000_000.0;

pub fn pair(
    p: &Project,
    a: &NetName,
    b: &NetName,
    layer: LayerId,
    path: &[Pt],
) -> Result<Edit, String> {
    let bare = strip(p)?;
    if a == b {
        return Err("A pair needs two different nets".into());
    }
    let path = simplify(path);
    let (Some(&start), true) = (path.first(), path.len() > 1) else {
        return Err("The path needs at least two different points".into());
    };
    let drc = Drc::new(&bare);
    let (la, lb) = (
        drc.limits_for(Some(a), layer, start),
        drc.limits_for(Some(b), layer, start),
    );
    let rule = p.rules.values().find_map(|r| match &r.scope {
        Scope::Pair(x, y) if (x, y) == (a, b) || (x, y) == (b, a) => r.limits.pair_gap,
        _ => None,
    });
    let gap = rule.or(la.pair_gap.max(lb.pair_gap)).unwrap_or(Nm(200_000));
    for q in &path {
        let need = drc.need(Some(a), Some(b), *q);
        if gap < need {
            return Err(format!(
                "Pair gap {} mm is below the {} mm clearance of {} and {}: change one of the rules",
                gap.to_mm(),
                need.to_mm(),
                a.0,
                b.0
            ));
        }
    }
    let width = |l: &Limits| l.width.map_or(Nm(250_000), |w| w.1);
    let track = |net: &NetName, w| Track {
        net: Some(net.clone()),
        layer,
        width: w,
        seg: Seg::Line { a: start, b: start },
        locked: false,
    };
    let (ta, tb) = (track(a, width(&la)), track(b, width(&lb)));
    let build = |side: f64| -> Result<Edit, String> {
        // Rounding can take 2 nm off the gap; only then are the tracks set wider apart.
        for slack in 0..5 {
            let half = (gap.0 + slack) as f64 / 2.0;
            let off = [&ta, &tb].map(|t| (half + t.width.0 as f64 / 2.0).ceil());
            let (oa, ob) = (side * off[0], -side * off[1]);
            let (ma, mb) = (offset(&path, oa)?, offset(&path, ob)?);
            let near = |x: &[Pt], y: &[Pt]| {
                let all = x.windows(2).flat_map(|u| {
                    y.windows(2)
                        .map(move |v| dist_seg_seg(u[0], u[1], v[0], v[1]))
                });
                all.fold(f64::MAX, f64::min)
            };
            let copper = (ta.width.0 + tb.width.0) as f64 / 2.0;
            if slack < 4 && near(&ma, &mb) - copper < gap.0 as f64 {
                continue;
            }
            let (la, lb) = fans(&bare, (&ta, ma, oa), (&tb, mb, ob), &path)?;
            let tracks = [lines(&ta, &la), lines(&tb, &lb)].concat();
            return accept(
                &bare,
                Edit {
                    tracks,
                    ..Default::default()
                },
            );
        }
        Err("The path is too tight for a pair".into())
    };
    // On the wrong side the tracks cross on the way to the pads, or take the longer way.
    match (build(1.0), build(-1.0)) {
        (Ok(x), Ok(y)) => {
            let total = |e: &Edit| e.tracks.iter().map(|t| length(&t.seg)).sum::<f64>();
            Ok(if total(&y) < total(&x) { y } else { x })
        }
        (Ok(e), Err(_)) | (Err(_), Ok(e)) => Ok(e),
        (Err(x), Err(y)) => {
            // The side that does not cross names the real obstacle.
            let names = [(a, b), (b, a)].map(|(x, y)| format!(": {} and {}", x.0, y.0));
            let crossed = |e: &str| names.iter().any(|n| e.ends_with(n));
            Err(match (crossed(&x), crossed(&y)) {
                (true, true) => format!(
                    "{} and {} would cross: their pads are in opposite order at the two ends",
                    a.0, b.0
                ),
                (true, false) => y,
                _ => x,
            })
        }
    }
}

/// The path moved sideways by `d`, with mitred corners.
fn offset(path: &[Pt], d: f64) -> Result<Vec<Pt>, String> {
    let dir = |a: Pt, b: Pt| {
        let l = dist(a, b);
        ((b.x.0 - a.x.0) as f64 / l, (b.y.0 - a.y.0) as f64 / l)
    };
    let last = path.len() - 1;
    let mut out = vec![along(path[0], path[1], 0.0, d)];
    for w in path.windows(3) {
        let ((ux, uy), (vx, vy)) = (dir(w[0], w[1]), dir(w[1], w[2]));
        let k = 1.0 + ux * vx + uy * vy;
        if k < 0.25 {
            return Err("The path turns too sharply for a pair".into());
        }
        out.push(
            w[1] + Pt::new(
                (-(uy + vy) * d / k).round() as i64,
                ((ux + vx) * d / k).round() as i64,
            ),
        );
    }
    out.push(along(
        path[last - 1],
        path[last],
        dist(path[last - 1], path[last]),
        d,
    ));
    for (w, o) in path.windows(2).zip(out.windows(2)) {
        let ((ux, uy), (vx, vy)) = (dir(w[0], w[1]), dir(o[0], o[1]));
        if o[0] == o[1] || ux * vx + uy * vy < 0.5 {
            return Err("The path is too short between two corners for a pair".into());
        }
    }
    Ok(out)
}

type Side<'a> = (&'a Track, Vec<Pt>, f64);
/// Joins the pads near both ends: straight out of the pad, then 45 degrees to the pair.
/// Both tracks reach the pair at the same place, so the fan is symmetric.
fn fans(p: &Project, a: Side, b: Side, path: &[Pt]) -> Result<(Vec<Pt>, Vec<Pt>), String> {
    let mut sides = [a, b];
    let mut used = [0.0; 2];
    for end in 0..2 {
        let mut path = path.to_vec();
        if end == 1 {
            path.reverse();
        }
        let (o, q) = (path[0], path[1]);
        let l = dist(o, q);
        let (ux, uy) = ((q.x.0 - o.x.0) as f64 / l, (q.y.0 - o.y.0) as f64 / l);
        let offs = [sides[0].2, sides[1].2].map(|d| if end == 0 { d } else { -d });
        // Pads as (pad, distance along the path, distance to its side).
        let pads = [0, 1].map(|k| {
            let at = pad_near(p, sides[k].0, o)?;
            let (x, y) = ((at.x.0 - o.x.0) as f64, (at.y.0 - o.y.0) as f64);
            Some((at, x * ux + y * uy, y * ux - x * uy))
        });
        let join = (pads.iter().zip(offs))
            .filter_map(|(pad, off)| pad.map(|(_, s, t)| s + (t - off).abs()))
            .fold(0.0, f64::max);
        used[end] = join;
        let room = l - if path.len() == 2 {
            used[0] * end as f64
        } else {
            0.0
        };
        if join >= room {
            return Err("The path is too short to fan in from the pads".into());
        }
        for (((_, line, _), pad), off) in sides.iter_mut().zip(pads).zip(offs) {
            if end == 1 {
                line.reverse();
            }
            line[0] = along(o, q, join, off);
            if let Some((at, s, t)) = pad {
                let bend = join - (t - off).abs();
                // Straight out of the pad only if there is a way to go before the bend.
                if bend > s + 1.0 {
                    line.insert(0, along(o, q, bend, t));
                }
                line.insert(0, at);
            }
            if end == 1 {
                line.reverse();
            }
        }
    }
    let [a, b] = sides.map(|s| simplify(&s.1));
    Ok((a, b))
}
/// The pad or via of the track's net next to `o`.
fn pad_near(p: &Project, t: &Track, o: Pt) -> Option<Pt> {
    let b = p.board.as_ref()?;
    let mut best: Option<(f64, Pt)> = None;
    for f in b.footprints.values() {
        for pad in &f.footprint.pads {
            let layer = match t.layer {
                F_CU if f.back => B_CU,
                B_CU if f.back => F_CU,
                l => l,
            };
            let drill = pad.drill.as_ref();
            let here = drill.map_or(pad.layers.contains(&layer), |d| d.plated);
            if !here || f.nets.get(&pad.number) != t.net.as_ref() {
                continue;
            }
            let at = place(pad.at, f.at, f.rot, f.back);
            let d = dist(at, o);
            if d <= REACH && best.is_none_or(|x| d < x.0) {
                best = Some((d, at));
            }
        }
    }
    for v in b.vias.values().filter(|v| v.net == t.net) {
        let d = dist(v.at, o);
        let here = (v.from.min(v.to)..=v.from.max(v.to)).contains(&t.layer);
        if here && d <= REACH && best.is_none_or(|x| d < x.0) {
            best = Some((d, v.at));
        }
    }
    best.map(|x| x.1)
}
