//! Length tuning with trombone meanders.
use super::walk::{along, simplify};
use super::*;
use cc_geom::{dist_pt_seg, place};
use std::f64::consts::SQRT_2;

/// Largest accepted difference to the target.
const TOL: f64 = 50_000.0;
/// Meanders stay below this height as long as there is room for more of them.
const TALL: f64 = 4_000_000.0;

/// One detour: two legs `pitch` apart with 45 degree corners.
#[derive(Clone, Copy)]
struct Bump {
    /// Middle of the bump along the segment.
    at: f64,
    side: f64,
    /// Largest height that fits.
    cap: f64,
}
/// (segment, its track, its ends, pitch, meanders on it)
type Plan<'a> = (TrackId, &'a Track, (Pt, Pt), f64, Vec<Bump>);
/// Copper added by a detour of height h with corners cut by at most c.
fn gain(h: f64, c: f64) -> f64 {
    let c = c.min(h / 2.0);
    2.0 * h - (8.0 - 4.0 * SQRT_2) * c
}
fn shape((a, b): (Pt, Pt), u: &Bump, h: f64, pitch: f64) -> Vec<Pt> {
    let c = (pitch / 4.0).min(h / 2.0);
    let w = pitch / 2.0;
    let up = [(-w - c, 0.0), (-w, c), (-w, h - c), (-w + c, h)];
    let down = up.iter().rev().map(|(s, t)| (-s, *t));
    (up.iter().copied().chain(down))
        .map(|(s, t)| along(a, b, u.at + s, u.side * t))
        .collect()
}

pub fn tune(p: &Project, net: &NetName, target: Nm, c: &Cancel) -> Result<Edit, String> {
    let bare = strip(p)?;
    let board = bare.board.as_ref().ok_or("The project has no board")?;
    let now = net_length(board, net).0 as f64;
    let need = target.0 as f64 - now;
    if need.abs() <= TOL {
        return Ok(Edit::default());
    }
    if need < 0.0 {
        return Err(format!(
            "{} is already {:.3} mm long, more than {:.3} mm",
            net.0,
            now / 1e6,
            target.to_mm()
        ));
    }
    let mut runs: Vec<(TrackId, &Track, (Pt, Pt))> = (board.tracks.iter())
        .filter(|(_, t)| t.net.as_ref() == Some(net) && !t.locked && t.width.0 > 0)
        .filter_map(|(id, t)| match t.seg {
            Seg::Line { a, b } => Some((*id, t, (a, b))),
            Seg::Arc { .. } => None,
        })
        .collect();
    runs.sort_by(|x, y| dist(y.2.0, y.2.1).total_cmp(&dist(x.2.0, x.2.1)));
    let (mut best, mut why) = (now, None);
    for tall in [TALL, need.max(TALL)] {
        let (mut work, mut drc) = (bare.clone(), Drc::new(&bare));
        let mut plan: Vec<Plan> = Vec::new();
        let mut got = 0.0;
        for &(id, t, ends) in &runs {
            if got >= need {
                break;
            }
            if c.is_cancelled() {
                return Err("cancelled".into());
            }
            let clear = drc.limits_for(Some(net), t.layer, ends.0).clearance;
            let w = t.width.0 as f64;
            let pitch = (w + (2.0 * w).max(clear.unwrap_or_default().0 as f64)).max(200_000.0);
            let bumps = fill(&bare, &drc, (id, t, ends), pitch, (tall, need - got), c);
            got += bumps.iter().map(|u| gain(u.cap, pitch / 4.0)).sum::<f64>();
            if bumps.is_empty() {
                continue;
            }
            // Later segments must see these meanders at their full height.
            if let Some(b) = &mut work.board {
                for u in &bumps {
                    let new = lines(t, &shape(ends, u, u.cap, pitch));
                    b.tracks
                        .extend(new.into_iter().map(|t| (TrackId::new(), t)));
                }
            }
            drc = Drc::new(&work);
            plan.push((id, t, ends, pitch, bumps));
        }
        best = f64::max(best, now + got);
        if got < need {
            continue;
        }
        // Level the tops: the height at which the sum is exactly what is missing.
        let sum = |h: f64| -> f64 {
            let all = plan
                .iter()
                .flat_map(|x| x.4.iter().map(move |u| (u.cap, x.3)));
            all.map(|(cap, pitch)| gain(cap.min(h), pitch / 4.0)).sum()
        };
        let (mut lo, mut hi) = (0.0, need.max(TALL) * 2.0);
        for _ in 0..80 {
            let m = (lo + hi) / 2.0;
            if sum(m) < need { lo = m } else { hi = m }
        }
        let mut edit = Edit::default();
        for (id, t, ends, pitch, bumps) in &plan {
            let mut line = vec![ends.0];
            for u in bumps {
                line.extend(shape(*ends, u, u.cap.min(hi), *pitch));
            }
            line.push(ends.1);
            edit.remove.push(*id);
            edit.tracks.extend(lines(t, &simplify(&line)));
        }
        let added = |e: &Edit| -> f64 {
            let old = plan.iter().map(|x| dist(x.2.0, x.2.1)).sum::<f64>();
            e.tracks.iter().map(|t| length(&t.seg)).sum::<f64>() - old
        };
        if (added(&edit) - need).abs() > TOL {
            continue;
        }
        match accept(&bare, edit) {
            Ok(e) => return Ok(e),
            Err(e) => why = Some(e),
        }
    }
    Err(match why {
        Some(e) if best >= target.0 as f64 => format!("The meanders do not fit: {e}"),
        _ => format!(
            "No room for {:.3} mm: {} can reach about {:.3} mm",
            target.to_mm(),
            net.0,
            best / 1e6
        ),
    })
}

