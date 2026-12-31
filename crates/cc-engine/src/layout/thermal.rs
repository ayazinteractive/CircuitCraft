//! Vias in the exposed pads of power parts.
use crate::run::{Res, bad, board, board_mut, missing, params};
use cc_drc::{Drc, HOLE_GAP, TEARDROP};
use cc_geom::{dist_pt_seg, in_ring, place};
use cc_model::*;
use serde_json::{Value, json};
use std::sync::Arc;

const PITCH: Nm = Nm(1_200_000);
/// Without a count, at most this many each way: more carry hardly more heat.
const EACH: i64 = 6;
params! {
    ThermalP { id: FootprintId, pad: Option<String>, count: Option<usize>, pitch: Option<Nm>, drill: Option<Nm>, size: Option<Nm>, finish: Option<crate::finish::FinishP> }
}
fn area(p: &Pad) -> f64 {
    p.size.x.0 as f64 * p.size.y.0 as f64
}
fn flat(p: &Pad) -> bool {
    p.drill.is_none() && !p.number.is_empty() && p.layers.iter().any(|l| [F_CU, B_CU].contains(l))
}
/// Pads that stand out by their size, as under a QFN or the tab of a power part: the largest first.
pub fn exposed_pads(f: &Footprint) -> Vec<&Pad> {
    let mut sizes: Vec<f64> = f.pads.iter().filter(|p| flat(p)).map(area).collect();
    sizes.sort_by(f64::total_cmp);
    let usual = sizes.get(sizes.len().saturating_sub(1) / 2).copied();
    let usual = usual.unwrap_or_default();
    let stands_out =
        |p: &&Pad| flat(p) && p.size.x.min(p.size.y).0 >= 1_000_000 && area(p) >= 3.0 * usual;
    let mut out: Vec<&Pad> = f.pads.iter().filter(stands_out).collect();
    out.sort_by(|a, b| area(b).total_cmp(&area(a)));
    out
}
/// Is the whole ring of the via on the pad? `at` is in the pad's own coordinates.
fn holds(p: &Pad, at: Pt, r: f64) -> bool {
    let (w, h) = (p.size.x.0 / 2, p.size.y.0 / 2);
    let (x, y) = (at.x.0.abs() as f64 + r, at.y.0.abs() as f64 + r);
    match &p.shape {
        PadShape::Polygon(v) if v.len() > 2 => {
            in_ring(at, v) && (0..v.len()).all(|i| dist_pt_seg(at, v[i], v[(i + 1) % v.len()]) >= r)
        }
        PadShape::Round => {
            let k = w.min(h) as f64;
            (at.x.0 as f64).hypot(at.y.0 as f64) + r <= k
        }
        PadShape::Oval => {
            let k = w.min(h);
            let e = Pt::new(w - k, h - k);
            dist_pt_seg(at, Pt::default() - e, e) + r <= k as f64
        }
        _ => x <= w as f64 && y <= h as f64,
    }
}
/// The rows and columns of a grid around the middle, for the wanted number of vias.
fn grid(most: (i64, i64), want: Option<usize>) -> (i64, i64) {
    let Some(n) = want.and_then(|n| i64::try_from(n).ok()) else {
        return (most.0.min(EACH), most.1.min(EACH));
    };
    let all = (1..=most.0).flat_map(|c| (1..=most.1).map(move |r| (c, r)));
    // As many as wanted, or the next fewer, in the shape that is closest to the pad's.
    let fits = all.filter(|(c, r)| c * r <= n);
    let shape = |(c, r): (i64, i64)| (c * most.1 - r * most.0).abs();
    fits.max_by_key(|x| (x.0 * x.1, -shape(*x)))
        .unwrap_or((1, 1))
}
pub fn vias(next: &mut Arc<Project>, q: ThermalP) -> Res<Value> {
    let finish = crate::finish::given(&q.finish)?;
    let b = board(next)?;
    let f = b
        .footprints
        .get(&q.id)
        .ok_or_else(|| missing("footprint"))?;
    let name = &f.designator;
    let own = |p: &&Pad| flat(p) && q.pad.as_ref().is_none_or(|n| *n == p.number);
    let pad = (f.footprint.pads.iter().filter(own)).max_by(|a, b| area(a).total_cmp(&area(b)));
    let pad = pad
        .ok_or_else(|| {
            bad(
                "pad",
                match &q.pad {
                    Some(n) => format!("{name} has no pad {n} without a hole"),
                    None => format!("{name} has no pad without a hole"),
                },
            )
        })?
        .clone();
    let label = format!("{name}.{}", pad.number);
    let net = f
        .nets
        .get(&pad.number)
        .ok_or_else(|| {
            bad(
                "pad",
                format!("{label} has no net; connect it in the schematic and update the board"),
            )
        })?
        .clone();
    let to_board = |q: Pt| place(place(q, pad.at, pad.rot, false), f.at, f.rot, f.back);
    let middle = to_board(Pt::default());
    // The vias of an earlier run make room, and the pad itself is no obstacle.
    let (fat, turn) = (|v: &Via| v.size.0 as f64 / 2.0 - 10.0, f.clone());
    let on_pad = |v: &Via| {
        let back = |q: Pt, at: Pt, rot: Angle| place(q - at, Pt::default(), Angle(-rot.0), false);
        let mut q = back(v.at, turn.at, turn.rot);
        if turn.back {
            q = Pt::new(-q.x.0, q.y.0);
        }
        holds(&pad, back(q, pad.at, pad.rot), fat(v))
    };
    let mut bare = Project::clone(next);
    if let Some(b) = &mut bare.board {
        b.vias
            .retain(|_, v| v.locked || v.net.as_ref() != Some(&net) || !on_pad(v));
        if let Some(f) = b.footprints.get_mut(&q.id) {
            f.footprint.pads.retain(|p| *p != pad);
        }
    }
    let drc = Drc::new(&bare);
    let l = drc.limits_for(Some(&net), F_CU, middle);
    let (least, hole) = l.via.unwrap_or((Nm(800_000), Nm(400_000)));
    let ring = l.annular.unwrap_or_default();
    let drill = q.drill.unwrap_or(hole);
    let size = q.size.unwrap_or(least.max(drill + ring + ring));
    let rule = |field: &str, what: &str, v: Nm| {
        bad(
            field,
            format!(
                "The design rules ask for {what} of at least {} mm on net {}; change them with class.set or rule.set to go below",
                v.to_mm(),
                net.0
            ),
        )
    };
    if drill < hole {
        return Err(rule("drill", "a via drill", hole));
    }
    let least = least.max(drill + ring + ring);
    if size < least {
        return Err(rule("size", "a via size", least));
    }
    let apart = drill + HOLE_GAP;
    let pitch = q.pitch.unwrap_or(PITCH.max(apart).max(size));
    if pitch < apart {
        return Err(bad(
            "pitch",
            format!(
                "The pitch must be at least {} mm to keep the holes apart",
                apart.to_mm()
            ),
        ));
    }
    let span = |v: Nm| {
        let room = (v - size).0;
        if room < 0 {
            0
        } else {
            (room / pitch.0 + 1).min(100)
        }
    };
    let most = (span(pad.size.x), span(pad.size.y));
    if most.0 * most.1 == 0 {
        return Err(bad(
            "id",
            format!(
                "A via of {} mm does not fit in {label}, which is {} x {} mm",
                size.to_mm(),
                pad.size.x.to_mm(),
                pad.size.y.to_mm()
            ),
        ));
    }
    if q.count == Some(0) {
        return Err(bad("count", "Use at least one via"));
    }
    if let Some(n) = q.count.filter(|n| *n as i64 > most.0 * most.1) {
        return Err(bad(
            "count",
            format!(
                "{n} vias do not fit in {label}: at most {} at a pitch of {} mm",
                most.0 * most.1,
                pitch.to_mm()
            ),
        ));
    }
    let (columns, rows) = grid(most, q.count);
    let mut new = Vec::new();
    for r in 0..rows {
        for c in 0..columns {
            let off = |i: i64, n: i64| (2 * i - (n - 1)) * pitch.0 / 2;
            let at = Pt::new(off(c, columns), off(r, rows));
            let v = Via {
                net: Some(net.clone()),
                at: to_board(at),
                size,
                drill,
                from: F_CU,
                to: B_CU,
                locked: false,
                finish,
            };
            if holds(&pad, at, size.0 as f64 / 2.0) && drc.room_for_via(&v) {
                new.push(v);
            }
        }
    }
    if new.is_empty() {
        return Err(bad(
            "id",
            format!(
                "There is no room for a via in {label}: other copper, holes or a keepout are in the way on some layer"
            ),
        ));
    }
    let places = (columns * rows) as usize;
    let side = if f.back { F_CU } else { B_CU };
    let far = b.zones.values().any(|z| {
        !z.keepout
            && z.priority < TEARDROP
            && z.net.as_ref() == Some(&net)
            && z.layers
                .iter()
                .any(|l| *l != if f.back { B_CU } else { F_CU })
            && in_ring(middle, &z.outline)
    });
    let done = new
        .first()
        .map(|v| next.via_rules().of(v))
        .unwrap_or_default();
    let mask = match done.hole {
        Hole::Capped => "Open on the pad. Filled and capped: the board maker charges for it",
        Hole::Filled | Hole::Plugged => {
            "Open on the pad. Closed, but not plated over: solder does not wet the resin"
        }
        Hole::Empty => {
            "Open on the pad. Not filled: set finish to {\"hole\": \"capped\"} if solder must not run into them"
        }
    };
    let mut out = json!({"vias": new.len(), "columns": columns, "rows": rows, "pitch": pitch, "drill": drill, "size": size, "net": net,
        "mask": mask, "finish": done.words()});
    if new.len() < places {
        out["left_out"] = json!(places - new.len());
    }
    if !far {
        let side = b.layers.iter().find(|l| l.id == side);
        out["note"] = json!(format!(
            "No copper zone of {} on another layer below the pad: add one, for example on {}, so that the heat goes somewhere",
            net.0,
            side.map_or("the other side", |l| l.name.as_str())
        ));
    }
    let gone = bare.board.unwrap_or_default().vias;
    let vias = &mut board_mut(next)?.vias;
    vias.retain(|id, _| gone.contains_key(id));
    vias.extend(new.into_iter().map(|v| (ViaId::new(), v)));
    Ok(out)
}