/// Meanders on one segment, in order, until `need` is covered or the segment is full.
fn fill(
    p: &Project,
    drc: &Drc,
    (id, t, ends): (TrackId, &Track, (Pt, Pt)),
    pitch: f64,
    (tall, need): (f64, f64),
    c: &Cancel,
) -> Vec<Bump> {
    let (l, w) = (dist(ends.0, ends.1), t.width.0 as f64);
    let foot = pitch * 0.75;
    let stops = joints(p, id, t, ends);
    let real = |t: &Track| !hits(drc, Copper::Track(t)).is_empty();
    // On a net of its own the track also sees the copper it must not touch on its real net.
    let own = |t: &Track| {
        let ghost = Track {
            net: Some(NetName("\0probe".into())),
            ..t.clone()
        };
        let found = hits(drc, Copper::Track(&ghost));
        let mut own = found.iter().flat_map(|f| &f.subjects);
        own.any(|i| *i != Item::Track(id) && is_net(p, i, t))
    };
    let fits = |u: &Bump, h: f64| {
        let mut parts = lines(t, &simplify(&shape(ends, u, h, pitch)));
        // The space between the legs must be empty too: a lower top would run through it.
        let r = (pitch / 2.0).min(h / 2.0);
        parts.push(Track {
            width: Nm((2.0 * r) as i64),
            seg: Seg::Line {
                a: along(ends.0, ends.1, u.at, u.side * r),
                b: along(ends.0, ends.1, u.at, u.side * (h - r)),
            },
            ..t.clone()
        });
        !parts.iter().any(|t| real(t) || own(t))
    };
    let mut out: Vec<Bump> = Vec::new();
    let (mut at, mut got) = (w + foot, 0.0);
    // shortcut: at most 1000 places per segment, raise it for boards longer than half a metre
    for _ in 0..1000 {
        if at + foot + w > l || got >= need || c.is_cancelled() {
            break;
        }
        if let Some(s) = stops.iter().find(|s| (**s - at).abs() < foot + w) {
            at = s + foot + w + 1.0;
            continue;
        }
        let mut best: Option<Bump> = None;
        for side in [1.0, -1.0] {
            let mut u = Bump { at, side, cap: 0.0 };
            // Height that covers the rest on its own, within the limit.
            let mut top = tall.min((need - got) / 2.0 + pitch);
            if fits(&u, top) {
                u.cap = top;
            } else {
                for _ in 0..7 {
                    let m = (u.cap + top) / 2.0;
                    if fits(&u, m) { u.cap = m } else { top = m }
                }
            }
            if best.is_none_or(|b| u.cap > b.cap) {
                best = Some(u);
            }
        }
        match best {
            // A detour lower than the track is wide is not worth its corners.
            Some(u) if u.cap >= w => {
                got += gain(u.cap, pitch / 4.0);
                out.push(u);
                at += 2.0 * pitch;
            }
            _ => at += pitch / 2.0,
        }
    }
    out
}

/// Is the item copper of the track's net? Meanders just added are not on the board `p` yet.
fn is_net(p: &Project, i: &Item, t: &Track) -> bool {
    let Some(b) = &p.board else { return false };
    match i {
        Item::Track(k) => b.tracks.get(k).is_none_or(|o| o.net == t.net),
        Item::Via(k) => b.vias.get(k).is_some_and(|o| o.net == t.net),
        Item::Pad(f, n) => (b.footprints.get(f)).is_some_and(|f| f.nets.get(n) == t.net.as_ref()),
        _ => false,
    }
}
/// Places along the segment where other copper of the net joins it; they must stay.
fn joints(p: &Project, id: TrackId, t: &Track, (a, z): (Pt, Pt)) -> Vec<f64> {
    let Some(b) = &p.board else { return vec![] };
    let mut near: Vec<(Pt, i64)> = Vec::new();
    for (_, u) in (b.tracks.iter()).filter(|(k, u)| **k != id && u.net == t.net) {
        let (Seg::Line { a, b } | Seg::Arc { a, b, .. }) = u.seg;
        if u.layer == t.layer {
            near.extend([(a, u.width.0 / 2), (b, u.width.0 / 2)]);
        }
    }
    let vias = b.vias.values().filter(|v| v.net == t.net);
    near.extend(vias.map(|v| (v.at, v.size.0 / 2)));
    for f in b.footprints.values() {
        let pads = f.footprint.pads.iter();
        let mine = pads.filter(|q| f.nets.get(&q.number) == t.net.as_ref());
        near.extend(mine.map(|q| (place(q.at, f.at, f.rot, f.back), q.size.x.0.max(q.size.y.0))));
    }
    let l = dist(a, z);
    let (ux, uy) = ((z.x.0 - a.x.0) as f64 / l, (z.y.0 - a.y.0) as f64 / l);
    (near.iter())
        .filter(|(q, r)| dist_pt_seg(*q, a, z) <= (r + t.width.0 / 2) as f64)
        .map(|(q, _)| (q.x.0 - a.x.0) as f64 * ux + (q.y.0 - a.y.0) as f64 * uy)
        .collect()
}
